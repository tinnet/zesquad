use laravel::db;
use zesquad_core::auctions::{self, DailyPrices, House};
use zesquad_core::market::DayPrice;

use super::{AuctionHouse, AuctionSnapshot};

/// Rows written in one statement.
const BATCH: usize = 1_000;

/// A house's finished day (UTC): its snapshots condensed to a row of prices and sales per item,
/// kept for good. Days count from the epoch.
pub struct AuctionDay;

impl AuctionDay {
    /// Condenses `house`'s finished days (before `now`'s) into daily prices, then deletes
    /// snapshots older than `keep_days` whole days. Snapshots are only deleted once their day is
    /// condensed, so a long pause loses nothing.
    pub async fn condense(house: House, now: i64, keep_days: i64) -> laravel::Result<()> {
        let region = house.region.as_str();
        let today = auctions::day(now);
        let mut through = AuctionHouse::of(house).await?.condensed_through;
        let from = through.map_or(i64::MIN, |t| (t + 1) * auctions::DAY);

        let first: Option<Option<i64>> = db::query!(
            "SELECT MIN(at) FROM auction_snapshots
             WHERE region = {region} AND house = {house.id} AND at >= {from}"
        )
        .scalar()
        .await?;
        for day in first.flatten().map_or(today, auctions::day)..today {
            Self::condense_one(house, day).await?;
            through = Some(day);
        }

        if let Some(through) = through {
            let keep_from = (today - keep_days).min(through + 1) * auctions::DAY;
            AuctionSnapshot::prune(house, keep_from).await?;
        }

        Ok(())
    }

    /// Condenses one `day` of `house` into prices and sales.
    #[tracing::instrument(name = "condense day", skip(house), fields(region = %house.region, house = house.id))]
    async fn condense_one(house: House, day: i64) -> laravel::Result<()> {
        let region = house.region.as_str();
        let (start, end) = (day * auctions::DAY, (day + 1) * auctions::DAY);
        let prices: Vec<DailyPrices> = AuctionSnapshot::between(house, start, end)
            .await?
            .chunk_by(|a, b| a.item == b.item)
            .filter_map(|rows| auctions::daily(rows[0].item, rows))
            .collect();

        db::transaction(async |_| {
            for prices in prices.chunks(BATCH) {
                db::query!(
                    "INSERT OR REPLACE INTO auction_daily
                     (region, house, day, item, min_price, median_price, low_price, max_price,
                      quantity, snapshots, auctions)
                     SELECT {region}, {house.id}, {day}, * FROM (
                         VALUES {...prices(item, min_price, median_price, low_price, max_price,
                                           quantity, snapshots, auctions)}
                     )"
                )
                .insert()
                .await?;
            }
            db::query!(
                "INSERT OR REPLACE INTO auction_daily_sales (region, house, day, item, sold, value)
                 SELECT region, house, {day}, item, SUM(sold), SUM(value) FROM auction_sales
                 WHERE region = {region} AND house = {house.id} AND at >= {start} AND at < {end}
                 GROUP BY item"
            )
            .insert()
            .await?;
            // How much of the day was compared, so its sales can be read as a rate.
            db::query!(
                "INSERT OR REPLACE INTO auction_days (region, house, day, compared)
                 SELECT {region}, {house.id}, {day}, SUM(compared) FROM auction_snapshot_times
                 WHERE region = {region} AND house = {house.id} AND at >= {start} AND at < {end}
                 HAVING SUM(compared) > 0"
            )
            .insert()
            .await?;
            db::query!(
                "UPDATE auction_houses SET condensed_through = {day}
                 WHERE region = {region} AND house = {house.id}"
            )
            .update()
            .await?;

            Ok(())
        })
        .await
    }

    /// `house`'s typical price of every item on `day`, with its auctions and units sold.
    pub async fn prices(house: House, day: i64) -> laravel::Result<Vec<DayPrice>> {
        let region = house.region.as_str();
        let rows: Vec<(u32, u64, u64, u64, u64, u64)> = db::query!(
            "SELECT d.item, d.median_price, d.quantity, d.snapshots, COALESCE(d.auctions, 0),
                    COALESCE(s.sold, 0)
             FROM auction_daily d
             LEFT JOIN auction_daily_sales s
               ON s.region = d.region AND s.house = d.house AND s.day = d.day AND s.item = d.item
             WHERE d.region = {region} AND d.house = {house.id} AND d.day = {day}"
        )
        .select_as()
        .await?;

        Ok(rows
            .into_iter()
            .map(
                |(item, median, quantity, snapshots, auctions, sold)| DayPrice {
                    item,
                    median,
                    quantity,
                    snapshots,
                    auctions,
                    sold,
                },
            )
            .collect())
    }
}
