use laravel::db;
use zesquad_core::auctions::{House, ItemPrices, Snapshot};
use zesquad_core::sales::Sales;

use super::AuctionListings;

/// Rows written in one statement.
const BATCH: usize = 1_000;

/// A house's prices at one time (about hourly), a row per item.
pub struct AuctionSnapshot;

/// What a snapshot's dumps add for estimating sales (see [`zesquad_core::sales`]).
pub struct Turnover<'a> {
    /// The dumps' listings, to compare the next ones with.
    pub listings: &'a AuctionListings,
    /// What sold since the snapshot before, when the two could be compared.
    pub sales: Option<&'a Sales>,
}

/// One snapshot's typical price (median) of an item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, db::FromRow)]
pub struct PricePoint {
    pub item: u32,
    pub at: i64,
    pub median: u64,
}

/// An item's row in a snapshot: item, lowest and median price, units, auctions.
type Row = (u32, u64, u64, u64, u64);

fn prices((item, min_price, median_price, quantity, auctions): Row) -> ItemPrices {
    ItemPrices {
        item,
        min_price,
        median_price,
        quantity,
        auctions,
    }
}

impl AuctionSnapshot {
    /// Stores `house`'s snapshot taken at `at`, and with `turnover` its listings and sales,
    /// unless it has the same auctions as the last one stored (Battle.net hasn't updated the
    /// dump yet). `true` when stored.
    pub async fn store(
        house: House,
        at: i64,
        snapshot: &Snapshot,
        turnover: Option<Turnover<'_>>,
    ) -> laravel::Result<bool> {
        let region = house.region.as_str();
        let fingerprint = format!("{:016x}", snapshot.fingerprint);

        db::transaction(async |_| {
            let last: Option<Option<String>> = db::query!(
                "SELECT fingerprint FROM auction_houses
                 WHERE region = {region} AND house = {house.id}"
            )
            .scalar()
            .await?;
            let changed = last.flatten().as_ref() != Some(&fingerprint);

            if changed {
                let sales = turnover.as_ref().and_then(|t| t.sales);
                insert_prices(house, at, snapshot).await?;
                insert_sales(house, at, snapshot.items.len(), sales).await?;
                if let Some(Turnover { listings, .. }) = turnover {
                    db::query!(
                        "INSERT OR REPLACE INTO auction_listings (region, house, taken, listings)
                         VALUES ({region}, {house.id}, {listings.taken}, {listings.listings})"
                    )
                    .insert()
                    .await?;
                }
            }
            db::query!(
                "INSERT INTO auction_houses (region, house, checked_at, fingerprint)
                 VALUES ({region}, {house.id}, {at}, {fingerprint})
                 ON CONFLICT (region, house) DO UPDATE
                 SET checked_at = excluded.checked_at, fingerprint = excluded.fingerprint,
                     error = NULL"
            )
            .insert()
            .await?;

            Ok(changed)
        })
        .await
    }

    /// When the latest snapshot of `house` with any items was taken. From the list of
    /// snapshots: counting the prices would read every row of the house.
    pub async fn latest_at(house: House) -> laravel::Result<Option<i64>> {
        let region = house.region.as_str();
        let at: Option<Option<i64>> = db::query!(
            "SELECT MAX(at) FROM auction_snapshot_times
             WHERE region = {region} AND house = {house.id} AND items > 0"
        )
        .scalar()
        .await?;

        Ok(at.flatten())
    }

    /// The latest snapshot of `house`: when it was taken and its prices by item.
    pub async fn latest(house: House) -> laravel::Result<Option<(i64, Vec<ItemPrices>)>> {
        let Some(at) = Self::latest_at(house).await? else {
            return Ok(None);
        };

        Ok(Some((at, Self::between(house, at, at + 1).await?)))
    }

    /// `house`'s prices from snapshots in `[from, to)`, by item, then time.
    pub async fn between(house: House, from: i64, to: i64) -> laravel::Result<Vec<ItemPrices>> {
        let region = house.region.as_str();
        let rows: Vec<Row> = db::query!(
            "SELECT item, min_price, median_price, quantity, auctions FROM auction_snapshots
             WHERE region = {region} AND house = {house.id} AND at >= {from} AND at < {to}
             ORDER BY item, at"
        )
        .select_as()
        .await?;

        Ok(rows.into_iter().map(prices).collect())
    }

