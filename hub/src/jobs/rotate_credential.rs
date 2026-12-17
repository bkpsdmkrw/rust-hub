//! Job & action pemeliharaan kredensial: peringatan kedaluwarsa (H-30/H-7/H-1) & pensiun `transition` (T15).

use laravel::db::{self, Row};
use laravel::queue::{Attempt, Queueable, job};
use laravel::time::Timestamp;
use serde_json::json;
use uuid::Uuid;

use crate::actions::webhooks;
use crate::models::integration;
use crate::models::integration_log::{self, NewIntegrationLog};

pub const DEFAULT_TRANSITION_HOURS: i64 = 24;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CredentialMaintenanceReport {
    pub expiring_notified: usize,
    pub transitions_retired: usize,
}

#[must_use]
pub fn transition_hours_from_env() -> i64 {
    std::env::var("HUB_CREDENTIAL_TRANSITION_HOURS")
        .ok()
        .and_then(|v| v.trim().parse::<i64>().ok())
        .filter(|h| *h >= 1)
        .unwrap_or(DEFAULT_TRANSITION_HOURS)
}

#[must_use]
pub fn classify_expiry_milestone(remaining_secs: i64) -> Option<(&'static str, i64)> {
    if remaining_secs <= 0 {
        return None;
    }
    if remaining_secs <= 86_400 {
        Some(("H-1", 1))
    } else if remaining_secs <= 7 * 86_400 {
        let days = (remaining_secs + 86_399) / 86_400;
        Some(("H-7", days))
    } else if remaining_secs <= 30 * 86_400 {
        let days = (remaining_secs + 86_399) / 86_400;
        Some(("H-30", days))
    } else {
        None
    }
}

struct ExpiringCandidate {
    credential_id: Uuid,
    integration_id: Uuid,
    slot: String,
    expires_at: Timestamp,
}

fn expiring_from_row(row: &Row) -> laravel::Result<ExpiringCandidate> {
    Ok(ExpiringCandidate {
        credential_id: row.try_get("id")?,
        integration_id: row.try_get("integration_id")?,
        slot: row.try_get("slot")?,
        expires_at: row.try_get("expires_at")?,
    })
}

async fn already_notified_milestone(
    integration_id: Uuid,
    credential_id: Uuid,
    milestone: &str,
) -> laravel::Result<bool> {
    let cred_id_str = credential_id.to_string();
    let row = db::query!(
        "SELECT 1 AS found
         FROM integration_logs
         WHERE integration_id = {integration_id}
           AND phase = 'credential.expiring'
           AND request_meta->>'credential_id' = {cred_id_str}
           AND request_meta->>'milestone' = {milestone}
         LIMIT 1"
    )
    .select_one()
    .await?;

    Ok(row.is_some())
}

/// Periksa kredensial `active` yang akan kedaluwarsa pada ambang H-30, H-7, dan H-1 lalu picu `credential.expiring`.
pub async fn notify_expiring_credentials(now: Timestamp) -> laravel::Result<usize> {
    let cutoff = Timestamp::from_second(now.as_second().saturating_add(30 * 86_400))
        .unwrap_or(Timestamp::MAX);

    let rows = db::query!(
        "SELECT id, integration_id, slot, expires_at
         FROM credentials
         WHERE status = 'active'
           AND expires_at IS NOT NULL
           AND expires_at > {now}
           AND expires_at <= {cutoff}
         ORDER BY expires_at ASC"
    )
    .select()
    .await?;

    let mut notified = 0_usize;
    for row in &rows {
        let cand = expiring_from_row(row)?;
        let remaining_secs = cand.expires_at.as_second().saturating_sub(now.as_second());
        let Some((milestone, days_remaining)) = classify_expiry_milestone(remaining_secs) else {
            continue;
        };

        if already_notified_milestone(cand.integration_id, cand.credential_id, milestone).await? {
            continue;
        }

        let Some(integ) = integration::find_by_id(cand.integration_id).await? else {
            continue;
        };

        let _ = webhooks::trigger_credential_expiring(
            &integ,
            &cand.slot,
            milestone,
            days_remaining,
            cand.expires_at,
        )
        .await
        .map_err(|err| laravel::Error::msg(err.to_string()))?;

        integration_log::insert(&NewIntegrationLog {
            application_id: integ.application_id,
            integration_id: Some(integ.id),
            correlation_id: None,
            phase: "credential.expiring".to_owned(),
            request_meta: Some(json!({
                "credential_id": cand.credential_id,
                "slot": cand.slot,
                "milestone": milestone,
                "days_remaining": days_remaining,
                "expires_at": cand.expires_at.to_string(),
            })),
            response_meta: None,
            duration_ms: Some(0),
            status: "notified".to_owned(),
        })
        .await?;

        notified += 1;
    }

    Ok(notified)
}

