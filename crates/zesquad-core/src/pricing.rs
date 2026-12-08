//! What to list an item at: three prices, fast, typical and patient, each with how long it
//! would take buyers to reach it. Built from what's on sale now (the latest dump's auctions,
//! as a ladder of prices) and how fast the item sells (the estimated sales of the last two
//! weeks, see [`crate::sales`]).
//!
//! Buyers take the cheapest first and, at one price, the newest first. So a listing at a price
//! that's on sale goes to the front of it, and sells once the units under it are bought. With
//! `n` units cheaper and buyers taking `r` an hour, that's about `n / r` hours, if nobody lists
//! under it or at its price meanwhile; people do, so these are the best case. See
//! `docs/selling.md` for the reasoning.

use crate::auctions::money;

/// The units on sale at one price, and how many are cheaper.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    pub price: u64,
    pub units: u64,
    /// Units listed under this price.
    pub below: u64,
}

/// The item's auctions now, `(copper per unit, units)`, as steps from the cheapest up.
#[must_use]
pub fn ladder(offers: impl IntoIterator<Item = (u64, u64)>) -> Vec<Step> {
    let mut offers: Vec<(u64, u64)> = offers.into_iter().filter(|o| o.1 > 0).collect();
    offers.sort_unstable();
    let mut steps: Vec<Step> = Vec::new();
    let mut below = 0;
    for (price, units) in offers {
        match steps.last_mut() {
            Some(last) if last.price == price => last.units += units,
            _ => steps.push(Step {
                price,
                units,
                below,
            }),
        }
        below += units;
    }
    steps
}

/// What buying `units` costs from the cheapest of `steps` up, as buyers take them; `None` when
/// fewer are on sale. One cheap listing covers only its own units, so a joke price under the
/// market doesn't make a whole batch look cheap.
#[must_use]
pub fn buy(steps: &[Step], units: u64) -> Option<u64> {
    let mut left = units;
    let mut cost: u64 = 0;
    for step in steps {
        if left == 0 {
            break;
        }
        let take = left.min(step.units);
        cost = cost.saturating_add(step.price.saturating_mul(take));
        left -= take;
    }
    (left == 0).then_some(cost)
}

/// What's on sale of some items in a house, each as a [`ladder`]: what crafts are priced from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OnSale(std::collections::HashMap<u32, Vec<Step>>);

impl OnSale {
    /// From a house's listings (see [`crate::sales`]), for `items` only; bid-only auctions
    /// have no price and are left out.
    #[must_use]
    pub fn of(listings: &[crate::sales::Listing], items: &[u32]) -> Self {
        let mut offers: std::collections::HashMap<u32, Vec<(u64, u64)>> =
            std::collections::HashMap::new();
        for l in listings.iter().filter(|l| items.contains(&l.item)) {
            if let Some(price) = l.unit_price {
                offers.entry(l.item).or_default().push((price, l.quantity));
            }
        }
        Self(
            offers
                .into_iter()
                .map(|(item, offers)| (item, ladder(offers)))
                .collect(),
        )
    }

    /// What buying `units` of `item` costs from the cheapest up (see [`buy`]).
    #[must_use]
    pub fn buy(&self, item: u32, units: u64) -> Option<u64> {
        buy(self.0.get(&item)?, units)
    }

    /// `item`'s cheapest listing.
    #[must_use]
    pub fn lowest(&self, item: u32) -> Option<u64> {
        Some(self.0.get(&item)?.first()?.price)
    }

    /// Whether any of `item` is on sale.
    #[must_use]
    pub fn has(&self, item: u32) -> bool {
        self.0.contains_key(&item)
    }
}

/// How soon a listing should sell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Pace {
    Fast,
    Typical,
    Patient,
}

impl Pace {
    pub const ALL: [Self; 3] = [Self::Fast, Self::Typical, Self::Patient];

    /// The hours of buying a listing at this pace may wait behind.
    #[must_use]
    pub fn hours(self) -> f64 {
        match self {
            Self::Fast => 1.0,
            Self::Typical => 8.0,
            Self::Patient => 24.0,
        }
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Fast => "Fast",
            Self::Typical => "Typical",
            Self::Patient => "Patient",
        }
    }
}

/// What's known about the item besides what's on sale now.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Market {
    /// Units bought an hour over the last two weeks; `None` when too little was compared.
    pub per_hour: Option<f64>,
    /// The dearest anyone paid in most hours with sales: higher listings are left out as
    /// outliers. `None` when nothing sold.
    pub reach: Option<u64>,
    /// What a vendor pays.
    pub vendor: Option<u64>,
}

