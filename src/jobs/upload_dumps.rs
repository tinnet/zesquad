use laravel::prelude::*;
use laravel::queue::{Queueable, job};

use crate::services::archive::Archive;

/// Moves the archived auction dumps to the bucket.
#[derive(Queueable)]
pub struct UploadDumps;

#[job(
    queue = "auctions",
    tries = 3,
    backoff = 1.minutes(),
    timeout = 10.minutes(),
    unique_for = 1.hours(),
)]
impl UploadDumps {
    async fn handle(self, archive: Inject<Archive>) -> laravel::Result<()> {
        archive.upload().await.map(drop)
    }
}
