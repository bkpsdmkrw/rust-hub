//! Worker antrean untuk pengiriman webhook keluar dengan HMAC-SHA256 & backoff retry (T15).

use laravel::http::client::Client;
use laravel::queue::{Attempt, Queueable, job};
use laravel::time::ToSpan as _;
use uuid::Uuid;

use crate::actions::webhooks::{DeliveryOutcome, MAX_WEBHOOK_ATTEMPTS, deliver_once};
use crate::crypto::CredentialBox;

#[derive(Debug, Clone, Queueable)]
pub struct DeliverWebhookJob {
    pub delivery_id: Uuid,
}

#[job(
    queue = "webhooks",
    tries = 5,
    timeout = 30.seconds(),
)]
impl DeliverWebhookJob {
    async fn handle(self, attempt: &Attempt) -> laravel::Result<()> {
        let crypto_box = CredentialBox::from_config()?;
        let http = Client::new();

        match deliver_once(self.delivery_id, &http, &crypto_box).await {
            Ok(DeliveryOutcome::Delivered { .. } | DeliveryOutcome::AlreadyFinalized { .. }) => {
                Ok(())
            }
            Ok(DeliveryOutcome::RetryScheduled { delay_ms, .. }) => {
                if attempt.number() >= u32::try_from(MAX_WEBHOOK_ATTEMPTS).unwrap_or(5) {
                    attempt.fail(laravel::Error::msg(
                        "Batas percobaan pengiriman webhook tercapai.",
                    ));
                } else {
                    let delay = i64::try_from(delay_ms).unwrap_or(30_000).max(1);
                    attempt.release(delay.milliseconds());
                }
                Ok(())
            }
            Ok(DeliveryOutcome::FailedPermanent { reason, .. }) => {
                attempt.fail(laravel::Error::msg(reason));
                Ok(())
            }
            Err(err) => {
                attempt.fail(laravel::Error::msg(err.to_string()));
                Ok(())
            }
        }
    }
}