/// A price to list at.
#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    pub pace: Pace,
    pub price: u64,
    /// Units on sale cheaper than it.
    pub ahead: u64,
    /// About how long until buyers reach it; `None` when the item's sales aren't known.
    pub hours: Option<f64>,
    /// Why, in words.
    pub why: String,
    /// A vendor pays as much or more than a sale leaves after the house's cut: sell it there.
    pub vendor_better: bool,
}

/// The three prices, cheapest first; fewer when two would be the same. Each matches a
/// listing's price, which puts it at the front of that price: the dearest that buyers would
/// reach within [`Pace::hours`] of buying, never above [`Market::reach`]. Without sales known,
/// only the fast one: matching the cheapest. None with nothing on sale, or with everything on
/// sale dearer than the reach: no listing there is a price buyers pay.
#[must_use]
pub fn suggest(steps: &[Step], market: Market) -> Vec<Suggestion> {
    // Listings dearer than buyers ever reach are someone's wishful thinking: not a target.
    let reachable: Vec<&Step> = steps
        .iter()
        .take_while(|s| market.reach.is_none_or(|r| s.price <= r))
        .collect();
    let Some(&first) = reachable.first() else {
        return Vec::new();
    };
    let rate = market.per_hour.filter(|r| *r > 0.0);
    let mut out: Vec<Suggestion> = Vec::new();
    for pace in Pace::ALL {
        let Some(rate) = rate else {
            if pace == Pace::Fast {
                out.push(suggestion(pace, first, None, market.vendor));
            }
            continue;
        };
        #[allow(clippy::cast_precision_loss)] // units, far below 2^52
        let target = reachable
            .iter()
            .rev()
            .find(|s| s.below as f64 <= rate * pace.hours())
            .copied()
            .unwrap_or(first);
        if out.last().is_some_and(|s| s.price == target.price) {
            continue;
        }
        out.push(suggestion(pace, target, Some(rate), market.vendor));
    }
    out
}

/// Why [`suggest`] gave fewer than three prices, in a sentence; `None` with all three or
/// none. A pace left out landed on the same step as the one before it.
#[must_use]
pub fn fewer(steps: &[Step], market: Market, picks: &[Suggestion]) -> Option<String> {
    let last = picks.last()?;
    let missing: Vec<Pace> = Pace::ALL
        .into_iter()
        .filter(|p| picks.iter().all(|s| s.pace != *p))
        .collect();
    let slowest = *missing.last()?;
    let names = missing
        .iter()
        .map(|p| p.label().to_lowercase())
        .collect::<Vec<_>>()
        .join(" or ");
    if market.per_hour.is_none_or(|r| r <= 0.0) {
        let why = if market.per_hour.is_some() {
            "nothing sold here over the last two weeks, so there's no telling how long a dearer \
             listing would wait"
        } else {
            "too few hourly dumps compared yet to tell how fast it sells"
        };
        return Some(format!("No {names} price: {why}."));
    }
    // The pick a missing pace would have repeated: the one before it.
    let same = picks
        .iter()
        .rev()
        .find(|s| s.pace < missing[0])
        .unwrap_or(last);
    let why = match steps.iter().find(|s| s.price > same.price) {
        None => "nothing dearer is on sale".to_owned(),
        Some(next) if market.reach.is_some_and(|r| next.price > r) => format!(
            "the next listing up, at {}, is dearer than buyers have paid in most hours",
            money(next.price)
        ),
        Some(next) => format!(
            "{} of buying doesn't get through the {} under the next listing up, at {}",
            match slowest {
                Pace::Fast => "an hour",
                Pace::Typical => "eight hours",
                Pace::Patient => "a day",
            },
            units(next.below),
            money(next.price)
        ),
    };
    Some(format!(
        "No {names} price: it would be the same as the {} one, as {why}.",
        same.pace.label().to_lowercase()
    ))
}

/// Joining `step` at its price, at the front.
#[allow(clippy::cast_precision_loss)] // units, far below 2^52
fn suggestion(pace: Pace, step: &Step, rate: Option<f64>, vendor: Option<u64>) -> Suggestion {
    let hours = rate.map(|r| step.below as f64 / r);
    let why = match (step.below, hours) {
        (0, _) => format!(
            "Matches the cheapest listing, {}: first in line.",
            money(step.price)
        ),
        (n, Some(h)) => format!(
            "Goes ahead of the {} at {}. {n} cheaper on sale, {}.",
            units(step.units),
            money(step.price),
            wait(h),
        ),
        (n, None) => format!(
            "Goes ahead of the {} at {}, with {n} cheaper on sale.",
            units(step.units),
            money(step.price)
        ),
    };
    Suggestion {
        pace,
        price: step.price,
        ahead: step.below,
        hours,
        why,
        vendor_better: vendor.is_some_and(|v| v >= crate::crafting::after_cut(step.price)),
    }
}

