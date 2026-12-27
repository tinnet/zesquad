use laravel::db;
use zesquad_core::Region;

/// A region's stored market overview (see `services::rankings`).
#[derive(Clone, Debug, PartialEq, Eq, db::FromRow)]
pub struct AuctionRanking {
    /// The format and rules it was ranked with.
    pub version: i64,
    /// What it was ranked from: the houses and how far their data went.
    pub source: String,
    /// The ranking, JSON.
    pub ranked: String,
}

impl AuctionRanking {
    /// `region`'s, if one is stored.
    pub async fn of(region: Region) -> laravel::Result<Option<Self>> {
        let region = region.as_str();

        db::query!("SELECT version, source, ranked FROM auction_rankings WHERE region = {region}")
            .select_one_as()
            .await
    }

    /// Stores it for `region`, replacing the one before.
    pub async fn store(&self, region: Region, at: i64) -> laravel::Result<()> {
        let region = region.as_str();

        db::query!(
            "INSERT OR REPLACE INTO auction_rankings (region, version, source, ranked, ranked_at)
             VALUES ({region}, {self.version}, {self.source}, {self.ranked}, {at})"
        )
        .insert()
        .await?;

        Ok(())
    }
}
