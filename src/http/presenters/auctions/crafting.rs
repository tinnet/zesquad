//! What crafting an item costs and makes.

use serde::Serialize;
use zesquad_core::auctions::House;
use zesquad_core::candles::Resolution;
use zesquad_core::crafting::{self as craft, Source};
use zesquad_core::items;
use zesquad_core::time_of_day::Zone;

use super::item::item_href;
use super::{Coins, Figure};
use crate::models::{AuctionListings, Item, KnownItem};

/// What crafting the item costs and makes, for the few recipes priced
/// ([`zesquad_core::crafting`]), at the house's lowest listings now.
#[derive(Serialize)]
pub struct Crafting {
    /// `Alchemy 40`.
    skill: String,
    makes: u64,
    rows: Vec<ReagentRow>,
    cost: Option<Coins>,
    sells_for: Option<Coins>,
    /// Buying the reagents here and selling the product.
    buying: Option<Figure>,
    /// Crafting from your own reagents instead of selling them.
    own: Option<Figure>,
}

#[derive(Serialize)]
struct ReagentRow {
    name: String,
    /// For the `q-<quality>` class; empty when unknown.
    quality: String,
    icon: String,
    href: String,
    count: u64,
    /// Where the price is from: `cheapest on sale` or `vendor`.
    from: &'static str,
    each: Option<Coins>,
    total: Option<Coins>,
}

/// What crafting `product` costs in `house` now, if its recipe is one priced; `now` is the
/// product on sale there, `view` the page's resolution and clock, for links to the reagents.
pub async fn crafting(
    house: House,
    product: u32,
    view: (Resolution, Option<&Zone>),
) -> laravel::Result<Option<Crafting>> {
    let Some(recipe) = craft::recipe_for(product) else {
        return Ok(None);
    };
    let ids: Vec<u32> = recipe.reagents.iter().map(|r| r.item).collect();
    let found = KnownItem::by_id(&ids).await?;
    let vendor = Item::buy_prices(&ids).await?;
    // The house's last listings however old, like the rest of the page.
    let on_sale = AuctionListings::on_sale(house, &craft::items([recipe]), i64::MIN)
        .await?
        .map_or_else(Default::default, |(_, s)| s);
    let costing = craft::price_on(recipe, &on_sale, |item| vendor.get(&item).copied());
    let rows = costing
        .reagents
        .iter()
        .map(|&(r, total)| {
            let f = found.get(&r.item);
            ReagentRow {
                name: f.map_or_else(|| format!("Item {}", r.item), |f| f.name.clone()),
                quality: f.map_or_else(String::new, |f| items::quality_class(&f.quality)),
                icon: items::icon_url(f.and_then(|f| f.icon), 36),
                href: item_href(r.item, house, view.0, view.1),
                count: r.count,
                from: match r.source {
                    Source::AuctionHouse => "cheapest on sale",
                    Source::Vendor => "vendor",
                },
                // Buying several can climb past the cheapest: the average.
                each: total.map(|t| Coins::of(t / r.count.max(1))),
                total: total.map(Coins::of),
            }
        })
        .collect();
    Ok(Some(Crafting {
        skill: recipe.made_by(),
        makes: recipe.makes,
        rows,
        cost: costing.cost.map(Coins::of),
        sells_for: costing.sells_for.map(Coins::of),
        buying: costing.buying.map(Figure::signed),
        own: costing.own.map(Figure::signed),
    }))
}