fn units(n: u64) -> String {
    if n == 1 {
        "1 unit".to_owned()
    } else {
        format!("{n} units")
    }
}

/// How long buyers take to get through what's ahead, for people.
#[must_use]
pub fn wait(hours: f64) -> String {
    if hours < 0.25 {
        "bought within minutes at the usual pace".to_owned()
    } else if hours < 1.5 {
        "about an hour of buying".to_owned()
    } else if hours < 36.0 {
        format!("about {hours:.0} hours of buying")
    } else {
        format!("about {:.0} days of buying", hours / 24.0)
    }
}

/// `values`' `q` quantile, the nearest value at or below it; `None` when empty. Sorts them.
#[must_use]
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)] // an index from a fraction of a length far below 2^52
pub fn quantile(values: &mut [u64], q: f64) -> Option<u64> {
    values.sort_unstable();
    let last = values.len().checked_sub(1)?;
    values.get((q * last as f64).floor() as usize).copied()
}

/// A row of the ladder as shown: a step, or a run of steps left out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shown {
    /// The step at this index.
    Step(usize),
    /// The steps `from..to`, left out.
    Gap { from: usize, to: usize },
}

/// Which of `len` steps to show: the first `head`, then only the `picked` ones (by index),
/// with a gap for each run left out between them. A run of one is shown rather than a gap
/// for it. The steps after the last one shown aren't included.
#[must_use]
pub fn shown(len: usize, head: usize, picked: &[usize]) -> Vec<Shown> {
    let mut keep = vec![false; len];
    for i in (0..head.min(len)).chain(picked.iter().copied().filter(|&i| i < len)) {
        keep[i] = true;
    }
    // A gap of one, at the start too, is shown instead.
    for i in 0..len.saturating_sub(1) {
        if (i == 0 || keep[i - 1]) && !keep[i] && keep[i + 1] {
            keep[i] = true;
        }
    }
    let mut out = Vec::new();
    let mut gap_from = None;
    for (i, &k) in keep.iter().enumerate() {
        match (k, gap_from) {
            (true, Some(from)) => {
                out.push(Shown::Gap { from, to: i });
                gap_from = None;
                out.push(Shown::Step(i));
            }
            (true, None) => out.push(Shown::Step(i)),
            (false, None) => gap_from = Some(i),
            (false, Some(_)) => {}
        }
    }
    out
}

/// The lowest, average (rounded, halves up) and highest of some prices, and how many there
/// were.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Range {
    pub min: u64,
    pub avg: u64,
    pub max: u64,
    pub count: u64,
}

