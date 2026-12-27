use std::collections::HashSet;

use laravel::Error;
use laravel::db::{self, Builder};
use laravel::model::{HasMany, HasOne, JoinRow, create, joined, model, row, update};
use laravel::time::Timestamp;
use zesquad_core::Region;
use zesquad_core::auctions::{self, House, ItemPrices, Snapshot};
use zesquad_core::market::DayPrice;
use zesquad_core::pricing::OnSale;
use zesquad_core::sales::{ItemSales, Sales};

use super::{
    AuctionDay, AuctionDayPrice, AuctionDaySale, AuctionListings, AuctionPrice, AuctionSale,
    AuctionSnapshot, Item, Text,
};

/// Rows written in one statement.
const BATCH: usize = 1_000;

/// A house whose auctions are followed, and how that's going. Its methods count times in seconds
/// since the epoch, as zesquad-core does.
#[model]
pub struct AuctionHouse {
    pub id: i64,
    pub region: Text<Region>,
    /// Battle.net's id of it, the same in every region.
    pub number: u32,
    /// Last time it was asked for, successfully or not.
    pub checked_at: Option<Timestamp>,
    /// The last stored snapshot's (see [`Snapshot::fingerprint`]).
    pub fingerprint: Option<String>,
    /// The last finished day condensed (days since the epoch, UTC).
    pub condensed_through: Option<i64>,
    /// Why the last check failed.
    pub error: Option<String>,
    /// The `Last-Modified` of the items and commodities dumps in its last stored snapshot.
    pub items_modified: Option<String>,
    pub commodities_modified: Option<String>,

    #[has_many]
    pub snapshots: HasMany<AuctionSnapshot>,
    #[has_one(latest_of_many = AuctionSnapshot::taken_at)]
    pub last_snapshot: HasOne<Option<AuctionSnapshot>>,
    /// The last one with anything on sale: what prices are read from.
    #[has_one(latest_of_many = AuctionSnapshot::taken_at, filter = AuctionSnapshot::items_count.gt(0))]
    pub latest_snapshot: HasOne<Option<AuctionSnapshot>>,
    #[has_many]
    pub days: HasMany<AuctionDay>,
    #[has_one]
    pub listings: HasOne<Option<AuctionListings>>,
}

/// What a snapshot's dumps add for estimating sales (see [`zesquad_core::sales`]).
pub struct Turnover<'a> {
    /// When Battle.net made the dumps.
    pub taken_at: i64,
    /// The dumps' listings, packed, to compare the next ones with.
    pub listings: Vec<u8>,
    /// What sold since the snapshot before, when the two could be compared.
    pub sales: Option<&'a Sales>,
}

/// One snapshot's typical price (median) of an item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PricePoint {
    pub item: u32,
    pub at: i64,
    pub median: u64,
}

impl AuctionHouse {
    /// The row of `house`, added when it's first asked for.
    pub async fn of(house: House) -> laravel::Result<Self> {
        Self::first_or_create(
            Self::region.eq(Text(house.region)) & Self::number.eq(house.id),
            create!(Self { .. }),
        )
        .await
    }

    /// Every followed house with its row, in the order they're followed, read by `query` with
    /// the relationships it loads.
    pub async fn followed(query: Builder<Self>) -> laravel::Result<Vec<(House, Self)>> {
        let paired = |rows: Vec<Self>| -> Option<Vec<_>> {
            auctions::followed()
                .map(|house| {
                    let row = rows
                        .iter()
                        .find(|row| row.region.0 == house.region && row.number == house.id)?;
                    Some((house, row.clone()))
                })
                .collect()
        };
        if let Some(followed) = paired(query.get().await?) {
            return Ok(followed);
        }

        // Some never asked for: only before their first check.
        for house in auctions::followed() {
            Self::of(house).await?;
        }
        paired(query.get().await?).ok_or_else(|| Error::msg("a followed auction house has no row"))
    }

