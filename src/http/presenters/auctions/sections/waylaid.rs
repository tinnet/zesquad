//! What a Merchant's Favor costs from each Waylaid crate.

use laravel::task;
use serde::Serialize;
use zesquad_core::auctions::{self, House};
use zesquad_core::waylaid;

use super::{Body, Section, SectionPage, Visit, house_choices, only};
use crate::http::presenters::auctions::{
    Coins, Figure, Hint, Known, Opens, OverviewRow, PRICE_DAYS, docs, freshness, item_row,
    scope_query,
};
use crate::models::{AuctionHouse, Item};

/// What the Waylaid table is sorted by: a price cheapest first (what isn't on sale last), or
/// the crate, Apprentice to Artisan and by name within each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CrateSort {
    Crate,
    Empty,
    Bundle,
    Found,
    /// A Favor buying the crate too: the default.
    Bought,
}

impl CrateSort {
    fn parse(sort: Option<&str>) -> Self {
        match sort {
            Some("crate") => Self::Crate,
            Some("empty") => Self::Empty,
            Some("bundle") => Self::Bundle,
            Some("found") => Self::Found,
            _ => Self::Bought,
        }
    }

    /// Its links' query, after the house's: empty for the default.
    fn query(self) -> &'static str {
        match self {
            Self::Crate => "&sort=crate",
            Self::Empty => "&sort=empty",
            Self::Bundle => "&sort=bundle",
            Self::Found => "&sort=found",
            Self::Bought => "",
        }
    }
}

/// The crates and the table's headers, which sort it.
#[derive(Serialize)]
pub struct Crates {
    pub rows: Vec<CrateRow>,
    heads: Vec<SortHead>,
}

/// A table header: its text wide and on a phone, and the link that sorts by it, if it does.
#[derive(Serialize)]
pub struct SortHead {
    wide: &'static str,
    phone: &'static str,
    /// A figure's column, right-aligned.
    num: bool,
    href: Option<String>,
    /// The table is sorted by it.
    on: bool,
}

#[derive(Serialize)]
pub struct CrateRow {
    /// The crate, with its level and bundles under it.
    item: OverviewRow,
    favor: Figure,
    /// The empty crate's cheapest listing.
    pub empty: Option<Coins>,
    /// The cheapest bundle's cost, with what it is under it.
    pub bundle: Option<Figure>,
    /// A Favor's cost filling a crate you have, and buying the crate too.
    found: Option<Figure>,
    bought: Option<Figure>,
}

/// `20 Peacebloom`, or `Item 2447` while neither is known.
fn bundle_name(known: &Known, b: &waylaid::Bundle) -> String {
    let known = known.get(&b.item).and_then(|item| item.name.as_deref());
    let name = known.unwrap_or(b.name);
    format!("{} {name}", b.count)
}

/// `c`'s row, `f` its pricing in `house`.
fn crate_row(c: &waylaid::Crate, f: &waylaid::Filling, known: &Known, house: House) -> CrateRow {
    let options: Vec<String> = c.bundles.iter().map(|b| bundle_name(known, b)).collect();
    let note = format!("Level {} · fill with {}", c.level, options.join(" or "));
    let head = item_row(
        known,
        c.item,
        Opens::House(house),
        (String::new(), ""),
        Vec::new(),
    );
    // A cost per Favor, or the silver left over once the filling is paid for.
    let per_favor = |copper: i64| {
        let coins = Coins::of(copper.unsigned_abs());
        if copper < 0 {
            Figure {
                text: "+".to_owned(),
                sub: "back".to_owned(),
                ..Figure::coins(coins, "up")
            }
        } else {
            Figure::coins(coins, "")
        }
    };
    let (found, bought) = (f.per_favor(c, false), f.per_favor(c, true));
    CrateRow {
        item: OverviewRow {
            name: if known.contains_key(&c.item) {
                head.name.clone()
            } else {
                format!("Waylaid Crate: {}", c.name)
            },
            note,
            ..head
        },
        favor: Figure::text(c.favor().to_string(), ""),
        empty: f.empty.map(Coins::of),
        bundle: f.bundle.map(|(b, cost)| Figure {
            sub: bundle_name(known, &b),
            ..Figure::money(cost)
        }),
        found: found.map(per_favor),
        bought: bought.map(per_favor),
    }
}

