//! What crafting an item costs and makes.

use serde::Serialize;
use zesquad_core::auctions::House;
use zesquad_core::candles::Resolution;
use zesquad_core::crafting::{self as craft, Source};
use zesquad_core::items;
use zesquad_core::time_of_day::Zone;

use super::item::item_href;
use super::{Coins, Figure, item_name};
use crate::models::{AuctionHouse, Item};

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

/// What crafting `product` costs in `house` (whose row is `row`) now, if its recipe is one
/// priced; `view` is the page's resolution and clock, for links to the reagents.
pub async fn crafting(
    (house, row): (House, &AuctionHouse),
    product: u32,
    view: (Resolution, Option<&Zone>),
) -> laravel::Result<Option<Crafting>> {
    let Some(recipe) = craft::recipe_for(product) else {
        return Ok(None);
    };
    let ids: Vec<u32> = recipe.reagents.iter().map(|r| r.item).collect();
    let known = Item::known(&ids).await?;
    // The house's last listings however old, like the rest of the page.
    let on_sale = row
        .on_sale(&craft::items([recipe]), None)
        .await?
        .map_or_else(Default::default, |(_, s)| s);
    let costing = craft::price_on(recipe, &on_sale, |item| known.get(&item)?.buy_price());
    let rows = costing
        .reagents
        .iter()
        .map(|&(r, total)| {
            let found = known.get(&r.item);
            ReagentRow {
                name: item_name(&known, r.item),
                quality: found.map_or_else(String::new, Item::quality_class),
                icon: items::icon_url(found.and_then(|item| item.icon), 36),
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