    /// When its latest snapshot with anything on sale was taken; needs `latest_snapshot` loaded.
    pub fn latest_at(&self) -> Option<i64> {
        self.latest_snapshot
            .as_ref()
            .map(|snapshot| snapshot.taken_at.as_second())
    }

    /// Stores the snapshot taken at `at`, and with `turnover` its listings and sales, unless it
    /// has the same auctions as the last one stored (Battle.net hasn't updated the dump yet).
    /// `true` when stored.
    pub async fn store(
        &mut self,
        at: i64,
        snapshot: &Snapshot,
        turnover: Option<Turnover<'_>>,
    ) -> laravel::Result<bool> {
        let taken_at = Timestamp::from_second(at)?;
        let fingerprint = format!("{:016x}", snapshot.fingerprint);
        let changed = self.fingerprint.as_ref() != Some(&fingerprint);

        db::transaction(async |_| {
            if changed {
                let sales = turnover.as_ref().and_then(|t| t.sales);
                self.insert_snapshot(taken_at, &snapshot.items, sales)
                    .await?;
            }
            if let Some(turnover) = turnover.filter(|_| changed) {
                // Not `update_or_create`, which would read the old listings first.
                let listings = row!(AuctionListings {
                    auction_house_id: self.id,
                    taken_at: Timestamp::from_second(turnover.taken_at)?,
                    listings: turnover.listings,
                });
                AuctionListings::upsert(
                    [listings],
                    [AuctionListings::auction_house_id],
                    (AuctionListings::taken_at, AuctionListings::listings),
                )
                .await?;
            }
            update!(self {
                checked_at: taken_at,
                fingerprint,
                error: None
            })
            .await?;

            Ok(changed)
        })
        .await
    }

    async fn insert_snapshot(
        &self,
        taken_at: Timestamp,
        prices: &[ItemPrices],
        sales: Option<&Sales>,
    ) -> laravel::Result<()> {
        let sold = sales.map_or(&[][..], |sales| &sales.items);
        let snapshot = create!(self.snapshots() {
            taken_at,
            items_count: prices.len() as u64,
            compared: sales.map(|sales| sales.seconds),
            sold: sales.map(|_| sold.iter().map(|item| item.sold).sum::<u64>()),
        })
        .await?;

        // Items never seen before get a row for the item lookups to fill in. Few are, so reading
        // the ids known is quicker than offering every item's.
        let known: HashSet<u32> = Item::query()
            .pluck::<_, u32>(Item::id)
            .await?
            .into_iter()
            .collect();
        let seen = prices.iter().map(|price| price.item);
        let new: HashSet<u32> = seen
            .chain(sold.iter().map(|item| item.item))
            .filter(|id| !known.contains(id))
            .collect();
        Item::want(new).await?;

        for prices in prices.chunks(BATCH) {
            let rows: Vec<_> = prices
                .iter()
                .map(|price| {
                    let row = joined!(AuctionPrice {
                        min_price: price.min_price,
                        median_price: price.median_price,
                        quantity: price.quantity,
                        auctions: price.auctions,
                    });
                    (price.item, row)
                })
                .collect();
            snapshot.items().attach(rows).await?;
        }
        for sold in sold.chunks(BATCH) {
            let rows: Vec<_> = sold
                .iter()
                .map(|item| {
                    let row = joined!(AuctionSale {
                        sold: item.sold,
                        value: item.value,
                        high: item.high,
                    });
                    (item.item, row)
                })
                .collect();
            snapshot.sold_items().attach(rows).await?;
        }

        Ok(())
    }

    /// Condenses the finished days (before `now`'s) into daily prices, then deletes snapshots
    /// older than `keep_days` whole days. Snapshots are only deleted once their day is
    /// condensed, so a long pause loses nothing.
    pub async fn condense(&mut self, now: i64, keep_days: i64) -> laravel::Result<()> {
        let today = auctions::day(now);
        let from = self
            .condensed_through
            .map(|through| AuctionSnapshot::since((through + 1) * auctions::DAY))
            .transpose()?;
        let first: Option<Timestamp> = self
            .snapshots()
            .filter(from)
            .min(AuctionSnapshot::taken_at)
            .await?;

        for day in first.map_or(today, |at| auctions::day(at.as_second()))..today {
            self.condense_one(day).await?;
        }
        if let Some(through) = self.condensed_through {
            let keep_from = (today - keep_days).min(through + 1) * auctions::DAY;
            self.delete_before(keep_from).await?;
        }

        Ok(())
    }