/// The Waylaid table's headers, sorted by `sort`, each linking to the table in `house` sorted
/// by it.
fn crate_heads(sort: CrateSort, house: House) -> Vec<SortHead> {
    let href = |by: CrateSort| {
        format!(
            "{}?{}{}",
            Section::Waylaid.path(),
            scope_query(house.region, only(house)),
            by.query()
        )
    };
    let head = |wide, phone, by: Option<CrateSort>| SortHead {
        wide,
        phone,
        num: wide != "Crate",
        href: by.map(href),
        on: by == Some(sort),
    };
    vec![
        head("Crate", "Crate", Some(CrateSort::Crate)),
        head("Favor", "Favor", None),
        head("Empty crate", "Empty crate", Some(CrateSort::Empty)),
        head("Cheapest bundle", "Bundle", Some(CrateSort::Bundle)),
        head("Per Favor, crate found", "Found", Some(CrateSort::Found)),
        head("Per Favor, crate bought", "Bought", Some(CrateSort::Bought)),
    ]
}

pub async fn page(visit: &Visit) -> laravel::Result<SectionPage> {
    let now = laravel::now().timestamp().as_second();
    let since = now - PRICE_DAYS * auctions::DAY;
    let house = visit.house;
    let row = AuctionHouse::of(house).await?;
    let ids = waylaid::items();
    let (on_sale, known) = task::try_join!(row.on_sale(&ids, Some(since)), Item::known(&ids),)?;
    let (at, on_sale) = on_sale.unzip();
    let on_sale = on_sale.unwrap_or_default();
    let sort = CrateSort::parse(visit.sort.as_deref());
    let mut rows: Vec<_> = waylaid::CRATES
        .iter()
        .map(|c| {
            let f = waylaid::fill(c, &on_sale);
            let row = crate_row(c, &f, &known, house);
            let (found, bought) = (f.per_favor(c, false), f.per_favor(c, true));
            let copper = |c: u64| i64::try_from(c).unwrap_or(i64::MAX);
            let bundle = f.bundle.map(|(_, cost)| copper(cost));
            // The price sorted by first, then the others to settle ties; a Favor that pays
            // back more than it costs is below zero, so it comes first.
            let prices = match sort {
                CrateSort::Crate => Vec::new(),
                CrateSort::Empty => vec![f.empty.map(copper), bought],
                CrateSort::Bundle => vec![bundle, found],
                CrateSort::Found => vec![found, bought],
                CrateSort::Bought => vec![bought, found],
            };
            (prices, (c.tier, row.item.name.clone()), row)
        })
        .collect();
    // What isn't on sale after what is, by each price in turn.
    rows.sort_by(|(a, an, _), (b, bn, _)| {
        let by_price = a
            .iter()
            .zip(b)
            .fold(std::cmp::Ordering::Equal, |o, (x, y)| {
                o.then(x.is_none().cmp(&y.is_none())).then(x.cmp(y))
            });
        by_price.then_with(|| an.cmp(bn))
    });
    let heads = crate_heads(sort, house);
    let hint = Hint {
        read: "What a Merchant's Favor costs in this house, cheapest first: filling a crate \
               you found with its cheapest bundle, or buying the empty crate too. A filled \
               crate binds to you, so only empty crates and materials trade."
            .to_owned(),
        method: format!(
            "A bundle costs what buying it takes from the cheapest listing up; the crate costs \
             its cheapest listing. Divided by the crate's Favor, less the {}c each Favor pays \
             back: where that silver is more, what's left over shows in green as \"back\". Favor is 5, 10, 15 and 20 for Apprentice, Journeyman, Expert and Artisan \
             crates, twice that for crafted goods: Wowhead's quest data has the eight \
             hand-ins. The bundles are Battle.net's.",
            waylaid::COPPER_PER_FAVOR
        ),
        doc: Some((docs::WAYLAID, "how crates are priced")),
    };
    let mut page = SectionPage::new(
        Section::Waylaid,
        visit,
        (freshness(at, None, now), hint),
        Body::Waylaid(Crates {
            rows: rows.into_iter().map(|(_, _, r)| r).collect(),
            heads,
        }),
    )
    .explain(at.is_some(), |house| {
        format!("No Waylaid crates or their materials are on sale in the {house} house.")
    });
    page.filters = house_choices(page.on, house, sort.query());
    Ok(page)
}
