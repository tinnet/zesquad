//! The auction house overview: what moved, where the factions disagree, what sells for less
//! than a vendor pays, the biggest markets, what sells most and what cooldown crafts make. Pure
//! ranking over prices read elsewhere.
//!
//! Forever's markets are thin and jumpy: one cheap stack bought out can turn a 2c median into
//! 4s overnight, which is real but not news. So moves compare finished days (the median of a
//! day's hourly medians, steadier than one snapshot), need some volume on both days, and moves
//! and gaps are ranked by the money they involve (the price difference times the units on
//! sale), not by how many times dearer: otherwise penny items top every list.
//!
//! Ranking by money still lets one seller lead a list: a single stack of 20 listed at a
//! thousand times the going price is a big move by that measure. So every list but the bargains
//! needs a market under it: several auctions (more than one seller's whim) and, where a price
//! is compared, some units sold (a price nobody pays isn't a price). See [`MIN_AUCTIONS`] and
//! [`MIN_SOLD`].

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::auctions::{DAY, ItemPrices};
use crate::sales::Sales;

/// One item's typical price over a finished day in one house.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DayPrice {
    pub item: u32,
    /// The median of the day's snapshot medians, copper per unit.
    pub median: u64,
    /// Units on sale, on average over the day.
    pub quantity: u64,
    /// Snapshots the day had.
    pub snapshots: u64,
    /// Auctions on sale, on average over the day.
    pub auctions: u64,
    /// Units sold that day (see [`crate::sales`]).
    pub sold: u64,
}

/// Units on sale both days for a move to count: fewer is one seller's whim.
pub const MIN_UNITS: u64 = 20;
/// Snapshots both days for a move to count: a day mostly missed isn't a day's price.
pub const MIN_SNAPSHOTS: u64 = 12;
/// Auctions for a price to be a market's: a move's both days, a gap's both sides, a big
/// market's houses together. Fewer, and one or two listings set the median: a single stack of
/// 20 at a thousand times the going price was leading Rising.
pub const MIN_AUCTIONS: u64 = 5;
/// Units sold a day for a price to be one people pay: a move's both days (in its house), a
/// gap's both sides, and an item page's market not to read as thin. Under ten a day, a buyer
/// or two decide it, and an asking price nobody takes (faction gaps of ×1,000 on potions
/// listed by one seller) passes for a market.
pub const MIN_SOLD: u64 = 10;

/// An item's price in one house from one day to the next. `house` is the caller's index.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Move {
    pub item: u32,
    pub house: usize,
    pub before: u64,
    pub now: u64,
    /// Units on sale, the fewer of the two days.
    pub quantity: u64,
}

impl Move {
    /// The money the move involves (see [`weight`]). What moves are ranked by.
    #[must_use]
    pub fn weight(&self) -> u64 {
        weight(self.before, self.now, self.quantity)
    }
}

/// The items in `house` whose typical price changed from `before` to `now`, with enough on
/// sale and sold both days to mean something.
#[must_use]
pub fn moves(house: usize, before: &[DayPrice], now: &[DayPrice]) -> Vec<Move> {
    let enough = |d: &DayPrice| {
        d.quantity >= MIN_UNITS
            && d.snapshots >= MIN_SNAPSHOTS
            && d.auctions >= MIN_AUCTIONS
            && d.sold >= MIN_SOLD
            && d.median > 0
    };
    let before: BTreeMap<u32, &DayPrice> = before
        .iter()
        .filter(|d| enough(d))
        .map(|d| (d.item, d))
        .collect();
    now.iter()
        .filter(|d| enough(d))
        .filter_map(|d| {
            let b = before.get(&d.item)?;
            (b.median != d.median).then_some(Move {
                item: d.item,
                house,
                before: b.median,
                now: d.median,
                quantity: b.quantity.min(d.quantity),
            })
        })
        .collect()
}

/// The `n` biggest rises and the `n` biggest falls by [`Move::weight`], one per item (its
/// biggest in any house), biggest first.
#[must_use]
pub fn rising_and_falling(moves: Vec<Move>, n: usize) -> (Vec<Move>, Vec<Move>) {
    let (up, down): (Vec<Move>, Vec<Move>) = moves.into_iter().partition(|m| m.now > m.before);
    let mut up = best_per_item(up, |m| m.item, Move::weight);
    let mut down = best_per_item(down, |m| m.item, Move::weight);
    up.truncate(n);
    down.truncate(n);
    (up, down)
}

/// One item's price on both factions' houses of a pool.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Gap {
    pub item: u32,
    /// The caller's index of the pool.
    pub pool: usize,
    pub alliance: u64,
    pub horde: u64,
    /// Units on sale, the fewer of the two sides.
    pub quantity: u64,
}