    /// Deletes the snapshots taken before `at`, with their prices and sales.
    async fn delete_before(&self, at: i64) -> laravel::Result<()> {
        let old: Vec<i64> = self
            .snapshots()
            .filter(AuctionSnapshot::before(at)?)
            .pluck(AuctionSnapshot::id)
            .await?;
        if old.is_empty() {
            return Ok(());
        }

        db::transaction(async |_| {
            db::table(AuctionPrice::TABLE)
                .filter(AuctionPrice::auction_snapshot_id.is_in(&old))
                .delete()
                .await?;
            db::table(AuctionSale::TABLE)
                .filter(AuctionSale::auction_snapshot_id.is_in(&old))
                .delete()
                .await?;
            self.snapshots()
                .filter(AuctionSnapshot::id.is_in(&old))
                .delete()
                .await
        })
        .await
        .map(drop)
    }

    /// Condenses one `day` into prices and sales.
    #[tracing::instrument(name = "condense day", skip(self), fields(region = %self.region.0, house = self.number))]
    async fn condense_one(&mut self, day: i64) -> laravel::Result<()> {
        let snapshots = self
            .snapshots()
            .filter(
                AuctionSnapshot::since(day * auctions::DAY)?
                    & AuctionSnapshot::before((day + 1) * auctions::DAY)?,
            )
            .get()
            .await?;
        if snapshots.is_empty() {
            // Nothing fetched all day.
            update!(self {
                condensed_through: day
            })
            .await?;
            return Ok(());
        }
        let compared: i64 = snapshots.iter().filter_map(|taken| taken.compared).sum();
        let ids: Vec<i64> = snapshots.iter().map(|taken| taken.id).collect();
        let prices: Vec<_> = AuctionPrice::read(AuctionPrice::auction_snapshot_id.is_in(&ids))
            .await?
            .chunk_by(|a, b| a.item == b.item)
            .filter_map(|rows| auctions::daily(rows[0].item, rows))
            .collect();

        db::transaction(async |_| {
            let condensed = create!(self.days() {
                day,
                compared: (compared > 0).then_some(compared),
            })
            .await?;
            for prices in prices.chunks(BATCH) {
                let rows: Vec<_> = prices
                    .iter()
                    .map(|price| {
                        let row = joined!(AuctionDayPrice {
                            min_price: price.min_price,
                            median_price: price.median_price,
                            low_price: price.low_price,
                            max_price: price.max_price,
                            quantity: price.quantity,
                            auctions: price.auctions,
                            snapshots: price.snapshots,
                        });
                        (price.item, row)
                    })
                    .collect();
                condensed.items().attach(rows).await?;
            }
            let sales = db::table(AuctionSale::TABLE)
                .filter(AuctionSale::auction_snapshot_id.is_in(&ids))
                .group_by([AuctionSale::item_id])
                .select((
                    db::expr(condensed.id).alias("auction_day_id"),
                    AuctionSale::item_id,
                    AuctionSale::sold.sum().alias("sold"),
                    AuctionSale::value.sum().alias("value"),
                ));
            db::table(AuctionDaySale::TABLE)
                .insert_using(["auction_day_id", "item_id", "sold", "value"], sales)
                .await?;
            update!(self {
                condensed_through: day
            })
            .await?;

            Ok(())
        })
        .await
    }

    /// Every item's typical price on `day`; none when it isn't condensed.
    pub async fn day_prices(&self, day: i64) -> laravel::Result<Vec<DayPrice>> {
        match self.days().filter(AuctionDay::day.eq(day)).first().await? {
            Some(day) => day.prices().await,
            None => Ok(Vec::new()),
        }
    }

