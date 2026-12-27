//! The auction overview's rankings, kept in the database. Ranking a region reads its houses'
//! latest snapshots and two days of daily prices, about 90k rows and half a second on a small
//! server, but they only change when a snapshot is stored, a day condensed or item details
//! learned. So the auction sync ranks a region after its data changes ([`refresh`]) and the
//! page reads the result ([`load`]), ranking it itself only if the sync hasn't yet.
//!
//! The overview can be narrowed to a faction's or a ruleset's houses (a [`Scope`]). The data is
//! read once and every scope ranked from it, nine small rankings stored together.

use laravel::model::create;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use tracing::Instrument as _;
use zesquad_core::Region;
use zesquad_core::auctions::{self, Faction, House, ItemPrices, Scope};
use zesquad_core::crafting;
use zesquad_core::market;
use zesquad_core::sales::Sales;

use crate::models::{AuctionDay, AuctionHouse, AuctionRanking, Item, Text};

/// The stored format and ranking rules. Bump it when either changes, so rankings stored by an
/// older version are ranked again instead of read.
pub const VERSION: i64 = 9;
/// Rows each overview list keeps: the page shows the first few until more are asked for.
pub const ROWS: usize = 25;
/// The pools whose factions' prices are compared; a gap's `pool` indexes this.
pub const POOLS: [auctions::Pool; 2] = [auctions::Pool::Pvp, auctions::Pool::Pve];

/// The rankings behind the overview of one region. A move's or bargain's `house` indexes
/// `houses`.
#[derive(Debug, Serialize, Deserialize)]
pub struct Ranked {
    /// The region's followed houses; not stored, as they're the code's (their ids are in the
    /// source a ranking is stored with).
    #[serde(skip)]
    pub houses: Vec<House>,
    /// The last finished day the moves are from.
    pub last_day: Option<i64>,
    pub rising: Vec<market::Move>,
    pub falling: Vec<market::Move>,
    pub gaps: Vec<market::Gap>,
    pub bargains: Vec<market::Bargain>,
    pub biggest: Vec<market::Market>,
    /// What sold for the most a day over the day before the latest snapshot.
    pub sold: Vec<market::Sold>,
    /// The cooldown crafts in each house, most profitable first: the overview shows one
    /// house's, as a character crafts and sells in its own.
    pub crafts: Vec<market::Margin>,
}

impl Ranked {
    /// Every item ranked, for looking their names up.
    pub fn items(&self) -> Vec<u32> {
        self.rising
            .iter()
            .chain(&self.falling)
            .map(|m| m.item)
            .chain(self.gaps.iter().map(|g| g.item))
            .chain(self.bargains.iter().map(|b| b.item))
            .chain(self.biggest.iter().map(|m| m.item))
            .chain(self.sold.iter().map(|s| s.item))
            .chain(self.crafts.iter().flat_map(|m| {
                let reagents = crafting::recipe_for(m.craft).map_or(&[][..], |r| r.reagents);
                std::iter::once(m.craft).chain(reagents.iter().map(|r| r.item))
            }))
            .collect()
    }

    /// A house's label and the class colouring it.
    pub fn house(&self, i: usize) -> (String, &'static str) {
        let house = self.houses[i];
        let class = match house.faction {
            Faction::Alliance => "faction-alliance",
            Faction::Horde => "faction-horde",
        };
        (house.label(), class)
    }
}

fn houses(region: Region) -> Vec<House> {
    auctions::followed()
        .filter(|h| h.region == region)
        .collect()
}

/// The region's followed houses with their rows and latest snapshots, in `houses`' order.
async fn followed(region: Region) -> laravel::Result<Vec<(House, AuctionHouse)>> {
    let mut followed =
        AuctionHouse::followed(AuctionHouse::query().with(AuctionHouse::latest_snapshot)).await?;
    followed.retain(|(house, _)| house.region == region);

    Ok(followed)
}

/// What `region`'s ranking is made from: each house with its latest snapshot and last
/// condensed day, and when vendor prices last changed. A ranking made from the same is
/// current. A few small reads by key.
async fn source(region: Region) -> laravel::Result<String> {
    let houses: Vec<_> = followed(region)
        .await?
        .iter()
        .map(|(house, row)| (house.id, row.latest_at(), row.condensed_through))
        .collect();
    let items = Item::changed_at().await?.map(Timestamp::as_second);

    Ok(serde_json::to_string(&(houses, items))?)
}

