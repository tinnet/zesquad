use std::collections::HashMap;

use zesquad_core::auctions;
use zesquad_core::candles::Reading;
use zesquad_core::time_of_day::{Compared, Point};

use super::{AuctionDay, AuctionHouse, AuctionSnapshot, Item};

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
        let days = AuctionDay::auction_house_id.eq(house.id) & AuctionDay::day.between(first, last);
        let sold: HashMap<i64, u64> = item
            .day_sales()
            .joined()
            .query(|query| query.filter(days.clone()))
            .get()
            .await?
            .into_iter()
            .map(|day| (day.id, day.join.sold))
            .collect();
        let days = item
            .days()
            .joined()
            .query(|query| query.filter(days).order_by(AuctionDay::day))
            .get()
            .await?;

        for day in days {
            let at = day.day * auctions::DAY;
            self.readings.push(Reading {
                at,
                median: day.join.median_price,
                low: day.join.low_price,
                high: day.join.max_price,
                lowest: day.join.min_price,
                quantity: day.join.quantity,
            });
            self.sales.extend(sold.get(&day.id).map(|&sold| (at, sold)));
        }

        Ok(())
    }

    async fn read_snapshots(
        &mut self,
        house: &AuctionHouse,
        item: &Item,
        since: i64,
    ) -> laravel::Result<()> {
        let snapshots =
            AuctionSnapshot::auction_house_id.eq(house.id) & AuctionSnapshot::since(since)?;
        let sold: HashMap<i64, u64> = item
            .sales()
            .joined()
            .query(|query| query.filter(snapshots.clone()))
            .get()
            .await?
            .into_iter()
            .map(|snapshot| (snapshot.id, snapshot.join.sold))
            .collect();
        let snapshots = item
            .snapshots()
            .joined()
            .query(|query| query.filter(snapshots).oldest(AuctionSnapshot::taken_at))
            .get()
            .await?;

        for snapshot in snapshots {
            let at = snapshot.taken_at.as_second();
            self.readings.push(Reading {
                at,
                median: snapshot.join.median_price,
                low: snapshot.join.median_price,
                high: snapshot.join.median_price,
                lowest: snapshot.join.min_price,
                quantity: snapshot.join.quantity,
            });
            self.sales
                .extend(sold.get(&snapshot.id).map(|&sold| (at, sold)));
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