    /// `items`' prices in the latest snapshot, and when it was taken; `None` without one, or
    /// with `since` without any taken by then, so an old snapshot never passes for now.
    pub async fn prices_now(
        &self,
        items: &[u32],
        since: Option<i64>,
    ) -> laravel::Result<Option<(i64, Vec<ItemPrices>)>> {
        let recent = since.map(AuctionSnapshot::since).transpose()?;
        // Straight from the index: `latest_snapshot()` reads all the house's snapshots.
        let latest = self
            .snapshots()
            .filter(AuctionSnapshot::items_count.gt(0))
            .filter(recent)
            .latest(AuctionSnapshot::taken_at)
            .first()
            .await?;
        let Some(latest) = latest else {
            return Ok(None);
        };

        Ok(Some((
            latest.taken_at.as_second(),
            latest.prices_of(items).await?,
        )))
    }

    /// What's on sale of `items` in the last stored dumps, and when Battle.net made them;
    /// `None` without listings, or with `since` without any made by then, so an old dump never
    /// passes for now.
    pub async fn on_sale(
        &self,
        items: &[u32],
        since: Option<i64>,
    ) -> laravel::Result<Option<(i64, OnSale)>> {
        let since = since.map(Timestamp::from_second).transpose()?;
        let recent = since.map(|since| AuctionListings::taken_at.ge(since));

        match self.listings().filter(recent).first().await? {
            Some(last) => last.on_sale(items).await.map(Some),
            None => Ok(None),
        }
    }

    /// The median price of `items` in each snapshot since `since`, by item, then time, for the
    /// items that were on sale. Looks each item up in each snapshot by key, so it stays quick
    /// with weeks of data.
    pub async fn series(&self, items: &[u32], since: i64) -> laravel::Result<Vec<PricePoint>> {
        let rows: Vec<(u32, Timestamp, u64)> = self
            .snapshots()
            .filter(AuctionSnapshot::since(since)?)
            .join(
                AuctionPrice::TABLE,
                AuctionPrice::auction_snapshot_id.eq(AuctionSnapshot::id)
                    & AuctionPrice::item_id.is_in(items),
            )
            .order_by(AuctionPrice::item_id)
            .order_by(AuctionSnapshot::taken_at)
            .select_column(AuctionPrice::item_id)
            .add_select((AuctionSnapshot::taken_at, AuctionPrice::median_price))
            .get()
            .await?;

        Ok(rows
            .into_iter()
            .map(|(item, at, median)| PricePoint {
                item,
                at: at.as_second(),
                median,
            })
            .collect())
    }

    /// The sales of every item since `since`, or of `items` only, by item; `seconds` is how much
    /// of that time was compared.
    pub async fn sales(&self, since: i64, items: Option<&[u32]>) -> laravel::Result<Sales> {
        let snapshots = self.snapshots().filter(AuctionSnapshot::since(since)?);
        let seconds: Option<i64> = snapshots.sum(AuctionSnapshot::compared).await?;
        let rows: Vec<(u32, u64, u64)> = db::table(AuctionSale::TABLE)
            .filter(
                AuctionSale::auction_snapshot_id
                    .is_in(snapshots.select_column(AuctionSnapshot::id)),
            )
            .filter(items.map(|items| AuctionSale::item_id.is_in(items)))
            .group_by([AuctionSale::item_id])
            .order_by(AuctionSale::item_id)
            .select((
                AuctionSale::item_id,
                AuctionSale::sold.sum().alias("sold"),
                AuctionSale::value.sum().alias("value"),
            ))
            .get()
            .await?;

        Ok(Sales {
            seconds: seconds.unwrap_or_default(),
            items: rows
                .into_iter()
                .map(|(item, sold, value)| ItemSales {
                    item,
                    sold,
                    value,
                    // Summed over many comparisons: not kept.
                    high: 0,
                })
                .collect(),
        })
    }
}