/// What a region's rankings are made from, read once for every scope. Indexes follow `houses`.
struct Data {
    houses: Vec<House>,
    /// Each house's latest prices.
    latest: Vec<Vec<ItemPrices>>,
    /// Each house's moves on the region's last finished day; empty for a house behind.
    moves: Vec<Vec<market::Move>>,
    /// Each house's sales in the 24 hours up to the region's latest snapshot.
    sold: Vec<Sales>,
    /// Faction gaps, by pool (indexing [`POOLS`]).
    gaps: Vec<Vec<market::Gap>>,
    /// Each house's listings under the vendor price.
    bargains: Vec<Vec<market::Bargain>>,
    /// Each house's cooldown crafts.
    margins: Vec<Vec<market::Margin>>,
    last_day: Option<i64>,
}

/// Reads what `region`'s rankings are made from: the houses' latest snapshots, two days of
/// daily prices and a day of sales. Sales are up to the latest snapshot, not up to now, so the
/// rankings only change with their [`source`].
async fn read(region: Region) -> laravel::Result<Data> {
    let rows = followed(region).await?;
    let houses: Vec<House> = rows.iter().map(|&(house, _)| house).collect();
    let vendor = Item::vendor_prices().await?;
    let latest_at = rows.iter().filter_map(|(_, row)| row.latest_at()).max();
    // Moves are from the region's last finished day; a house that's behind (its fetches failing,
    // say) is left out rather than mixing in an older day.
    let last_day = rows
        .iter()
        .filter_map(|(_, row)| row.condensed_through)
        .max();
    // Priced from the listings, as the cooldowns page prices them.
    let crafted = crafting::items(crafting::cooldowns().map(|(r, _)| r));

    let (mut latest, mut sold) = (Vec::new(), Vec::new());
    let (mut moves, mut margins) = (Vec::new(), Vec::new());
    for (i, (_, row)) in rows.iter().enumerate() {
        latest.push(match row.latest_snapshot.as_ref() {
            Some(snapshot) => snapshot.prices().await?,
            None => Vec::new(),
        });
        sold.push(match latest_at {
            Some(at) => row.sales(at - auctions::DAY, None).await?,
            None => Sales::default(),
        });
        moves.push(
            match last_day.filter(|_| row.condensed_through == last_day) {
                Some(day) => {
                    let now = day_prices(row, day).await?;
                    let before = day_prices(row, day - 1).await?;
                    market::moves(i, &before, &now)
                }
                None => Vec::new(),
            },
        );
        let on_sale = row.on_sale(&crafted, None).await?;
        margins.push(on_sale.map_or_else(Vec::new, |(_, on_sale)| market::margins(i, &on_sale)));
    }
    let gaps = POOLS
        .into_iter()
        .enumerate()
        .map(|(p, pool)| {
            let side = |faction| {
                houses
                    .iter()
                    .position(|h| h.pool == pool && h.faction == faction)
            };
            match (side(Faction::Alliance), side(Faction::Horde)) {
                (Some(a), Some(h)) => {
                    market::gaps(p, (&latest[a], &sold[a]), (&latest[h], &sold[h]))
                }
                _ => Vec::new(),
            }
        })
        .collect();
    let bargains = latest
        .iter()
        .enumerate()
        .map(|(i, prices)| market::under_vendor(i, prices, |id| vendor.get(&id).copied()))
        .collect();
    Ok(Data {
        houses,
        latest,
        moves,
        sold,
        gaps,
        bargains,
        margins,
        last_day,
    })
}

/// Every item's prices in `house` on `day`; none when it isn't condensed.
async fn day_prices(house: &AuctionHouse, day: i64) -> laravel::Result<Vec<market::DayPrice>> {
    match house.days().filter(AuctionDay::day.eq(day)).first().await? {
        Some(day) => day.prices().await,
        None => Ok(Vec::new()),
    }
}

