//! What the auction pages show, worked out for the views. zesquad-core's types can't be
//! serialised, so what a view needs of them is copied: amounts as [`Coins`], charts as lengths
//! in [`Px`].

mod card;
mod charts;
mod crafting;
mod drawings;
mod item;
mod overview;
mod prices;
pub mod sections;
mod selling;

use std::collections::HashMap;
use std::fmt::Write as _;

use serde::{Serialize, Serializer};
use zesquad_core::Region;
use zesquad_core::auctions::{self, House, Money, Scope};
use zesquad_core::crafting::{Recipe, Source};
use zesquad_core::items;
use zesquad_core::market;
use zesquad_core::sales::{self, Sales};

use super::ago;
use crate::models::KnownItem;

pub use card::ItemCard;
pub use item::{ItemQuery, ItemView, TZ_COOKIE};
pub use overview::{AuctionsPage, AuctionsQuery};

/// The items a page names, by id.
type Known = HashMap<u32, KnownItem>;

/// Money as the views' `coins` macro shows it: each coin's amount, name and letter.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Coins(Vec<(String, &'static str, &'static str)>);

impl Coins {
    fn of(copper: u64) -> Self {
        Self(Money::from_copper(copper).coins())
    }

    /// For small print (see [`Money::brief`]).
    fn brief(copper: u64) -> Self {
        Self(Money::brief(copper).coins())
    }
}

/// A length in a chart, in pixels, written as Rust does: `720`, where a view writes the number
/// as `720.0`.
#[derive(Clone, Copy)]
struct Px(f64);

impl Serialize for Px {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&self.0)
    }
}

/// The method docs a hint links to, on GitHub as the repo is public.
mod docs {
    pub const CRAFTING: &str = "https://github.com/tinnet/zesquad/blob/main/docs/crafting.md";
    pub const PRICES: &str =
        "https://github.com/tinnet/zesquad/blob/main/docs/architecture.md#auction-prices";
    pub const MATERIALS: &str = "https://github.com/tinnet/zesquad/blob/main/docs/materials.md";
    pub const WAYLAID: &str = "https://github.com/tinnet/zesquad/blob/main/docs/waylaid.md";
    pub const SALES: &str =
        "https://github.com/tinnet/zesquad/blob/main/docs/architecture.md#sales";
}

/// A list's note: one sentence on how to read it, and how it's worked out folded under it.
#[derive(Serialize)]
struct Hint {
    read: String,
    /// Behind "How it's worked out"; empty when there's nothing more to say.
    method: String,
    /// The doc that explains it in full: its link and what it explains.
    doc: Option<(&'static str, &'static str)>,
}

impl Hint {
    fn read(read: impl Into<String>) -> Self {
        Self {
            read: read.into(),
            method: String::new(),
            doc: None,
        }
    }

    fn none() -> Self {
        Self::read(String::new())
    }
}

/// One of the overview's filters: a name and its choices, one of them picked.
#[derive(Serialize)]
pub struct Filter {
    label: &'static str,
    choices: Vec<Choice>,
}

#[derive(Serialize)]
struct Choice {
    label: String,
    /// The overview with this picked and the other filters as they are.
    href: String,
    on: bool,
}

/// The overview's link for `region` and `scope`; a filter left at all is left out.
fn overview_href(region: Region, scope: Scope) -> String {
    format!("/auctions?{}", scope_query(region, scope))
}

/// `region` and `scope` as a link's query: `region=eu&faction=horde&ruleset=pvp`, what doesn't
/// narrow it left out.
fn scope_query(region: Region, scope: Scope) -> String {
    let mut query = format!("region={}", region.as_str());
    if let Some(f) = scope.faction {
        query.push_str("&faction=");
        query.push_str(f.slug());
    }
    if let Some(p) = scope.pool {
        query.push_str("&ruleset=");
        query.push_str(p.slug());
    }
    query
}