/// Pensiunkan kredensial berstatus `transition` yang telah melewati masa transisi (`HUB_CREDENTIAL_TRANSITION_HOURS`).
pub async fn retire_expired_transitions(
    now: Timestamp,
    transition_hours: i64,
) -> laravel::Result<usize> {
    let cutoff_secs = transition_hours.max(1).saturating_mul(3600);
    let cutoff = Timestamp::from_second(now.as_second().saturating_sub(cutoff_secs))
        .unwrap_or(Timestamp::UNIX_EPOCH);

    let rows = db::query!(
        "SELECT id, integration_id, slot
         FROM credentials
         WHERE status = 'transition'
           AND COALESCE(rotated_at, created_at) <= {cutoff}
         ORDER BY created_at ASC"
    )
    .select()
    .await?;

    let mut retired_total = 0_usize;
    for row in &rows {
        let cred_id: Uuid = row.try_get("id")?;
        let integration_id: Uuid = row.try_get("integration_id")?;
        let slot: String = row.try_get("slot")?;

        let affected = db::transaction(async |tx| {
            db::query!(
                tx,
                "DELETE FROM credentials
                 WHERE integration_id = {integration_id}
                   AND slot = {slot}
                   AND status = 'retired'"
            )
            .delete()
            .await?;

            let updated = db::query!(
                tx,
                "UPDATE credentials
                 SET status = 'retired', rotated_at = now()
                 WHERE id = {cred_id}
                   AND status = 'transition'"
            )
            .update()
            .await?;

            Ok(updated)
        })
        .await?;

        retired_total += usize::try_from(affected).unwrap_or(0);
    }

    Ok(retired_total)
}

/// Jalankan pengecekan kedaluwarsa H-30/H-7/H-1 dan pensiunkan kredensial transisi yang kedaluwarsa.
pub async fn check_expiring_and_retire_transitions(
    now: Timestamp,
) -> laravel::Result<CredentialMaintenanceReport> {
    let transition_hours = transition_hours_from_env();
    let expiring_notified = notify_expiring_credentials(now).await?;
    let transitions_retired = retire_expired_transitions(now, transition_hours).await?;

    Ok(CredentialMaintenanceReport {
        expiring_notified,
        transitions_retired,
    })
}

#[derive(Debug, Clone, Default, Queueable)]
pub struct RotateCredentialJob;

#[job(
    queue = "default",
    tries = 3,
    timeout = 2.minutes(),
)]
impl RotateCredentialJob {
    async fn handle(self, attempt: &Attempt) -> laravel::Result<()> {
        let now: Timestamp = laravel::now().into();
        if let Err(err) = check_expiring_and_retire_transitions(now).await {
            attempt.fail(err);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expiry_milestone_classification_covers_h30_h7_h1() {
        assert_eq!(classify_expiry_milestone(0), None);
        assert_eq!(classify_expiry_milestone(-60), None);
        assert_eq!(classify_expiry_milestone(3_600), Some(("H-1", 1)));
        assert_eq!(classify_expiry_milestone(86_400), Some(("H-1", 1)));
        assert_eq!(classify_expiry_milestone(2 * 86_400), Some(("H-7", 2)));
        assert_eq!(classify_expiry_milestone(7 * 86_400), Some(("H-7", 7)));
        assert_eq!(classify_expiry_milestone(8 * 86_400), Some(("H-30", 8)));
        assert_eq!(classify_expiry_milestone(30 * 86_400), Some(("H-30", 30)));
        assert_eq!(classify_expiry_milestone(31 * 86_400), None);
    }
}