impl Gap {
    /// How many times dearer the dearer side is.
    #[must_use]
    pub fn ratio(&self) -> f64 {
        ratio(self.alliance.max(self.horde), self.alliance.min(self.horde))
    }

    /// The money the gap involves (see [`weight`]). What gaps are ranked by.
    #[must_use]
    pub fn weight(&self) -> u64 {
        weight(self.alliance, self.horde, self.quantity)
    }
}

/// The money a price difference involves: the difference times the units on sale.
#[must_use]
pub fn weight(a: u64, b: u64, quantity: u64) -> u64 {
    a.abs_diff(b).saturating_mul(quantity)
}

/// Items on sale on both factions' houses of `pool` with enough auctions on each and enough
/// sold a day on each (by their `sold`, see [`sold_a_day`]), in no particular order (see
/// [`top_gaps`]).
#[must_use]
pub fn gaps(
    pool: usize,
    (alliance, alliance_sold): (&[ItemPrices], &Sales),
    (horde, horde_sold): (&[ItemPrices], &Sales),
) -> Vec<Gap> {
    let deep = |sold: &BTreeMap<u32, u64>, p: &ItemPrices| {
        p.auctions >= MIN_AUCTIONS
            && p.median_price > 0
            && sold.get(&p.item).is_some_and(|&n| n >= MIN_SOLD)
    };
    let (alliance_sold, horde_sold) = (sold_a_day(alliance_sold), sold_a_day(horde_sold));
    let horde: BTreeMap<u32, &ItemPrices> = horde
        .iter()
        .filter(|p| deep(&horde_sold, p))
        .map(|p| (p.item, p))
        .collect();
    alliance
        .iter()
        .filter(|p| deep(&alliance_sold, p))
        .filter_map(|a| {
            let h = horde.get(&a.item)?;
            (a.median_price != h.median_price).then_some(Gap {
                item: a.item,
                pool,
                alliance: a.median_price,
                horde: h.median_price,
                quantity: a.quantity.min(h.quantity),
            })
        })
        .collect()
}

/// The `n` biggest gaps by [`Gap::weight`] from several pools, one per item, biggest first.
#[must_use]
pub fn top_gaps(all: Vec<Gap>, n: usize) -> Vec<Gap> {
    let mut top = best_per_item(all, |g| g.item, Gap::weight);
    top.truncate(n);
    top
}

/// A listing a vendor would pay more for than it costs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bargain {
    pub item: u32,
    pub house: usize,
    /// The cheapest listing, per unit.
    pub price: u64,
    /// What a vendor pays for one.
    pub vendor: u64,
}

impl Bargain {
    /// Copper made per unit by buying it and selling it to a vendor.
    #[must_use]
    pub fn profit(&self) -> u64 {
        self.vendor.saturating_sub(self.price)
    }
}

/// Items in `house` whose cheapest listing is below what a vendor pays (`vendor`), in no
/// particular order (see [`top_bargains`]).
#[must_use]
pub fn under_vendor(
    house: usize,
    prices: &[ItemPrices],
    vendor: impl Fn(u32) -> Option<u64>,
) -> Vec<Bargain> {
    prices
        .iter()
        .filter_map(|p| {
            let v = vendor(p.item)?;
            (p.min_price < v).then_some(Bargain {
                item: p.item,
                house,
                price: p.min_price,
                vendor: v,
            })
        })
        .collect()
}

/// The `n` best bargains from several houses, one per item (its most profitable), most profit
/// first.
#[must_use]
pub fn top_bargains(all: Vec<Bargain>, n: usize) -> Vec<Bargain> {
    let mut top = best_per_item(all, |b| b.item, Bargain::profit);
    top.truncate(n);
    top
}

/// One item's market across a region's houses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Market {
    pub item: u32,
    /// Copper's worth on sale.
    pub value: u64,
    pub quantity: u64,
}

/// The `n` items with the most worth on sale across `houses` (units times the median), most
/// first; only items with [`MIN_AUCTIONS`] across them, so one dear listing isn't a market.
#[must_use]
pub fn biggest(houses: &[&[ItemPrices]], n: usize) -> Vec<Market> {
    let mut by_item: BTreeMap<u32, Market> = BTreeMap::new();
    let mut auctions: BTreeMap<u32, u64> = BTreeMap::new();
    for prices in houses {
        for p in *prices {
            *auctions.entry(p.item).or_default() += p.auctions;
            let m = by_item.entry(p.item).or_insert(Market {
                item: p.item,
                value: 0,
                quantity: 0,
            });
            m.value = m
                .value
                .saturating_add(p.quantity.saturating_mul(p.median_price));
            m.quantity = m.quantity.saturating_add(p.quantity);
        }
    }
    let mut markets: Vec<Market> = by_item
        .into_values()
        .filter(|m| auctions.get(&m.item).is_some_and(|&a| a >= MIN_AUCTIONS))
        .collect();
    markets.sort_by(|a, b| b.value.cmp(&a.value).then(a.item.cmp(&b.item)));
    markets.truncate(n);
    markets
}