    /// `items`' prices in `house`'s latest snapshot taken at or after `since`, and when it was
    /// taken; `None` without one that recent, so an old snapshot never passes for now.
    pub async fn items_now(
        house: House,
        items: &[u32],
        since: i64,
    ) -> laravel::Result<Option<(i64, Vec<ItemPrices>)>> {
        let Some(at) = Self::latest_at(house).await?.filter(|&at| at >= since) else {
            return Ok(None);
        };
        if items.is_empty() {
            return Ok(Some((at, Vec::new())));
        }

        let region = house.region.as_str();
        let rows: Vec<Row> = db::query!(
            "SELECT item, min_price, median_price, quantity, auctions FROM auction_snapshots
             WHERE region = {region} AND house = {house.id} AND at = {at} AND item IN ({...items})"
        )
        .select_as()
        .await?;

        Ok(Some((at, rows.into_iter().map(prices).collect())))
    }

    /// `item`'s prices in `house`'s latest snapshot, and when that was; `None` when it isn't on
    /// sale there now (or nothing was collected).
    pub async fn item_now(house: House, item: u32) -> laravel::Result<Option<(i64, ItemPrices)>> {
        let latest = Self::items_now(house, &[item], i64::MIN).await?;

        Ok(latest.and_then(|(at, prices)| Some((at, prices.into_iter().next()?))))
    }

    /// The median price of `items` in each of `house`'s snapshots since `since`, by item, then
    /// time, for the items that were on sale. Looks each item up in each snapshot by key, so it
    /// stays quick with weeks of data.
    pub async fn series(
        house: House,
        items: &[u32],
        since: i64,
    ) -> laravel::Result<Vec<PricePoint>> {
        if items.is_empty() {
            return Ok(Vec::new());
        }
        let region = house.region.as_str();

        db::query!(
            "SELECT s.item, s.at, s.median_price AS median
             FROM auction_snapshot_times t
             JOIN auction_snapshots s
               ON s.region = t.region AND s.house = t.house AND s.at = t.at
              AND s.item IN ({...items})
             WHERE t.region = {region} AND t.house = {house.id} AND t.at >= {since}
             ORDER BY s.item, s.at"
        )
        .select_as()
        .await
    }

    /// Deletes `house`'s snapshots, their times and sales from before `keep_from`.
    pub async fn prune(house: House, keep_from: i64) -> laravel::Result<()> {
        let region = house.region.as_str();

        for query in [
            db::query!(
                "DELETE FROM auction_snapshots
                 WHERE region = {region} AND house = {house.id} AND at < {keep_from}"
            ),
            db::query!(
                "DELETE FROM auction_snapshot_times
                 WHERE region = {region} AND house = {house.id} AND at < {keep_from}"
            ),
            db::query!(
                "DELETE FROM auction_sales
                 WHERE region = {region} AND house = {house.id} AND at < {keep_from}"
            ),
        ] {
            query.delete().await?;
        }

        Ok(())
    }
}

/// Writes a snapshot's prices, and a row for each item never seen before, for the item lookups
/// to fill in.
async fn insert_prices(house: House, at: i64, snapshot: &Snapshot) -> laravel::Result<()> {
    let region = house.region.as_str();

    for items in snapshot.items.chunks(BATCH) {
        db::query!(
            "INSERT OR REPLACE INTO auction_snapshots
             (region, house, at, item, min_price, median_price, quantity, auctions)
             SELECT {region}, {house.id}, {at}, * FROM (
                 VALUES {...items(item, min_price, median_price, quantity, auctions)}
             )"
        )
        .insert()
        .await?;
    }
    db::query!(
        "INSERT OR IGNORE INTO items (id)
         SELECT item FROM auction_snapshots
         WHERE region = {region} AND house = {house.id} AND at = {at}"
    )
    .insert()
    .await?;

    Ok(())
}

/// Writes a snapshot of `items` items to the list, and what sold since the one before.
async fn insert_sales(
    house: House,
    at: i64,
    items: usize,
    sales: Option<&Sales>,
) -> laravel::Result<()> {
    let region = house.region.as_str();
    let compared = sales.map(|s| s.seconds);
    let units: Option<u64> = sales.map(|s| s.items.iter().map(|i| i.sold).sum());

    db::query!(
        "INSERT OR REPLACE INTO auction_snapshot_times (region, house, at, items, compared, sold)
         VALUES ({region}, {house.id}, {at}, {items}, {compared}, {units})"
    )
    .insert()
    .await?;

    for sold in sales.map_or(&[][..], |s| &s.items).chunks(BATCH) {
        db::query!(
            "INSERT OR REPLACE INTO auction_sales (region, house, at, item, sold, value, high)
             SELECT {region}, {house.id}, {at}, * FROM (
                 VALUES {...sold(item, sold, value, high)}
             )"
        )
        .insert()
        .await?;
    }

    Ok(())
}
