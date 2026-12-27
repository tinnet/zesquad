use laravel::queue::{Queueable, job};
use zesquad_core::Region;

use crate::services::rankings;

/// Ranks a region's auctions for the overview, if their data changed.
#[derive(Queueable)]
pub struct RankAuctions {
    pub region: String,
}

impl RankAuctions {
    pub fn of(region: Region) -> Self {
        Self {
            region: region.to_string(),
        }
    }
}

#[job(queue = "auctions", tries = 3, timeout = 5.minutes(), unique_for = 1.hours())]
impl RankAuctions {
    fn unique_id(&self) -> &str {
        &self.region
    }

    async fn handle(self) -> laravel::Result<()> {
        rankings::refresh(self.region.parse()?).await.map(drop)
    }
}