/// A craft that can only be made every day or few: one of `makes` from `from`'s reagents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Craft {
    pub makes: u32,
    /// Each reagent and how many it takes.
    pub from: &'static [(u32, u64)],
}

/// The cooldown crafts whose reagents and results are traded. A [`Margin`]'s `craft` indexes
/// this, so rankings stored with another list must be ranked again.
pub const CRAFTS: [Craft; 4] = [
    // Tailoring: Mooncloth from two Felcloth.
    Craft {
        makes: 14342,
        from: &[(14256, 2)],
    },
    // Alchemy: Transmute Arcanite, a Thorium Bar and an Arcane Crystal.
    Craft {
        makes: 12360,
        from: &[(12359, 1), (12363, 1)],
    },
    // Alchemy, new in Forever: Transmute Legionite, a Heavy Thorium Bar and a Fel Crystal.
    Craft {
        makes: 251_290,
        from: &[(251_291, 1), (248_819, 1)],
    },
    // Leatherworking: Refined Deeprock Salt from Deeprock Salt, with a Salt Shaker.
    Craft {
        makes: 15409,
        from: &[(8150, 1)],
    },
];

/// The auction house's cut of a sale, in percent.
pub const CUT_PERCENT: u64 = 5;

/// A cooldown craft in one house: its reagents bought and its result sold at their median.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Margin {
    /// Indexes [`CRAFTS`].
    pub craft: usize,
    pub house: usize,
    /// The reagents' cost, copper.
    pub cost: u64,
    /// What one result sells for, copper.
    pub price: u64,
}

impl Margin {
    /// What a sale brings in after the auction house's cut.
    #[must_use]
    pub fn proceeds(&self) -> u64 {
        self.price - self.price.saturating_mul(CUT_PERCENT) / 100
    }

    /// Copper made by buying the reagents, crafting and selling the result; negative is a loss.
    #[must_use]
    pub fn profit(&self) -> i64 {
        let signed = |c: u64| i64::try_from(c).unwrap_or(i64::MAX);
        signed(self.proceeds()) - signed(self.cost)
    }
}

/// Each of [`CRAFTS`] whose reagents and result are all on sale in `house`.
#[must_use]
pub fn margins(house: usize, prices: &[ItemPrices]) -> Vec<Margin> {
    let median: BTreeMap<u32, u64> = prices
        .iter()
        .filter(|p| p.median_price > 0)
        .map(|p| (p.item, p.median_price))
        .collect();
    CRAFTS
        .iter()
        .enumerate()
        .filter_map(|(craft, c)| {
            let price = *median.get(&c.makes)?;
            let cost = c.from.iter().try_fold(0u64, |sum, &(item, n)| {
                Some(sum.saturating_add(median.get(&item)?.saturating_mul(n)))
            })?;
            Some(Margin {
                craft,
                house,
                cost,
                price,
            })
        })
        .collect()
}

/// The `n` most profitable crafts from several houses, one per craft (its best house), most
/// profit first; losses too, as knowing a cooldown isn't worth it is worth knowing.
#[must_use]
pub fn top_margins(all: Vec<Margin>, n: usize) -> Vec<Margin> {
    let key = |m: &Margin| u32::try_from(m.craft).unwrap_or(u32::MAX);
    let mut top = best_per_item(all, key, Margin::profit);
    top.truncate(n);
    top
}

/// Time compared (see [`crate::sales`]) a house needs for its sales to count: a few hours of a
/// day is a guess at the day.
pub const MIN_COMPARED: i64 = 6 * 3_600;

/// One item's sales across a region's houses, per day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sold {
    pub item: u32,
    /// Units a day.
    pub units: u64,
    /// Their worth a day, copper: at the typical price now or what they asked, whichever is
    /// less (see [`most_sold`]).
    pub value: u64,
}

/// `sales` scaled to units a day by item; empty when less than [`MIN_COMPARED`] was compared,
/// as a few hours are a guess at the day.
#[must_use]
pub fn sold_a_day(sales: &Sales) -> BTreeMap<u32, u64> {
    if sales.seconds < MIN_COMPARED {
        return BTreeMap::new();
    }
    let seconds = u128::try_from(sales.seconds).unwrap_or(1).max(1);
    sales
        .items
        .iter()
        .map(|s| {
            let scaled = u128::from(s.sold) * u128::from(DAY.unsigned_abs()) / seconds;
            (s.item, u64::try_from(scaled).unwrap_or(u64::MAX))
        })
        .collect()
}

