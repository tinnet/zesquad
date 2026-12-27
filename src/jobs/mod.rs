//! What the queue does in the background. Every job may run again after a crash or a failure, so
//! each asks the database what's left to do.

use laravel::db;
use laravel::queue::Job;
use tokio::sync::Notify;

mod announce_join;
mod follow_auction_house;
mod learn_items;
mod middleware;
mod post_card;
mod rank_auctions;
mod refresh_character;
mod refresh_guild;
mod update_card;
mod upload_dumps;

pub use announce_join::AnnounceJoin;
pub use follow_auction_house::FollowAuctionHouse;
pub use learn_items::LearnItems;
pub use post_card::PostCard;
pub use rank_auctions::RankAuctions;
pub use refresh_character::RefreshCharacter;
pub use refresh_guild::RefreshGuild;
pub use update_card::UpdateCard;
pub use upload_dumps::UploadDumps;

/// For what someone waits for: worked before the default queue.
pub const HIGH: &str = "high";
/// For the auction houses, worked one job at a time: a house's dumps take 100 MB while read.
pub const AUCTIONS: &str = "auctions";

/// Rung when a job lands on [`HIGH`], so `start` works it at once: the workers look for jobs once
/// a second.
pub static SOMEONE_WAITS: Notify = Notify::const_new();

/// Queues what someone waits for ahead of the rest, and wakes a worker. The job is in the
/// database first, so a crash or a missed ring only leaves it to the next look.
pub async fn dispatch_now(job: impl Job) -> laravel::Result<()> {
    laravel::queue::dispatch(job).on_queue(HIGH).await?;

    db::after_commit(async || {
        SOMEONE_WAITS.notify_one();
        Ok(())
    })
    .await
}
