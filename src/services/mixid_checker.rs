/*
   MixID checker implementation is retained here as a commented block for
   future reference. The service is disabled for now — use the stub below.

   Original implementation was intentionally commented out to preserve logic
   and make it easy to re-enable later if needed.
*/

use crate::config::Config;
use tokio::task::JoinHandle;
use tracing::info;

pub fn start_checker(_pool: sqlx::PgPool, _config: Config) -> JoinHandle<()> {
    // Disabled MixID checker — keep a no-op stub so callers can still spawn it.
    tokio::spawn(async move {
        info!("mixid_checker disabled — functionality commented out");
        // Keep the task alive but idle. Alternatively we could exit immediately.
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(60 * 60)).await;
        }
    })
}
// Determine cutoff for checking (only check users not checked recently)