/// The [`Range`] of `prices`; `None` when there are none.
#[must_use]
pub fn range(prices: impl IntoIterator<Item = u64>) -> Option<Range> {
    let (mut min, mut max, mut sum, mut count) = (u64::MAX, 0, 0u128, 0u64);
    for p in prices {
        min = min.min(p);
        max = max.max(p);
        sum += u128::from(p);
        count += 1;
    }
    let n = u128::from(count);
    // At most `max`, so it fits.
    let avg = u64::try_from(sum.checked_add(n / 2)?.checked_div(n)?).ok()?;
    Some(Range {
        min,
        avg,
        max,
        count,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn buying_takes_the_cheapest_first() {
        let steps = ladder([(15_00, 2), (25_00, 10), (14_98, 1)]);
        assert_eq!(buy(&steps, 0), Some(0));
        assert_eq!(buy(&steps, 1), Some(14_98));
        assert_eq!(buy(&steps, 4), Some(14_98 + 2 * 15_00 + 25_00));
        assert_eq!(buy(&steps, 14), None, "only 13 on sale");
        assert_eq!(buy(&[], 1), None);
    }

    proptest! {
        #[test]
        fn buying_more_never_costs_less(
            offers in proptest::collection::vec((1u64..1_000_000, 1u64..50), 1..20),
            n in 1u64..100,
        ) {
            let steps = ladder(offers);
            if let (Some(a), Some(b)) = (buy(&steps, n), buy(&steps, n + 1)) {
                prop_assert!(b >= a);
                prop_assert!(b - a >= steps[0].price);
            }
        }
    }

    fn steps() -> Vec<Step> {
        // 10 at 1s, 30 at 1s 10c, 100 at 1s 20c, 5 at 9g (wishful).
        ladder([
            (100, 6),
            (110, 30),
            (100, 4),
            (120, 100),
            (90_000, 5),
            (130, 0),
        ])
    }

    #[test]
    fn the_ladder_counts_whats_cheaper() {
        assert_eq!(
            steps(),
            [
                Step {
                    price: 100,
                    units: 10,
                    below: 0
                },
                Step {
                    price: 110,
                    units: 30,
                    below: 10
                },
                Step {
                    price: 120,
                    units: 100,
                    below: 40
                },
                Step {
                    price: 90_000,
                    units: 5,
                    below: 140
                },
            ]
        );
    }

    #[test]
    fn each_pace_joins_what_buyers_reach_in_its_time() {
        // 12 an hour: an hour reaches the 1s 10c step (10 ahead), 8 hours the 1s 20c one (40
        // ahead); a day would reach 9g, but nobody pays that.
        let market = Market {
            per_hour: Some(12.0),
            reach: Some(125),
            vendor: Some(20),
        };
        let s = suggest(&steps(), market);
        let prices: Vec<(Pace, u64, u64)> = s.iter().map(|s| (s.pace, s.price, s.ahead)).collect();
        assert_eq!(
            prices,
            [(Pace::Fast, 110, 10), (Pace::Typical, 120, 40)],
            "patient would be the same as typical"
        );
        assert_eq!(
            s[0].why,
            "Goes ahead of the 30 units at 1s 10c. 10 cheaper on sale, about an hour of buying."
        );
        assert!(!s[0].vendor_better);
        // Without a reach, the wishful listing is a target for the patient.
        let s = suggest(
            &steps(),
            Market {
                reach: None,
                ..market
            },
        );
        assert_eq!(s.last().unwrap().price, 90_000);
    }

    #[test]
    fn a_pace_left_out_says_why() {
        let market = Market {
            per_hour: Some(12.0),
            reach: Some(125),
            vendor: None,
        };
        let fewer_of = |market| fewer(&steps(), market, &suggest(&steps(), market));
        assert_eq!(
            fewer_of(market).as_deref(),
            Some(
                "No patient price: it would be the same as the typical one, as the next \
                 listing up, at 9g, is dearer than buyers have paid in most hours."
            )
        );
        let slow = Market {
            per_hour: Some(0.1),
            ..market
        };
        assert_eq!(
            fewer_of(slow).as_deref(),
            Some(
                "No typical or patient price: it would be the same as the fast one, as a day \
                 of buying doesn't get through the 10 units under the next listing up, at 1s \
                 10c."
            )
        );
        let unknown = Market {
            per_hour: None,
            ..market
        };
        assert_eq!(
            fewer_of(unknown).as_deref(),
            Some(
                "No typical or patient price: too few hourly dumps compared yet to tell how \
                 fast it sells."
            )
        );
        assert!(
            fewer_of(Market {
                per_hour: Some(0.0),
                ..market
            })
            .unwrap()
            .contains("nothing sold here")
        );
        // All three, or none at all: nothing to explain.
        let all = Market {
            per_hour: Some(12.0),
            reach: None,
            vendor: None,
        };
        assert_eq!(suggest(&steps(), all).len(), 3);
        assert_eq!(fewer_of(all), None);
        assert_eq!(fewer(&[], market, &[]), None);
    }

    #[test]
    fn slow_sellers_match_the_cheapest_and_unknown_ones_only_that() {
        let slow = Market {
            per_hour: Some(0.1),
            reach: Some(200),
            vendor: Some(150),
        };
        let s = suggest(&steps(), slow);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].price, 100);
        assert_eq!(s[0].why, "Matches the cheapest listing, 1s: first in line.");
        // A vendor pays 1s 50c: more than the auction house.
        assert!(s[0].vendor_better);
        let s = suggest(&steps(), Market::default());
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].hours, None);
        assert_eq!(suggest(&[], slow), []);
    }

    #[test]
    fn nothing_is_suggested_when_every_listing_is_dearer_than_buyers_pay() {
        // The cheapest is 1s; buyers went no dearer than 99c, with or without a rate known.
        for per_hour in [Some(12.0), None] {
            let market = Market {
                per_hour,
                reach: Some(99),
                vendor: None,
            };
            assert_eq!(suggest(&steps(), market), []);
        }
    }

    #[test]
    fn the_vendor_is_compared_with_what_a_sale_leaves_after_the_cut() {
        // Listed at 1s, a sale leaves 95c: a vendor's 97c is better, its 94c isn't.
        let market = |vendor| Market {
            per_hour: Some(0.1),
            reach: Some(200),
            vendor: Some(vendor),
        };
        assert!(suggest(&steps(), market(97))[0].vendor_better);
        assert!(suggest(&steps(), market(95))[0].vendor_better);
        assert!(!suggest(&steps(), market(94))[0].vendor_better);
    }

    #[test]
    fn waits_read_like_people_say_them() {
        assert_eq!(wait(0.1), "bought within minutes at the usual pace");
        assert_eq!(wait(1.2), "about an hour of buying");
        assert_eq!(wait(7.6), "about 8 hours of buying");
        assert_eq!(wait(50.0), "about 2 days of buying");
    }

    #[test]
    fn quantiles_take_the_value_at_or_below() {
        assert_eq!(quantile(&mut [5, 1, 3, 2, 4], 0.9), Some(4));
        assert_eq!(quantile(&mut [5, 1, 3, 2, 4], 0.5), Some(3));
        assert_eq!(quantile(&mut [], 0.5), None);
    }

    #[test]
    fn ranges_round_the_average() {
        assert_eq!(
            range([10, 30, 23]),
            Some(Range {
                min: 10,
                avg: 21,
                max: 30,
                count: 3
            })
        );
        assert_eq!(range([1, 2]).map(|r| r.avg), Some(2), "halves round up");
        assert_eq!(range([u64::MAX, u64::MAX]).map(|r| r.avg), Some(u64::MAX));
        assert_eq!(range([]), None);
    }

    proptest! {
        #[test]
        fn the_average_lies_between_the_ends(prices in prop::collection::vec(any::<u64>(), 1..50)) {
            let r = range(prices.iter().copied()).unwrap();
            prop_assert!(r.min <= r.avg && r.avg <= r.max);
            prop_assert_eq!(r.count, prices.len() as u64);
            prop_assert_eq!(Some(r.min), prices.iter().min().copied());
            prop_assert_eq!(Some(r.max), prices.iter().max().copied());
        }
    }

    #[test]
    fn the_ladder_shows_its_head_then_the_picks_across_gaps() {
        use Shown::{Gap, Step};
        // Picks within the head: just the head.
        assert_eq!(shown(20, 3, &[1]), [Step(0), Step(1), Step(2)]);
        // Fewer steps than the head.
        assert_eq!(shown(2, 3, &[]), [Step(0), Step(1)]);
        // Picks past it, across gaps; nothing after the last pick.
        assert_eq!(
            shown(20, 3, &[0, 6, 12]),
            [
                Step(0),
                Step(1),
                Step(2),
                Gap { from: 3, to: 6 },
                Step(6),
                Gap { from: 7, to: 12 },
                Step(12),
            ]
        );
        // A gap of one is shown instead.
        assert_eq!(
            shown(20, 3, &[4]),
            [Step(0), Step(1), Step(2), Step(3), Step(4)]
        );
        // Right after the head, or picked twice: no gap.
        assert_eq!(shown(20, 3, &[3, 3]), [Step(0), Step(1), Step(2), Step(3)]);
        assert_eq!(shown(0, 3, &[0]), []);
        // Without a head, a gap of one before the first pick is shown too.
        assert_eq!(shown(5, 0, &[1]), [Step(0), Step(1)]);
        assert_eq!(shown(5, 0, &[2]), [Gap { from: 0, to: 2 }, Step(2)]);
    }

    proptest! {
        #[test]
        fn every_step_up_to_the_last_shown_is_shown_or_in_a_gap(
            len in 0usize..40,
            head in 0usize..12,
            picked in prop::collection::vec(0usize..45, 0..4),
        ) {
            let rows = shown(len, head, &picked);
            let mut next = 0;
            for (n, row) in rows.iter().enumerate() {
                match *row {
                    Shown::Step(i) => { prop_assert_eq!(i, next); next += 1; }
                    Shown::Gap { from, to } => {
                        prop_assert_eq!(from, next);
                        prop_assert!(to - from >= 2, "gaps of one are shown");
                        prop_assert!(matches!(rows.get(n + 1), Some(Shown::Step(_))));
                        next = to;
                    }
                }
            }
            let last = picked.iter().copied().filter(|&i| i < len).max();
            prop_assert_eq!(next, head.min(len).max(last.map_or(0, |i| i + 1)));
        }
    }
}
