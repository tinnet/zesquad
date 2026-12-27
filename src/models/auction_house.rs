use laravel::db;
use zesquad_core::auctions::House;

/// How following a house's auctions is going.
#[derive(Clone, Debug, Default, db::FromRow)]
pub struct AuctionHouse {
    /// Last time it was asked for, successfully or not.
    pub checked_at: Option<i64>,
    /// The last finished day condensed (days since the epoch, UTC).
    pub condensed_through: Option<i64>,
    /// Why the last check failed.
    pub error: Option<String>,
    /// The `Last-Modified` of the items and commodities dumps in its last stored snapshot.
    pub items_modified: Option<String>,
    pub commodities_modified: Option<String>,
}

/// The snapshots kept of a house.
#[derive(Clone, Debug, Default, db::FromRow)]
pub struct SnapshotsKept {
    pub snapshots: i64,
    pub first_at: Option<i64>,
    /// Items in the latest.
    pub last_items: i64,
}

impl AuctionHouse {
    /// Where following `house` stands; the default when it was never asked for.
    pub async fn of(house: House) -> laravel::Result<Self> {
        let region = house.region.as_str();

        Ok(db::query!(
            "SELECT checked_at, condensed_through, error, items_modified, commodities_modified
             FROM auction_houses WHERE region = {region} AND house = {house.id}"
        )
        .select_one_as()
        .await?
        .unwrap_or_default())
    }

    /// Records a check that stored nothing: the dumps haven't changed, or `error` says why it
    /// failed. The snapshots so far stay.
    pub async fn checked(house: House, at: i64, error: Option<&str>) -> laravel::Result<()> {
        let region = house.region.as_str();

        db::query!(
            "INSERT INTO auction_houses (region, house, checked_at, error)
             VALUES ({region}, {house.id}, {at}, {error})
             ON CONFLICT (region, house) DO UPDATE
             SET checked_at = excluded.checked_at, error = excluded.error"
        )
        .insert()
        .await?;

        Ok(())
    }

    /// Remembers the `Last-Modified` of the items and commodities dumps just stored.
    pub async fn set_modified(
        house: House,
        items: Option<&str>,
        commodities: Option<&str>,
    ) -> laravel::Result<()> {
        let region = house.region.as_str();

        db::query!(
            "UPDATE auction_houses
             SET items_modified = {items}, commodities_modified = {commodities}
             WHERE region = {region} AND house = {house.id}"
        )
        .update()
        .await?;

        Ok(())
    }

    /// The snapshots kept of `house`.
    pub async fn snapshots_kept(house: House) -> laravel::Result<SnapshotsKept> {
        let region = house.region.as_str();

        Ok(db::query!(
            "SELECT COUNT(*) AS snapshots, MIN(at) AS first_at,
                    COALESCE((SELECT items FROM auction_snapshot_times
                              WHERE region = {region} AND house = {house.id}
                              ORDER BY at DESC LIMIT 1), 0) AS last_items
             FROM auction_snapshot_times WHERE region = {region} AND house = {house.id}"
        )
        .select_one_as()
        .await?
        .unwrap_or_default())
    }
}
