use std::collections::HashMap;

use laravel::model::JoinRow;
use laravel::time::Timestamp;
use zesquad_core::auctions;
use zesquad_core::candles::Reading;
use zesquad_core::time_of_day::{Compared, Point};

use super::{
    AuctionDay, AuctionDayPrice, AuctionDaySale, AuctionHouse, AuctionPrice, AuctionSale,
    AuctionSnapshot, Item,
};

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
    /// When some sold for a price, and the dearest unit's: how far up its listings buying
    /// reached, an hour at a time.
    pub reached: Vec<(i64, u64)>,
}

/// A day, its median, lowest and highest median, lowest listing, units on sale and units sold.
type DayRow = (i64, u64, u64, u64, u64, u64, Option<u64>);

impl AuctionHistory {
    /// `item`'s history in `house` since `since`: snapshots as far back as they're kept,
    /// condensed days before that.
    pub async fn of(house: &AuctionHouse, item: &Item, since: i64) -> laravel::Result<Self> {
        let first = house
            .snapshots()
            .filter(AuctionSnapshot::since(since)?)
            .oldest(AuctionSnapshot::taken_at)
            .first()
            .await?;
        // Days before the first snapshot's come condensed; that day itself may be partly
        // pruned, but its snapshots are the finer record.
        let last_day = first.as_ref().map_or(i64::MAX, |snapshot| {
            auctions::day(snapshot.taken_at.as_second()) - 1
        });
        let first_day = auctions::day(since);

        let mut history = Self::default();
        history
            .read_days(house, item, (first_day, last_day))
            .await?;
        if first.is_some() {
            history.read_snapshots(house, item, since).await?;
        }

        Ok(history)
    }

    async fn read_days(
        &mut self,
        house: &AuctionHouse,
        item: &Item,
        (first, last): (i64, i64),
    ) -> laravel::Result<()> {
        // One read by key for both, not a model per day and table.
        let days: Vec<DayRow> = house
            .days()
            .filter(AuctionDay::day.between(first, last))
            .join(
                AuctionDayPrice::TABLE,
                AuctionDayPrice::auction_day_id.eq(AuctionDay::id)
                    & AuctionDayPrice::item_id.eq(item.id),
            )
            .left_join(
                AuctionDaySale::TABLE,
                AuctionDaySale::auction_day_id.eq(AuctionDay::id)
                    & AuctionDaySale::item_id.eq(item.id),
            )
            .order_by(AuctionDay::day)
            .select_column(AuctionDay::day)
            .add_select((
                AuctionDayPrice::median_price,
                AuctionDayPrice::low_price,
                AuctionDayPrice::max_price,
                AuctionDayPrice::min_price,
                AuctionDayPrice::quantity,
                AuctionDaySale::sold,
            ))
            .get()
            .await?;

        for (day, median, low, high, lowest, quantity, sold) in days {
            let at = day * auctions::DAY;
            self.readings.push(Reading {
                at,
                median,
                low,
                high,
                lowest,
                quantity,
            });
            self.sales.extend(sold.map(|sold| (at, sold)));
        }

        Ok(())
    }

    async fn read_snapshots(
        &mut self,
        house: &AuctionHouse,
        item: &Item,
        since: i64,
    ) -> laravel::Result<()> {
        let snapshots: Vec<(Timestamp, u64, u64, u64, Option<u64>)> = house
            .snapshots()
            .filter(AuctionSnapshot::since(since)?)
            .join(
                AuctionPrice::TABLE,
                AuctionPrice::auction_snapshot_id.eq(AuctionSnapshot::id)
                    & AuctionPrice::item_id.eq(item.id),
            )
            .left_join(
                AuctionSale::TABLE,
                AuctionSale::auction_snapshot_id.eq(AuctionSnapshot::id)
                    & AuctionSale::item_id.eq(item.id),
            )
            .oldest(AuctionSnapshot::taken_at)
            .select_column(AuctionSnapshot::taken_at)
            .add_select((
                AuctionPrice::median_price,
                AuctionPrice::min_price,
                AuctionPrice::quantity,
                AuctionSale::sold,
            ))
            .get()
            .await?;

        for (taken_at, median, lowest, quantity, sold) in snapshots {
            let at = taken_at.as_second();
            self.readings.push(Reading {
                at,
                median,
                low: median,
                high: median,
                lowest,
                quantity,
            });
            self.sales.extend(sold.map(|sold| (at, sold)));
        }

        Ok(())
    }
}

impl AuctionHours {
    /// `item`'s in `house` since `since`.
    pub async fn of(house: &AuctionHouse, item: &Item, since: i64) -> laravel::Result<Self> {
        let kept = AuctionSnapshot::auction_house_id.eq(house.id) & AuctionSnapshot::since(since)?;
        let sales = item
            .sales()
            .joined()
            .query(|query| query.filter(kept.clone()))
            .get()
            .await?;
        let points = item
            .snapshots()
            .joined()
            .query(|query| query.filter(kept.clone()).oldest(AuctionSnapshot::taken_at))
            .get()
            .await?;
        let compared = AuctionSnapshot::query()
            .filter(kept & AuctionSnapshot::compared.is_not_null())
            .oldest(AuctionSnapshot::taken_at)
            .get()
            .await?;
        let sold: HashMap<i64, u64> = sales.iter().map(|sale| (sale.id, sale.join.sold)).collect();

        Ok(Self {
            points: points
                .into_iter()
                .map(|snapshot| Point {
                    at: snapshot.taken_at.as_second(),
                    lowest: snapshot.join.min_price,
                    median: snapshot.join.median_price,
                    quantity: snapshot.join.quantity,
                })
                .collect(),
            compared: compared
                .into_iter()
                .map(|snapshot| Compared {
                    at: snapshot.taken_at.as_second(),
                    seconds: snapshot.compared.unwrap_or_default(),
                    sold: sold.get(&snapshot.id).copied().unwrap_or_default(),
                    house_sold: snapshot.sold.unwrap_or_default(),
                })
                .collect(),
            reached: sales
                .into_iter()
                .filter(|sale| sale.join.high > 0)
                .map(|sale| (sale.taken_at.as_second(), sale.join.high))
                .collect(),
        })
    }
}