/// Ranks the houses in `scope`: the last day's movers, listings under the vendor price, the
/// biggest markets, what sold most and what cooldown crafts make. Faction gaps compare both
/// factions, so only the ruleset narrows them.
fn rank(data: &Data, scope: Scope) -> Ranked {
    let picked: Vec<usize> = (0..data.houses.len())
        .filter(|&i| scope.contains(data.houses[i]))
        .collect();
    let moves = picked.iter().flat_map(|&i| data.moves[i].clone()).collect();
    let (rising, falling) = market::rising_and_falling(moves, ROWS);
    let gaps = POOLS
        .into_iter()
        .zip(&data.gaps)
        .filter(|(pool, _)| scope.pool.is_none_or(|p| p == *pool))
        .flat_map(|(_, gaps)| gaps.iter().copied())
        .collect();
    let bargains = picked
        .iter()
        .flat_map(|&i| data.bargains[i].iter().copied())
        .collect();
    let margins = picked
        .iter()
        .flat_map(|&i| data.margins[i].iter().copied())
        .collect();
    let latest: Vec<&[ItemPrices]> = picked.iter().map(|&i| data.latest[i].as_slice()).collect();
    let sold: Vec<(&Sales, &[ItemPrices])> = picked
        .iter()
        .map(|&i| (&data.sold[i], data.latest[i].as_slice()))
        .collect();
    Ranked {
        houses: data.houses.clone(),
        last_day: data.last_day,
        rising,
        falling,
        gaps: market::top_gaps(gaps, ROWS),
        bargains: market::top_bargains(bargains, ROWS),
        biggest: market::biggest(&latest, ROWS),
        sold: market::most_sold(&sold, ROWS),
        crafts: market::by_profit(margins),
    }
}

/// `region`'s rankings, one per scope in [`Scope::all`]'s order, and whether they were ranked
/// now: the stored ones if they're current (made by this [`VERSION`] from the same
/// [`source`]), else ranked again and stored. Checking costs a few small reads; reading the
/// data is the half second, and ranking every scope from it a few milliseconds more.
async fn current(region: Region) -> laravel::Result<(Vec<Ranked>, bool)> {
    // Read before ranking: data stored meanwhile then makes the next check rank again.
    let source = source(region).await?;
    let stored = AuctionRanking::query()
        .filter(AuctionRanking::region.eq(Text(region)))
        .first()
        .await?;
    // Why it's ranked again, logged with how long that took.
    let why = match &stored {
        None => "none stored",
        Some(s) if s.version != VERSION => "older version",
        Some(s) if s.source != source => "data changed",
        Some(_) => "unreadable",
    };
    let stored = stored
        .filter(|s| s.version == VERSION && s.source == source)
        .and_then(|s| match serde_json::from_value::<Vec<Ranked>>(s.ranked) {
            Ok(ranked) if ranked.len() == Scope::all().len() => Some(ranked),
            Ok(_) => None,
            Err(e) => {
                tracing::warn!(%region, "stored auction ranking unreadable, ranking again: {e}");
                None
            }
        });
    if let Some(mut ranked) = stored {
        for r in &mut ranked {
            r.houses = houses(region);
        }
        return Ok((ranked, false));
    }
    let ranked = rank_again(region, source, why)
        .instrument(tracing::info_span!("rank auction overview", %region, why))
        .await?;
    Ok((ranked, true))
}

/// Reads `region`'s data, ranks every scope and stores the result, for [`current`].
async fn rank_again(region: Region, source: String, why: &str) -> laravel::Result<Vec<Ranked>> {
    let started = std::time::Instant::now();
    let data = read(region).await?;
    let read_ms = started.elapsed().as_millis();
    let ranked: Vec<Ranked> = Scope::all().into_iter().map(|s| rank(&data, s)).collect();
    AuctionRanking::update_or_create(
        AuctionRanking::region.eq(Text(region)),
        create!(AuctionRanking {
            region: Text(region),
            version: VERSION,
            source,
            ranked: serde_json::to_value(&ranked)?,
        }),
    )
    .await?;
    tracing::info!(
        why,
        read_ms,
        total_ms = started.elapsed().as_millis(),
        "ranked the auction overview again"
    );
    Ok(ranked)
}

/// Ranks `region` again and stores it if its data changed since it was last ranked; the
/// auction sync calls this after each round, so visitors find it ranked. Returns whether it
/// ranked.
pub async fn refresh(region: Region) -> laravel::Result<bool> {
    Ok(current(region).await?.1)
}

/// `region`'s current ranking of the houses in `scope`, for the overview: usually the stored
/// one; ranked (and stored) on the spot when the data changed since, as when the sync hasn't
/// got to it yet or isn't running.
pub async fn load(region: Region, scope: Scope) -> laravel::Result<Ranked> {
    let i = Scope::all().iter().position(|&s| s == scope).unwrap_or(0);
    let (ranked, _) = current(region).await?;
    ranked
        .into_iter()
        .nth(i)
        .ok_or_else(|| laravel::Error::msg(format!("no ranking for {scope:?}")))
}
