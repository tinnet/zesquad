//! What to list an item at.

use serde::Serialize;
use zesquad_core::{market, pricing, sales, time_of_day};

use super::Coins;
use crate::http::presenters::ago;

/// The listing panel, for what's on sale now.
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Listed {
    Priced(Selling),
    /// Not on sale in the house, or its dump can't be read: nothing to price against.
    NotOnSale,
    /// Gear, from the items dump: buyers pick those one by one, not cheapest first as the
    /// pricing reasons, so there's no price to suggest; only what's on sale and gone.
    Gear(Gear),
}

/// What the listing panel shows of gear: the cheapest on sale, and what auctions that went
/// asked.
#[derive(Serialize)]
pub struct Gear {
    /// The cheapest few buyouts on sale now, cheapest first.
    cheapest: Vec<Coins>,
    /// Auctions on sale besides those, bid-only ones included.
    more: usize,
    /// How old the listings are: `25 minutes ago`.
    taken: String,
    /// The middle half of what most hours' gone auctions asked (bought or cancelled), over
    /// the two weeks kept; `None` with too few.
    gone: Option<(Coins, Coins)>,
}

/// Gear's cheapest buyouts shown.
const GEAR_CHEAPEST: usize = 5;

/// Hours with an auction gone that gear's range needs: fewer is one seller's whim.
const GEAR_GONE_MIN: usize = 4;

/// What to list an item at ([`zesquad_core::pricing`]): the three prices, and the cheapest of
/// what's on sale now as a ladder.
#[derive(Serialize)]
pub struct Selling {
    picks: Vec<Pick>,
    rows: Vec<LadderLine>,
    /// Units on sale dearer than the rows shown.
    more: u64,
    /// Units bought a day, as estimated; `None` when too little was compared.
    per_day: Option<String>,
    /// How old the listings are: `25 minutes ago`.
    taken: String,
    /// Why fewer than three prices are picked, when they are.
    fewer: Option<String>,
}

#[derive(Serialize)]
struct Pick {
    label: &'static str,
    money: Coins,
    why: String,
    vendor_better: bool,
}

#[derive(Serialize)]
struct LadderRow {
    money: Coins,
    units: u64,
    below: u64,
    /// How long buyers take to get through the units under it; empty when unknown.
    wait: String,
    /// The picks that join this step, at its front.
    picks: String,
}

/// A line of the ladder: a step, or the steps left out between two shown.
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum LadderLine {
    Step(LadderRow),
    Gap {
        /// Units on sale in the steps left out.
        units: u64,
        from: Coins,
        to: Coins,
    },
}

/// Rows of the ladder always shown; past them, only the picks' steps, with gaps between.
const LADDER_HEAD: usize = 10;

/// The selling panel for an item: its auctions in the house's latest dump (`listed`, with when
/// that was taken), how many it sold over the `compared` snapshots, how far buying reached
/// (`reach`, per comparison) and what a vendor pays. Priced only for commodities.
pub fn selling(
    listed: Option<(i64, Vec<sales::Listing>)>,
    compared: &[time_of_day::Compared],
    mut reach: Vec<u64>,
    vendor: Option<u64>,
    now: i64,
) -> Listed {
    let Some((taken, mine)) = listed else {
        return Listed::NotOnSale;
    };
    if mine.iter().any(|l| !l.commodity) {
        let mut buyouts: Vec<u64> = mine.iter().filter_map(|l| l.unit_price).collect();
        buyouts.sort_unstable();
        let shown = buyouts.len().min(GEAR_CHEAPEST);
        let gone = (reach.len() >= GEAR_GONE_MIN)
            .then(|| {
                let low = pricing::quantile(&mut reach, 0.25)?;
                let high = pricing::quantile(&mut reach, 0.75)?;
                // Brief: a rough guide's copper is noise.
                Some((Coins::brief(low), Coins::brief(high)))
            })
            .flatten();
        return Listed::Gear(Gear {
            cheapest: buyouts[..shown].iter().map(|&p| Coins::brief(p)).collect(),
            more: mine.len() - shown,
            taken: ago(now - taken),
            gone,
        });
    }
    let steps = pricing::ladder(
        mine.iter()
            .filter_map(|l| Some((l.unit_price?, l.quantity))),
    );
    if steps.is_empty() {
        return Listed::NotOnSale;
    }
    let seconds: i64 = compared.iter().map(|c| c.seconds).sum();
    let sold: u64 = compared.iter().map(|c| c.sold).sum();
    #[allow(clippy::cast_precision_loss)] // units and seconds, far below 2^52
    let per_hour =
        (seconds >= market::MIN_COMPARED).then(|| sold as f64 * 3_600.0 / seconds as f64);
    let market = pricing::Market {
        per_hour,
        // Most hours' dearest sale: one buyer's odd purchase doesn't make a price.
        reach: pricing::quantile(&mut reach, 0.9),
        vendor,
    };
    let picks = pricing::suggest(&steps, market);
    let fewer = pricing::fewer(&steps, market, &picks);
    // The first steps, then only the picks', so a pick far up the ladder still shows.
    let pick_steps: Vec<usize> = picks
        .iter()
        .filter_map(|p| steps.iter().position(|s| s.price == p.price))
        .collect();
    let shown = pricing::shown(steps.len(), LADDER_HEAD, &pick_steps);
    let after = shown.last().map_or(0, |row| match *row {
        pricing::Shown::Step(i) => i + 1,
        pricing::Shown::Gap { to, .. } => to,
    });
    #[allow(clippy::cast_precision_loss)] // units, far below 2^52
    let rows = shown
        .iter()
        .map(|row| match *row {
            pricing::Shown::Gap { from, to } => LadderLine::Gap {
                units: steps[from..to].iter().map(|s| s.units).sum(),
                from: Coins::of(steps[from].price),
                to: Coins::of(steps[to - 1].price),
            },
            pricing::Shown::Step(i) => {
                let s = &steps[i];
                LadderLine::Step(LadderRow {
                    money: Coins::of(s.price),
                    units: s.units,
                    below: s.below,
                    wait: per_hour.map_or_else(String::new, |r| {
                        if s.below == 0 {
                            "first in line".to_owned()
                        } else {
                            pricing::wait(s.below as f64 / r)
                        }
                    }),
                    picks: picks
                        .iter()
                        .filter(|p| p.price == s.price)
                        .map(|p| p.pace.label())
                        .collect::<Vec<_>>()
                        .join(", "),
                })
            }
        })
        .collect();
    Listed::Priced(Selling {
        picks: picks
            .into_iter()
            .map(|p| Pick {
                label: p.pace.label(),
                money: Coins::of(p.price),
                why: p.why,
                vendor_better: p.vendor_better,
            })
            .collect(),
        more: steps[after..].iter().map(|s| s.units).sum(),
        rows,
        per_day: per_hour.map(|r| sales::rate(r * 24.0)),
        taken: ago(now - taken),
        fewer,
    })
}