/// `region` and `scope` as the fields of a form: what [`scope_query`] puts in a link.
fn scope_fields(region: Region, scope: Scope) -> Vec<(&'static str, String)> {
    [
        ("region", Some(region.as_str().to_owned())),
        ("faction", scope.faction.map(|f| f.slug().to_owned())),
        ("ruleset", scope.pool.map(|p| p.slug().to_owned())),
    ]
    .into_iter()
    .filter_map(|(k, v)| Some((k, v?)))
    .collect()
}

/// Where an overview row's item page opens, so it shows what the row was about.
#[derive(Clone, Copy)]
enum Opens {
    /// On the house the row is about.
    House(House),
    /// In a region, on the house with the most on sale among those in the scope.
    Scope(Region, Scope),
}

impl Opens {
    fn href(self, item: u32) -> String {
        match self {
            Self::House(h) => format!(
                "/auctions/items/{item}?region={}&house={}",
                h.region.as_str(),
                h.id
            ),
            Self::Scope(region, scope) => {
                format!("/auctions/items/{item}?{}", scope_query(region, scope))
            }
        }
    }
}

/// The filters of the auction page at `path`, with `region` and `scope` picked.
fn scope_filters(path: &str, region: Region, scope: Scope) -> Vec<Filter> {
    use auctions::{Faction, Pool};
    let overview_href = |region, scope| format!("{path}?{}", scope_query(region, scope));
    let regions = auctions::REGIONS
        .into_iter()
        .map(|r| Choice {
            label: r.name().to_owned(),
            href: overview_href(r, scope),
            on: r == region,
        })
        .collect();
    let factions = [None, Some(Faction::Alliance), Some(Faction::Horde)]
        .into_iter()
        .map(|faction| Choice {
            label: faction.map_or("Both", Faction::name).to_owned(),
            href: overview_href(region, Scope { faction, ..scope }),
            on: faction == scope.faction,
        })
        .collect();
    let pools = [None, Some(Pool::Pvp), Some(Pool::Pve)]
        .into_iter()
        .map(|pool| Choice {
            label: pool.map_or("All", Pool::name).to_owned(),
            href: overview_href(region, Scope { pool, ..scope }),
            on: pool == scope.pool,
        })
        .collect();
    vec![
        Filter {
            label: "Region",
            choices: regions,
        },
        Filter {
            label: "Faction",
            choices: factions,
        },
        Filter {
            label: "Ruleset",
            choices: pools,
        },
    ]
}

#[derive(Serialize)]
struct OverviewRow {
    name: String,
    /// For the `q-<quality>` class; empty when unknown.
    quality: String,
    icon: String,
    /// The item's page.
    link: String,
    /// Under the name, before `place`: more about the item (a craft's reagents), or empty.
    /// Unlike `place` it wraps, as it can be long.
    note: String,
    /// Under the name: where (a house, a pool), or empty.
    place: String,
    /// Colours `place` (`faction-alliance`), or empty.
    place_class: &'static str,
    /// One per header.
    figures: Vec<Figure>,
}

/// A number in an overview row: money, or text such as a change; money's text goes before it
/// (a sign).
#[derive(Serialize)]
pub struct Figure {
    money: Option<Coins>,
    text: String,
    /// `up`, `down`, or empty.
    class: &'static str,
    /// A change's starting price, shown under it on a phone, where its own column is left out.
    was: Option<Coins>,
    /// A line under it; may be empty.
    sub: String,
    /// Coins in a line under it, between a sign and words: `−2s 40c a day`.
    sub_money: Option<(&'static str, Coins, &'static str)>,
}

impl Figure {
    fn money(copper: u64) -> Self {
        Self::coins(Coins::of(copper), "")
    }

    fn coins(money: Coins, class: &'static str) -> Self {
        Self {
            money: Some(money),
            text: String::new(),
            class,
            was: None,
            sub: String::new(),
            sub_money: None,
        }
    }

