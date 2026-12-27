use laravel::prelude::*;
use laravel::queue::{Queueable, job};

use super::{RankAuctions, UploadDumps};
use crate::models::AuctionHouse;
use crate::services::archive::Archive;
use crate::services::auctions::AuctionFollower;

/// Checks an auction house for new dumps, then condenses and prunes its snapshots. The jobs for
/// what follows from it wait behind the other houses', so they run once for all.
#[derive(Queueable)]
pub struct FollowAuctionHouse {
    pub house: AuctionHouse,
}

#[job(
    queue = "auctions",
    tries = 3,
    backoff = 1.minutes(),
    timeout = 10.minutes(),
    unique_for = 1.hours(),
)]
impl FollowAuctionHouse {
    fn unique_id(&self) -> i64 {
        self.house.id
    }

    async fn handle(
        mut self,
        follower: Inject<AuctionFollower>,
        archive: Inject<Archive>,
    ) -> laravel::Result<()> {
        follower.check(&mut self.house).await?;

        RankAuctions::of(*self.house.region).dispatch().await?;
        if archive.has_uploads() {
            UploadDumps.dispatch().await?;
        }

        Ok(())
    }
}
