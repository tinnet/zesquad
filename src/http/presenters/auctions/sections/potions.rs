//! What flasks, potions, elixirs and draughts cost and earn.

use laravel::task;
use serde::Serialize;
use zesquad_core::auctions;
use zesquad_core::crafting::{self as craft, Brew, Recipe};

use super::{Body, CraftRow, Section, SectionPage, Visit, recipe_head, vendor_prices};
use crate::http::presenters::auctions::prices::{HousePrices, price_cell};
use crate::http::presenters::auctions::{
    Coins, Figure, Hint, PRICE_DAYS, docs, freshness, reagents_note,
};
use crate::models::{AuctionHouse, KnownItem};

/// One of the Potions page's sections.
#[derive(Serialize)]
pub struct BrewView {
    slug: &'static str,
    name: &'static str,
    /// Most profitable to buy for first, then what can be made but not sold here, cheapest
    /// first.
    rows: Vec<CraftRow>,
    /// How many of its recipes have neither their reagents nor their result on sale.
    unpriced: usize,
}

pub async fn page(visit: &Visit) -> laravel::Result<SectionPage> {
    let now = laravel::now().timestamp().as_second();
    let since = now - PRICE_DAYS * auctions::DAY;
    let house = visit.house;
    let row = AuctionHouse::of(house).await?;
    let recipes = || Brew::ALL.into_iter().flat_map(craft::brews);
    let ids = craft::items(recipes());
    let products: Vec<u32> = recipes().map(|r| r.product).collect();
    let (on_sale, series, known, vendor) = task::try_join!(
        row.on_sale(&ids, Some(since)),
        HousePrices::of(house, &products, since),
        KnownItem::by_id(&ids),
        vendor_prices(recipes()),
    )?;
    let (at, on_sale) = on_sale.unzip();
    let on_sale = on_sale.unwrap_or_default();
    let brews = Brew::ALL
        .into_iter()
        .filter_map(|brew| {
            let all: Vec<&Recipe> = craft::brews(brew).collect();
            let mut rows: Vec<_> = all
                .iter()
                .filter_map(|&recipe| {
                    let c = craft::price_on(recipe, &on_sale, |item| vendor.get(&item).copied());
                    let sells =
                        price_cell(recipe.product, &series.series, &series.sold, (since, now));
                    if c.cost.is_none() && sells.is_none() {
                        return None;
                    }
                    let note = format!("{} · {}", reagents_note(recipe, &known), recipe.made_by());
                    let key = (
                        c.buying.is_none(),
                        std::cmp::Reverse(c.buying),
                        c.cost.is_none(),
                        c.cost,
                    );
                    let row = CraftRow {
                        item: recipe_head(&known, recipe, house, note),
                        cost: c.cost.map(Coins::of),
                        sells,
                        own: c.own.map(Figure::signed),
                        buying: c.buying.map(Figure::signed),
                    };
                    Some((key, row))
                })
                .collect();
            if rows.is_empty() {
                return None;
            }
            rows.sort_by_key(|(key, _)| *key);
            Some(BrewView {
                slug: brew.slug(),
                name: brew.name(),
                unpriced: all.len() - rows.len(),
                rows: rows.into_iter().map(|(_, r)| r).collect(),
            })
        })
        .collect();
    let hint = Hint {
        read: "What each flask, potion, elixir and draught costs to make in this house, and \
               what it earns: using your own herbs instead of selling them, or buying them. \
               Most profitable to buy for first; then what's made but not on sale here, \
               cheapest first."
            .to_owned(),
        method: format!(
            "Reagents cost what buying them takes from the cheapest listing up, or a vendor's \
             price for the vials and spices; the result sells at its cheapest listing, less \
             the auction house's {}% cut. Recipes are Battle.net's, which don't say the skill \
             each needs. Forever's healing potions are First Aid's, and the Discolored ones, which \
             carry a debuff, Alchemy's.",
            craft::CUT_PERCENT
        ),
        doc: Some((docs::CRAFTING, "how a craft's profit is worked out")),
    };
    let page = SectionPage::new(
        Section::Potions,
        visit,
        (freshness(at, None, now), hint),
        Body::Potions(brews),
    )
    .explain(at.is_some(), |house| {
        format!("No potion's reagents or results are on sale in the {house} house.")
    });
    Ok(page)
}