    /// A gain or, with a minus sign, a loss; brief (see [`Coins::brief`]).
    fn signed(copper: i64) -> Self {
        let coins = Coins::brief(copper.unsigned_abs());
        if copper < 0 {
            Self {
                text: "−".to_owned(),
                ..Self::coins(coins, "down")
            }
        } else {
            Self::coins(coins, "up")
        }
    }

    fn text(text: String, class: &'static str) -> Self {
        Self {
            money: None,
            text,
            class,
            was: None,
            sub: String::new(),
            sub_money: None,
        }
    }
}

/// Icons are shown at 18 pixels; this size is twice that, sharp on high-density screens.
const ICON_SIZE: u32 = 36;

/// How far back the price lines go.
const PRICE_DAYS: i64 = 7;

/// The region the overview shows: the one asked for if it's followed, else the default one if
/// that is, else the first followed.
fn overview_region(asked: Option<&str>, default: Region) -> Region {
    let followed = |r: &Region| auctions::REGIONS.contains(r);
    asked
        .and_then(|r| r.parse::<Region>().ok())
        .filter(followed)
        .or(Some(default).filter(followed))
        .unwrap_or(auctions::REGIONS[0])
}

/// The overview's freshness line: how long ago the `latest` snapshot was taken, and the
/// `last_day` rising and falling compare with the one before. Empty without a snapshot.
fn freshness(latest: Option<i64>, last_day: Option<i64>, now: i64) -> String {
    let Some(at) = latest else {
        return String::new();
    };
    let taken = auctions::day_label(auctions::day(at));
    let clock = zesquad_core::archive::Utc::from_unix(at);
    let mut line = format!(
        "Latest snapshot {} ({taken}, {:02}:{:02} UTC).",
        ago(now - at),
        clock.hour,
        clock.minute
    );
    if let Some(day) = last_day {
        let label = auctions::day_label;
        let _ = write!(
            line,
            " Rising and falling compare {} with {}, UTC days.",
            label(day),
            label(day - 1)
        );
    }
    line
}

/// A row for `item`, its page opening as `opens` says, with `place` under its name coloured
/// by `place_class`.
fn item_row(
    known: &Known,
    item: u32,
    opens: Opens,
    (place, place_class): (String, &'static str),
    figures: Vec<Figure>,
) -> OverviewRow {
    let found = known.get(&item);
    OverviewRow {
        name: item_name(known, item),
        quality: found.map_or_else(String::new, |f| items::quality_class(&f.quality)),
        icon: items::icon_url(found.and_then(|f| f.icon), ICON_SIZE),
        link: opens.href(item),
        note: String::new(),
        place,
        place_class,
        figures,
    }
}

/// `from 2 × Linen Cloth, Salt (vendor)`, with `makes 2, ` first for a recipe that makes more
/// than one.
fn reagents_note(recipe: &Recipe, known: &Known) -> String {
    let parts: Vec<String> = recipe
        .reagents
        .iter()
        .map(|r| {
            let name = item_name(known, r.item);
            let name = match r.source {
                Source::AuctionHouse => name,
                Source::Vendor => format!("{name} (vendor)"),
            };
            match r.count {
                1 => name,
                n => format!("{n} × {name}"),
            }
        })
        .collect();
    let makes = match recipe.makes {
        1 => String::new(),
        n => format!("makes {n}, "),
    };
    format!("{makes}from {}", parts.join(", "))
}

/// An item's name, or `Item 1234` while its details aren't known.
fn item_name(known: &Known, item: u32) -> String {
    known
        .get(&item)
        .map_or_else(|| format!("Item {item}"), |f| f.name.clone())
}

/// `item`'s units sold a day in `sold`; `None` until enough was compared.
fn sold_a_day(sold: &Sales, item: u32) -> Option<f64> {
    if sold.seconds < market::MIN_COMPARED {
        return None;
    }
    let units = sold
        .items
        .iter()
        .find(|s| s.item == item)
        .map_or(0, |s| s.sold);
    sales::per_day(units, sold.seconds)
}
