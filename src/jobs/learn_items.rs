use laravel::prelude::*;
use laravel::queue::{Queueable, job};
use zesquad_core::auctions;

use super::RankAuctions;
use crate::services::auctions::AuctionFollower;

/// Asks Battle.net about a round of the items due, and their icons.
#[derive(Queueable)]
pub struct LearnItems;

#[job(queue = "auctions", tries = 3, timeout = 10.minutes(), unique_for = 1.hours())]
impl LearnItems {
    async fn handle(self, follower: Inject<AuctionFollower>) -> laravel::Result<()> {
        follower.learn_items().await?;
        follower.learn_icons().await?;

        // What vendors pay for them may have changed the bargains.
        for region in auctions::REGIONS {
            RankAuctions::of(region).dispatch().await?;
        }

        Ok(())
    }
}
