//! A kind of material's prices.

use std::collections::HashMap;

use laravel::task;
use serde::Serialize;
use zesquad_core::auctions::{self, House, ItemPrices};
use zesquad_core::items::{self, Material, Origin};

use super::{Body, Section, SectionPage, Visit, house_choices, only};
use crate::http::presenters::auctions::prices::{HousePrices, Lead, RegionPrices, region_prices};
use crate::http::presenters::auctions::{
    Choice, Filter, Hint, Opens, PRICE_DAYS, docs, freshness, scope_query,
};
use crate::models::{AuctionHouse, Item, KnownItem};

/// How a material page sorts its items.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sort {
    /// Lowest item level first, which follows the gathering skill needed: the default.
    Level,
    /// Dearest first, at the median now.
    Price,
}

impl Sort {
    fn parse(sort: Option<&str>) -> Self {
        match sort {
            Some("price") => Self::Price,
            _ => Self::Level,
        }
    }

    /// Its links' query, after the house's: empty for the default.
    fn query(self) -> &'static str {
        match self {
            Self::Level => "",
            Self::Price => "&sort=price",
        }
    }
}

/// Some of a material page's items, by where they come from.
#[derive(Serialize)]
pub struct MaterialSection {
    name: &'static str,
    pub regions: Vec<RegionPrices>,
}

/// Some items' prices in a house's latest snapshot of the last [`PRICE_DAYS`], by item, and
/// when it was taken; `None` when it has none that recent.
async fn latest(
    house: House,
    items: &[u32],
    since: i64,
) -> laravel::Result<Option<(i64, HashMap<u32, ItemPrices>)>> {
    let now = AuctionHouse::of(house)
        .await?
        .prices_now(items, Some(since))
        .await?;
    Ok(now.map(|(at, prices)| (at, prices.into_iter().map(|p| (p.item, p)).collect())))
}

pub async fn page(material: Material, visit: &Visit) -> laravel::Result<SectionPage> {
    let now = laravel::now().timestamp().as_second();
    let since = now - PRICE_DAYS * auctions::DAY;
    let house = visit.house;
    let (mut found, counts) = task::try_join!(KnownItem::trade_goods(material), Item::counts())?;
    // Only what's on sale now: the item data knows every cloth ever made.
    let ids: Vec<u32> = found.iter().map(|f| f.id).collect();
    let (at, prices) = latest(house, &ids, since).await?.unzip();
    let prices = prices.unwrap_or_default();
    found.retain(|f| prices.contains_key(&f.id));
    let sort = Sort::parse(visit.sort.as_deref());
    if sort == Sort::Price {
        // Stable: equal prices keep their level order.
        found.sort_by_key(|f| std::cmp::Reverse(prices.get(&f.id).map(|p| p.median_price)));
    }
    let ids: Vec<u32> = found.iter().map(|f| f.id).collect();
    let series = HousePrices::of(house, &ids, since).await?;
    let sections = Origin::ALL
        .into_iter()
        .filter_map(|o| {
            let of: Vec<KnownItem> = found
                .iter()
                .filter(|f| items::origin(material, f.id) == o)
                .cloned()
                .collect();
            (!of.is_empty()).then(|| MaterialSection {
                name: o.label(material),
                regions: region_prices(
                    &of,
                    std::slice::from_ref(&series),
                    (since, now),
                    &Lead::filtered(house.region, only(house)),
                    |item, _| Opens::House(house).href(item),
                ),
            })
        })
        .collect();
    let name = material.name().to_lowercase();
    let hint = Hint {
        read: format!(
            "Every {name} item on sale now in this house, by where it comes from: its typical \
             price per unit (the median of what's on sale), how it moved over the last \
             {PRICE_DAYS} days, its lowest and highest, and about how many sell a day."
        ),
        method: "Items are the item data's trade goods of this kind. Where each comes from is \
                 a list written down from Classic, as Battle.net doesn't say; items not yet on \
                 it go under Not sorted yet. Level is the item's, which follows the skill \
                 needed to gather it. Sold means gone between hourly dumps while it still had \
                 hours left, so bought or cancelled."
            .to_owned(),
        doc: Some((docs::MATERIALS, "where materials come from")),
    };
    let known = counts.forever + counts.classic + counts.missing;
    let looking_up = known < counts.seen;
    let mut page = SectionPage::new(
        Section::Material(material),
        visit,
        (freshness(at, None, now), hint),
        Body::Material(sections),
    )
    .explain(at.is_some(), |house| {
        if looking_up {
            format!("No {name} identified on sale in the {house} house yet.")
        } else {
            format!("No {name} is on sale in the {house} house right now.")
        }
    });
    page.filters = house_choices(page.on, house, sort.query());
    let sorted = |label: &'static str, by: Sort| Choice {
        label: label.to_owned(),
        href: format!(
            "{}?{}{}",
            page.on.path(),
            scope_query(house.region, only(house)),
            by.query()
        ),
        on: sort == by,
    };
    page.filters.push(Filter {
        label: "Sort",
        choices: vec![sorted("Level", Sort::Level), sorted("Price", Sort::Price)],
    });
    if looking_up {
        page.pending = Some(format!(
            "Item details are still being looked up ({known} of {} so far), so some {name} \
             may be missing.",
            counts.seen
        ));
    }
    Ok(page)
}