/// The `n` items whose sales a day across `houses` are worth the most, most first. Each house
/// is its sales with its prices now; its sales are scaled to a day by the time it was compared
/// (see [`sold_a_day`]), and valued at the item's median there now (or where most is on sale,
/// if it's sold out there) or at what the gone auctions asked on average, whichever is less.
/// Items on sale nowhere aren't valued, so aren't ranked.
///
/// Both prices can be one seller's whim, and both only ever upwards: a gone auction may have
/// been cancelled (gear can't be told apart, see [`crate::sales`]), and one cancelled joke
/// listing at ten million gold made an axe that sells at 400g the most sold item; a stack
/// listed far above the rest can make the median now while the cheap ones sell. The lesser of
/// the two takes a whim on one side only.
#[must_use]
pub fn most_sold(houses: &[(&Sales, &[ItemPrices])], n: usize) -> Vec<Sold> {
    // Where most of each item is on sale, for a house that sold out.
    let mut deepest: BTreeMap<u32, &ItemPrices> = BTreeMap::new();
    for p in houses.iter().flat_map(|(_, prices)| prices.iter()) {
        let best = deepest.entry(p.item).or_insert(p);
        if p.quantity > best.quantity {
            *best = p;
        }
    }
    let mut by_item: BTreeMap<u32, Sold> = BTreeMap::new();
    for (sales, prices) in houses {
        let here: BTreeMap<u32, u64> = prices.iter().map(|p| (p.item, p.median_price)).collect();
        // What each item's gone auctions asked a unit, on average; bid-only ones asked nothing.
        let asked: BTreeMap<u32, u64> = sales
            .items
            .iter()
            .filter(|s| s.sold > 0 && s.value > 0)
            .map(|s| (s.item, s.value / s.sold))
            .collect();
        for (item, units) in sold_a_day(sales) {
            let now = here
                .get(&item)
                .or_else(|| deepest.get(&item).map(|p| &p.median_price))
                .copied()
                .unwrap_or(0);
            let price = asked.get(&item).map_or(now, |&a| a.min(now));
            let sold = by_item.entry(item).or_insert(Sold {
                item,
                units: 0,
                value: 0,
            });
            sold.units = sold.units.saturating_add(units);
            sold.value = sold.value.saturating_add(units.saturating_mul(price));
        }
    }
    let mut sold: Vec<Sold> = by_item.into_values().filter(|s| s.value > 0).collect();
    sold.sort_by(|a, b| b.value.cmp(&a.value).then(a.item.cmp(&b.item)));
    sold.truncate(n);
    sold
}

/// Whether an item's market in a house is too thin for its figures to mean much: fewer than
/// [`MIN_AUCTIONS`] on sale now, or fewer than [`MIN_SOLD`] sold a day. What isn't known
/// (nothing on sale, too little compared) doesn't make it thin.
#[must_use]
#[allow(clippy::cast_precision_loss)] // a small constant
pub fn thin(auctions_now: Option<u64>, sold_a_day: Option<f64>) -> bool {
    auctions_now.is_some_and(|a| a < MIN_AUCTIONS)
        || sold_a_day.is_some_and(|s| s < MIN_SOLD as f64)
}

/// A change for people, always as a percentage (`+35%`, `−20%`, `±0%` for none to speak of)
/// until it rises ten times or more: `+14500%` reads as noise, so that's `×146`. Prices never
/// reach zero, so a fall stops at `−99%`.
#[must_use]
pub fn change(before: u64, now: u64) -> String {
    let r = ratio(now, before);
    if r >= BIG_RISE {
        return format!("×{}", times(r));
    }
    let pct = ((r - 1.0) * 100.0).round();
    // A fall under half a percent rounds to -0, which would read `+-0%`.
    if pct == 0.0 {
        "±0%".to_owned()
    } else if pct > 0.0 {
        format!("+{pct:.0}%")
    } else {
        format!("−{:.0}%", (-pct).min(99.0))
    }
}

/// How much cheaper `cheap` is than `dear`, for people, as a fall reads in [`change`]: `86%`,
/// at most `99%`, and `under 1%` for a hair.
#[must_use]
pub fn cheaper(dear: u64, cheap: u64) -> String {
    let pct = ((1.0 - ratio(cheap, dear)) * 100.0).round();
    if pct < 1.0 {
        "under 1%".to_owned()
    } else {
        format!("{:.0}%", pct.min(99.0))
    }
}

/// From this many times the price up, [`change`] says `×10` rather than `+900%`.
pub const BIG_RISE: f64 = 10.0;

