use laravel::db;
use zesquad_core::auctions::{self, House};
use zesquad_core::candles::Reading;
use zesquad_core::time_of_day::{Compared, Point};

use super::AuctionHouse;

/// One item's prices and sales in a house, for its charts.
#[derive(Debug, Default)]
pub struct AuctionHistory {
    /// Each condensed day, then each snapshot after them, oldest first.
    pub readings: Vec<Reading>,
    /// Units sold: each condensed day's at its start, then each snapshot's.
    pub sales: Vec<(i64, u64)>,
}

/// One item's snapshots in a house, for its hours of the day ([`zesquad_core::time_of_day`]).
/// Only snapshots: condensed days have no hours.
#[derive(Debug, Default)]
pub struct AuctionHours {
    pub points: Vec<Point>,
    /// Every compared snapshot, with the item's and the whole house's units sold.
    pub compared: Vec<Compared>,
}

#[derive(db::FromRow)]
struct ReadingRow {
    at: i64,
    median: u64,
    low: u64,
    high: u64,
    lowest: u64,
    quantity: u64,
    /// `None` when not compared.
    sold: Option<u64>,
}

impl AuctionHistory {
    /// `item`'s history in `house` since `since`: snapshots as far back as they're kept,
    /// condensed days before that. Looks the item up by key in each day and each snapshot
    /// rather than scanning every item.
    pub async fn of(house: House, item: u32, since: i64) -> laravel::Result<Self> {
        let region = house.region.as_str();
        let first_snapshot: Option<Option<i64>> = db::query!(
            "SELECT MIN(at) FROM auction_snapshot_times
             WHERE region = {region} AND house = {house.id} AND at >= {since}"
        )
        .scalar()
        .await?;
        let first_snapshot = first_snapshot.flatten();

        // Days before the first snapshot's come condensed; that day itself may be partly
        // pruned, but its snapshots are the finer record.
        let last_day = first_snapshot.map_or(i64::MAX, |at| auctions::day(at) - 1);
        let last_day = AuctionHouse::of(house)
            .await?
            .condensed_through
            .map_or(i64::MIN, |t| t.min(last_day));
        let first_day = auctions::day(since);

        let mut history = Self::default();
        if last_day >= first_day {
            history.push(condensed(house, item, first_day, last_day).await?);
        }
        if let Some(from) = first_snapshot {
            history.push(snapshots(house, item, from).await?);
        }

        Ok(history)
    }

    fn push(&mut self, rows: Vec<ReadingRow>) {
        for row in rows {
            self.readings.push(Reading {
                at: row.at,
                median: row.median,
                low: row.low,
                high: row.high,
                lowest: row.lowest,
                quantity: row.quantity,
            });
            self.sales.extend(row.sold.map(|sold| (row.at, sold)));
        }
    }
}

async fn condensed(
    house: House,
    item: u32,
    first_day: i64,
    last_day: i64,
) -> laravel::Result<Vec<ReadingRow>> {
    let region = house.region.as_str();

    // Without a lowest median there's no highest either: a wick only up would read as never
    // lower.
    db::query!(
        "WITH RECURSIVE days(day) AS (
             SELECT {first_day} UNION ALL SELECT day + 1 FROM days WHERE day < {last_day}
         )
         SELECT d.day * 86400 AS at, d.median_price AS median,
                COALESCE(d.low_price, d.median_price) AS low,
                IIF(d.low_price IS NULL, d.median_price, d.max_price) AS high,
                d.min_price AS lowest, d.quantity, s.sold
         FROM days
         JOIN auction_daily d
           ON d.region = {region} AND d.house = {house.id} AND d.day = days.day
          AND d.item = {item}
         LEFT JOIN auction_daily_sales s
           ON s.region = d.region AND s.house = d.house AND s.day = d.day AND s.item = d.item
         ORDER BY d.day"
    )
    .select_as()
    .await
}

async fn snapshots(house: House, item: u32, from: i64) -> laravel::Result<Vec<ReadingRow>> {
    let region = house.region.as_str();

    db::query!(
        "SELECT t.at, s.median_price AS median, s.median_price AS low, s.median_price AS high,
                s.min_price AS lowest, s.quantity, x.sold
         FROM auction_snapshot_times t
         JOIN auction_snapshots s
           ON s.region = t.region AND s.house = t.house AND s.at = t.at AND s.item = {item}
         LEFT JOIN auction_sales x
           ON x.region = t.region AND x.house = t.house AND x.at = t.at AND x.item = {item}
         WHERE t.region = {region} AND t.house = {house.id} AND t.at >= {from}
         ORDER BY t.at"
    )
    .select_as()
    .await
}

impl AuctionHours {
    /// `item`'s in `house` since `since`.
    pub async fn of(house: House, item: u32, since: i64) -> laravel::Result<Self> {
        let region = house.region.as_str();
        let points: Vec<(i64, u64, u64, u64)> = db::query!(
            "SELECT t.at, s.min_price, s.median_price, s.quantity
             FROM auction_snapshot_times t
             JOIN auction_snapshots s
               ON s.region = t.region AND s.house = t.house AND s.at = t.at AND s.item = {item}
             WHERE t.region = {region} AND t.house = {house.id} AND t.at >= {since}
             ORDER BY t.at"
        )
        .select_as()
        .await?;
        let compared: Vec<(i64, i64, u64, u64)> = db::query!(
            "SELECT t.at, t.compared, COALESCE(x.sold, 0), COALESCE(t.sold, 0)
             FROM auction_snapshot_times t
             LEFT JOIN auction_sales x
               ON x.region = t.region AND x.house = t.house AND x.at = t.at AND x.item = {item}
             WHERE t.region = {region} AND t.house = {house.id} AND t.at >= {since}
               AND t.compared IS NOT NULL
             ORDER BY t.at"
        )
        .select_as()
        .await?;

        Ok(Self {
            points: points
                .into_iter()
                .map(|(at, lowest, median, quantity)| Point {
                    at,
                    lowest,
                    median,
                    quantity,
                })
                .collect(),
            compared: compared
                .into_iter()
                .map(|(at, seconds, sold, house_sold)| Compared {
                    at,
                    seconds,
                    sold,
                    house_sold,
                })
                .collect(),
        })
    }
}
