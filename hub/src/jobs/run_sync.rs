//! Worker antrean untuk menjalankan `SyncEngine::run_job`.

use laravel::container::Inject;
use laravel::http::client::Client;
use laravel::queue::{Attempt, Queueable, job};
use laravel::time::ToSpan as _;
use uuid::Uuid;

use crate::crypto::CredentialBox;
use crate::integrations::registry::AdapterRegistry;
use crate::models::{integration, sync_job};
use crate::sync::engine::{RetryPolicy, SyncEngine, SyncOptions};

#[derive(Debug, Clone, Queueable)]
pub struct RunSyncJob {
    pub sync_job_id: Uuid,
    pub correlation_id: Option<String>,
}

#[job(
    queue = "sync",
    tries = 11,
    timeout = 10.minutes(),
)]
impl RunSyncJob {
    async fn handle(
        self,
        registry: Inject<AdapterRegistry>,
        attempt: &Attempt,
    ) -> laravel::Result<()> {
        let crypto_box = CredentialBox::from_config()?;
        let http = Client::new();
        let outcome = SyncEngine::run_job(
            self.sync_job_id,
            &registry,
            &crypto_box,
            http,
            SyncOptions {
                correlation_id: self.correlation_id,
            },
        )
        .await;

        match outcome {
            Ok(_) => Ok(()),
            Err(err) if !err.is_retryable() => {
                attempt.fail(laravel::Error::msg(err.to_string()));
                Ok(())
            }
            Err(err) => {
                let policy = match sync_job::find_by_id(self.sync_job_id).await {
                    Ok(Some(job)) => match integration::find_by_id(job.integration_id).await {
                        Ok(Some(integ)) => RetryPolicy::from_json(&integ.retry_policy),
                        _ => RetryPolicy::default(),
                    },
                    _ => RetryPolicy::default(),
                };

                if let Some(delay_ms) = policy.backoff_for_failed_attempt(attempt.number()) {
                    let delay = i64::try_from(delay_ms).unwrap_or(30_000).max(1);
                    attempt.release(delay.milliseconds());
                } else {
                    attempt.fail(laravel::Error::msg(err.to_string()));
                }
                Ok(())
            }
        }
    }
}