/// A factor for people: one decimal under ten (`2.5`), whole from ten up (`225`).
#[must_use]
pub fn times(r: f64) -> String {
    if r < 10.0 {
        let s = format!("{r:.1}");
        s.strip_suffix(".0").map_or(s.clone(), str::to_owned)
    } else {
        format!("{r:.0}")
    }
}

/// A count kept short for a chart's axis: as [`times`] under a thousand, then `1.2k`, `294k`,
/// `1.2M`, `35M`; at most four characters before the unit.
#[must_use]
pub fn short(n: f64) -> String {
    // From where the smaller unit would round to a thousand of itself: 999.6 is `1k`.
    if n >= 999_500.0 {
        format!("{}M", times(n / 1e6))
    } else if n >= 999.5 {
        format!("{}k", times(n / 1e3))
    } else {
        times(n)
    }
}

/// `a / b` as a float, infinite for a zero `b`.
#[allow(clippy::cast_precision_loss)] // prices are far below 2^52 copper
fn ratio(a: u64, b: u64) -> f64 {
    if b == 0 {
        f64::INFINITY
    } else {
        a as f64 / b as f64
    }
}

/// One entry per item, the one with the highest `score`, highest first (ties by item).
fn best_per_item<T: Copy, S: Ord>(
    all: Vec<T>,
    item: impl Fn(&T) -> u32,
    score: impl Fn(&T) -> S,
) -> Vec<T> {
    let mut best: BTreeMap<u32, T> = BTreeMap::new();
    for t in all {
        match best.get(&item(&t)) {
            Some(b) if score(b) >= score(&t) => {}
            _ => {
                best.insert(item(&t), t);
            }
        }
    }
    let mut best: Vec<T> = best.into_values().collect();
    best.sort_by(|a, b| score(b).cmp(&score(a)).then(item(a).cmp(&item(b))));
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn day(item: u32, median: u64) -> DayPrice {
        DayPrice {
            item,
            median,
            quantity: 100,
            snapshots: 24,
            auctions: 10,
            sold: 30,
        }
    }

    /// A day of `sales`: each item and units sold.
    fn sales(items: &[(u32, u64)]) -> Sales {
        use crate::sales::ItemSales;
        Sales {
            seconds: DAY,
            items: items
                .iter()
                .map(|&(item, sold)| ItemSales {
                    item,
                    sold,
                    value: 0,
                    high: 0,
                })
                .collect(),
        }
    }

    fn quote(item: u32, median: u64, auctions: u64) -> ItemPrices {
        ItemPrices {
            item,
            min_price: median / 2,
            median_price: median,
            quantity: auctions * 10,
            auctions,
        }
    }

    #[test]
    fn most_sold_by_worth_a_day_at_the_price_now() {
        use crate::sales::{ItemSales, Sales};
        let sales = |seconds, items: &[(u32, u64, u64)]| Sales {
            seconds,
            items: items
                .iter()
                .map(|&(item, sold, value)| ItemSales {
                    item,
                    sold,
                    value,
                    high: 0,
                })
                .collect(),
        };
        // Half a day: counts double. Item 2's one gone auction asked a fortune (cancelled,
        // likely), but it's valued at its median now. Item 5 is on sale nowhere.
        let half = sales(DAY / 2, &[(1, 10, 1_000), (2, 1, 5_000_000), (5, 9, 9_000)]);
        let a = [quote(1, 100, 5), quote(2, 300, 5)];
        // Item 1 is sold out here: valued where most is on sale (house a).
        // Item 6's median now is one seller's dear stack; what sold went at 1s.
        let whole = sales(DAY, &[(1, 4, 400), (3, 100, 100), (6, 10, 1_000)]);
        let b = [quote(3, 1, 5), quote(6, 1_000_000, 5)];
        // Too little compared to count.
        let short = sales(MIN_COMPARED - 1, &[(4, 1, 1_000_000)]);
        let c = [quote(4, 1_000_000, 5)];
        let houses = [(&half, a.as_slice()), (&whole, &b), (&short, &c)];
        assert_eq!(
            most_sold(&houses, 4),
            [
                Sold {
                    item: 1,
                    units: 24,
                    value: 2_400
                },
                Sold {
                    item: 6,
                    units: 10,
                    value: 1_000
                },
                Sold {
                    item: 2,
                    units: 2,
                    value: 600
                },
                Sold {
                    item: 3,
                    units: 100,
                    value: 100
                },
            ]
        );
        assert_eq!(most_sold(&[], 5), []);
    }

    #[test]
    fn thin_markets_have_few_auctions_or_sales() {
        assert!(!thin(Some(MIN_AUCTIONS), Some(10.0)));
        assert!(thin(Some(MIN_AUCTIONS - 1), Some(100.0)));
        assert!(thin(Some(50), Some(8.5)));
        assert!(!thin(None, None), "nothing known isn't thin");
        assert!(!thin(Some(50), None));
    }

    #[test]
    fn moves_need_volume_on_both_days() {
        let before = [
            day(1, 100),
            day(2, 100),
            DayPrice {
                quantity: 5,
                ..day(3, 100)
            },
            day(4, 100),
            DayPrice {
                snapshots: 3,
                ..day(5, 100)
            },
            day(7, 100),
            day(8, 100),
        ];
        let now = [
            day(1, 300),
            day(2, 100),
            day(3, 900),
            day(4, 50),
            day(5, 900),
            day(6, 900),
            // One seller's stack: plenty of units, but in two auctions.
            DayPrice {
                auctions: 2,
                ..day(7, 90_000)
            },
            // Listed dear, but nobody bought.
            DayPrice {
                sold: MIN_SOLD - 1,
                ..day(8, 90_000)
            },
        ];
        let found: Vec<(u32, u64, u64)> = moves(0, &before, &now)
            .iter()
            .map(|m| (m.item, m.before, m.now))
            .collect();
        assert_eq!(
            found,
            [(1, 100, 300), (4, 100, 50)],
            "2 didn't move, 3 and 5 thin, 6 new, 7 one seller's, 8 unsold"
        );
    }

    #[test]
    fn moves_are_ranked_by_the_money_involved() {
        let m = |item, before, now, quantity| Move {
            item,
            house: 0,
            before,
            now,
            quantity,
        };
        // A penny item up a hundredfold on 20 units moves 19s 80c; a bar up 5% on 1,500 units
        // moves 2,250g.
        let (up, _) = rising_and_falling(vec![m(1, 1, 100, 20), m(2, 300_000, 315_000, 1_500)], 2);
        assert_eq!(up.iter().map(|m| m.item).collect::<Vec<_>>(), [2, 1]);
        assert_eq!(up[0].weight(), 22_500_000);
    }

    #[test]
    fn rises_and_falls_are_ranked_once_per_item() {
        let m = |item, house, before, now| Move {
            item,
            house,
            before,
            now,
            quantity: 100,
        };
        let all = vec![
            m(1, 0, 100, 150),
            m(1, 1, 100, 400), // item 1's biggest rise is in house 1
            m(2, 0, 100, 200),
            m(3, 0, 100, 10),
            m(3, 1, 100, 300), // item 3 rose in one house and fell in another
            m(4, 0, 100, 80),
        ];
        let (up, down) = rising_and_falling(all, 2);
        assert_eq!(
            up.iter().map(|m| (m.item, m.house)).collect::<Vec<_>>(),
            [(1, 1), (3, 1)]
        );
        assert_eq!(
            down.iter().map(|m| (m.item, m.house)).collect::<Vec<_>>(),
            [(3, 0), (4, 0)]
        );
    }

    #[test]
    fn gaps_need_auctions_on_both_sides() {
        let alliance = [
            quote(1, 100, 10),
            quote(2, 100, 10),
            quote(3, 100, 2),
            quote(4, 500, 10),
        ];
        let horde = [
            quote(1, 300, 10),
            quote(2, 110, 10),
            quote(3, 900, 10),
            quote(4, 100, 9),
            quote(5, 90_000, 10),
        ];
        let alliance = [alliance.as_slice(), &[quote(5, 10, 10)]].concat();
        // Item 5 doesn't sell on the Horde side at that price.
        let sold = sales(&[(1, 20), (2, 20), (3, 20), (4, 20), (5, 20)]);
        let horde_sold = sales(&[(1, 20), (2, 20), (3, 20), (4, 20), (5, MIN_SOLD - 1)]);
        let all = || gaps(1, (&alliance, &sold), (&horde, &horde_sold));
        let found: Vec<(u32, u64, u64)> = top_gaps(all(), 5)
            .iter()
            .map(|g| (g.item, g.alliance, g.horde))
            .collect();
        assert_eq!(found, [(4, 500, 100), (1, 100, 300), (2, 100, 110)]);
        assert!((top_gaps(all(), 1)[0].ratio() - 5.0).abs() < 1e-9);
        // Too little compared to know what sells: no gaps.
        let short = Sales {
            seconds: MIN_COMPARED - 1,
            ..sold.clone()
        };
        assert_eq!(gaps(1, (&alliance, &short), (&horde, &horde_sold)), []);
    }

    #[test]
    fn bargains_are_below_the_vendor_price() {
        let prices = [
            quote(1, 200, 5),
            quote(2, 2_000, 5),
            quote(3, 100, 5),
            quote(4, 50, 5),
        ];
        let vendor = |item| match item {
            1 => Some(150),   // cheapest listing 100: 50 profit
            2 => Some(1_500), // cheapest 1,000: 500 profit
            3 => Some(50),    // cheapest 50: no profit
            _ => None,
        };
        let found: Vec<(u32, u64)> = top_bargains(under_vendor(2, &prices, vendor), 5)
            .iter()
            .map(|b| (b.item, b.profit()))
            .collect();
        assert_eq!(found, [(2, 500), (1, 50)]);
    }

    #[test]
    fn tops_keep_each_items_best() {
        let g = |item, pool, alliance, horde| Gap {
            item,
            pool,
            alliance,
            horde,
            quantity: 10,
        };
        let top = top_gaps(
            vec![g(1, 0, 100, 200), g(1, 1, 100, 900), g(2, 0, 500, 100)],
            5,
        );
        assert_eq!(top, [g(1, 1, 100, 900), g(2, 0, 500, 100)]);
        let b = |item, house, price, vendor| Bargain {
            item,
            house,
            price,
            vendor,
        };
        let top = top_bargains(
            vec![
                b(1, 0, 10, 50),
                b(1, 2, 5, 50),
                b(2, 1, 10, 30),
                b(3, 1, 1, 2),
            ],
            2,
        );
        assert_eq!(top, [b(1, 2, 5, 50), b(2, 1, 10, 30)]);
    }

    #[test]
    fn crafts_cost_their_reagents_and_sell_after_the_cut() {
        let mooncloth = CRAFTS.iter().position(|c| c.makes == 14342).unwrap();
        let arcanite = CRAFTS.iter().position(|c| c.makes == 12360).unwrap();
        // Two Felcloth at 1g against a Mooncloth at 3g: 2g 85s after the cut, 85s profit.
        // Arcanite has no Arcane Crystal on sale, so it isn't priced.
        let prices = [
            quote(14256, 10_000, 5),
            quote(14342, 30_000, 5),
            quote(12359, 5_000, 5),
            quote(12360, 400_000, 5),
        ];
        let found = margins(3, &prices);
        assert_eq!(
            found,
            [Margin {
                craft: mooncloth,
                house: 3,
                cost: 20_000,
                price: 30_000
            }]
        );
        assert_eq!(found[0].profit(), 8_500);
        let with_crystal = [prices.as_slice(), &[quote(12363, 600_000, 5)]].concat();
        let arcanite_margin = margins(1, &with_crystal)
            .into_iter()
            .find(|m| m.craft == arcanite)
            .unwrap();
        assert_eq!(arcanite_margin.cost, 605_000);
        assert_eq!(arcanite_margin.profit(), 380_000 - 605_000, "a loss");
    }

    #[test]
    fn crafts_are_ranked_once_by_their_best_house() {
        let m = |craft, house, cost, price| Margin {
            craft,
            house,
            cost,
            price,
        };
        let top = top_margins(
            vec![
                m(0, 0, 100, 200),
                m(0, 1, 100, 1_000),
                m(1, 0, 500, 100),
                m(2, 1, 100, 300),
            ],
            5,
        );
        assert_eq!(
            top,
            [m(0, 1, 100, 1_000), m(2, 1, 100, 300), m(1, 0, 500, 100)]
        );
    }

    #[test]
    fn every_craft_has_reagents_unlike_its_result() {
        for c in CRAFTS {
            assert_ne!(c.from.len(), 0);
            assert!(c.from.iter().all(|&(item, n)| item != c.makes && n > 0));
        }
    }

    #[test]
    fn biggest_markets_add_up_across_houses() {
        // Item 4 is one dear listing, not a market; 2's auctions add up to enough.
        let a = [
            quote(1, 100, 10),
            quote(2, 1_000, 3),
            quote(4, 9_000_000, 1),
        ];
        let b = [quote(1, 100, 10), quote(3, 5, 10), quote(2, 1_000, 2)];
        let found = biggest(&[&a, &b], 2);
        assert_eq!(
            found,
            [
                Market {
                    item: 2,
                    value: 50_000,
                    quantity: 50
                },
                Market {
                    item: 1,
                    value: 20_000,
                    quantity: 200
                },
            ]
        );
    }

    #[test]
    fn changes_read_well() {
        assert_eq!(change(100, 135), "+35%");
        assert_eq!(change(100, 80), "−20%");
        assert_eq!(change(100, 250), "+150%");
        assert_eq!(change(100, 200), "+100%");
        assert_eq!(change(100, 999), "+899%");
        assert_eq!(change(100, 1000), "×10");
        assert_eq!(change(2, 450), "×225");
        assert_eq!(change(100, 40), "−60%");
        assert_eq!(change(100, 2), "−98%");
        // Never all of it: the price is still there.
        assert_eq!(change(450, 2), "−99%");
        assert_eq!(change(100, 100), "±0%");
        assert_eq!(change(1000, 999), "±0%");
        assert_eq!(change(1000, 1001), "±0%");
    }

    #[test]
    fn the_cheaper_side_reads_as_a_fall() {
        assert_eq!(cheaper(720, 100), "86%");
        assert_eq!(cheaper(200, 100), "50%");
        assert_eq!(cheaper(3_446, 3_359), "3%");
        assert_eq!(cheaper(1_000, 999), "under 1%");
        assert_eq!(cheaper(100_000, 2), "99%");
    }

    #[test]
    fn short_keeps_an_axis_count_to_four_characters() {
        assert_eq!(short(0.0), "0");
        assert_eq!(short(4.3), "4.3");
        assert_eq!(short(12.0), "12");
        assert_eq!(short(999.4), "999");
        assert_eq!(short(999.6), "1k");
        assert_eq!(short(1_234.0), "1.2k");
        assert_eq!(short(9_960.0), "10k");
        assert_eq!(short(293_806.0), "294k");
        assert_eq!(short(999_600.0), "1M");
        assert_eq!(short(35_200_000.0), "35M");
    }

    proptest! {
        #[test]
        fn short_counts_stay_short(n in 0.0f64..1e9) {
            let s = short(n);
            let digits = s.trim_end_matches(['k', 'M']);
            prop_assert!(digits.len() <= 4, "{} -> {}", n, s);
            prop_assert!(digits.parse::<f64>().is_ok(), "{} -> {}", n, s);
        }

        #[test]
        fn rankings_are_sorted_and_unique(
            raw in prop::collection::vec(
                (1u32..20, 0usize..4, 1u64..10_000, 1u64..10_000, 1u64..1_000),
                0..80,
            ),
            n in 0usize..10,
        ) {
            let all: Vec<Move> = raw
                .into_iter()
                .filter(|&(_, _, b, a, _)| a != b)
                .map(|(item, house, before, now, quantity)| Move { item, house, before, now, quantity })
                .collect();
            let (up, down) = rising_and_falling(all, n);
            prop_assert!(up.len() <= n && down.len() <= n);
            prop_assert!(up.iter().all(|m| m.now > m.before));
            prop_assert!(down.iter().all(|m| m.now < m.before));
            prop_assert!(up.windows(2).all(|w| w[0].weight() >= w[1].weight()));
            prop_assert!(down.windows(2).all(|w| w[0].weight() >= w[1].weight()));
            let mut items: Vec<u32> = up.iter().map(|m| m.item).collect();
            items.sort_unstable();
            items.dedup();
            prop_assert_eq!(items.len(), up.len());
        }

        #[test]
        fn what_sold_is_never_worth_more_than_its_dearest_price_now(
            raw in prop::collection::vec(
                (
                    prop::collection::vec((1u32..6, 1u64..100, 0u64..u64::MAX / 4), 0..8),
                    prop::collection::vec((1u32..6, 1u64..1_000_000), 0..6),
                ),
                0..4,
            ),
        ) {
            use crate::sales::ItemSales;
            let houses: Vec<(Sales, Vec<ItemPrices>)> = raw
                .into_iter()
                .map(|(sold, prices)| {
                    let items = sold
                        .into_iter()
                        .map(|(item, sold, value)| ItemSales { item, sold, value, high: 0 })
                        .collect();
                    let prices = prices.into_iter().map(|(item, m)| quote(item, m, 5)).collect();
                    (Sales { seconds: DAY, items }, prices)
                })
                .collect();
            let refs: Vec<(&Sales, &[ItemPrices])> =
                houses.iter().map(|(s, p)| (s, p.as_slice())).collect();
            for s in most_sold(&refs, 10) {
                let dearest = houses
                    .iter()
                    .flat_map(|(_, p)| p)
                    .filter(|p| p.item == s.item)
                    .map(|p| p.median_price)
                    .max()
                    .unwrap_or(0);
                prop_assert!(s.value > 0);
                prop_assert!(s.value <= s.units.saturating_mul(dearest), "{:?}", s);
            }
        }

        #[test]
        fn changes_never_panic_and_say_which_way(before in 1u64..u64::MAX / 20, now in 1u64..u64::MAX / 20) {
            let c = change(before, now);
            prop_assert!(!c.contains('÷') && c != "−100%", "{}", c);
            if now >= before * 10 {
                prop_assert!(c.starts_with('×'), "{}", c);
            } else if now > before + before / 100 {
                prop_assert!(c.starts_with('+') && c.ends_with('%'), "{}", c);
            } else if now + now / 100 < before {
                prop_assert!(c.starts_with('−') && c.ends_with('%'), "{}", c);
            }
        }
    }
}
