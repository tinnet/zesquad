//! What each cooldown craft earns.

use laravel::task;
use zesquad_core::auctions;
use zesquad_core::crafting::{self as craft, Cooldown, Recipe};

use super::{Body, CraftRow, Section, SectionPage, Visit, recipe_head, vendor_prices};
use crate::http::presenters::auctions::prices::{HousePrices, price_cell};
use crate::http::presenters::auctions::{
    Coins, Figure, Hint, PRICE_DAYS, docs, freshness, reagents_note,
};
use crate::models::{AuctionHouse, KnownItem};

/// A gain or loss, with what it comes to a day over a cooldown under it.
fn with_per_day(amount: i64, cooldown: Cooldown) -> Figure {
    let daily = cooldown.per_day(amount);
    Figure {
        sub_money: Some((
            if daily < 0 { "−" } else { "" },
            Coins::brief(daily.unsigned_abs()),
            "a day",
        )),
        ..Figure::signed(amount)
    }
}

/// How often `recipe` can be made, and what shares the wait.
fn every(recipe: &Recipe, cooldown: Cooldown) -> String {
    let mut line = format!("every {} hours", cooldown.hours);
    if let Some(shared) = cooldown.shared {
        let others: Vec<&str> = craft::cooldowns()
            .filter(|(r, c)| r.product != recipe.product && c.shared == Some(shared))
            .map(|(r, _)| r.name)
            .collect();
        if !others.is_empty() {
            line.push_str(", shared with ");
            line.push_str(&others.join(" and "));
        }
    }
    line
}

pub async fn page(visit: &Visit) -> laravel::Result<SectionPage> {
    let now = laravel::now().timestamp().as_second();
    let since = now - PRICE_DAYS * auctions::DAY;
    let house = visit.house;
    let row = AuctionHouse::of(house).await?;
    let recipes: Vec<(&Recipe, Cooldown)> = craft::cooldowns().collect();
    let ids = craft::items(recipes.iter().map(|(r, _)| *r));
    let products: Vec<u32> = recipes.iter().map(|(r, _)| r.product).collect();
    let (on_sale, series, known, vendor) = task::try_join!(
        row.on_sale(&ids, Some(since)),
        HousePrices::of(house, &products, since),
        KnownItem::by_id(&ids),
        vendor_prices(recipes.iter().map(|(r, _)| *r)),
    )?;
    let (at, on_sale) = on_sale.unzip();
    let on_sale = on_sale.unwrap_or_default();
    let mut rows: Vec<(Option<i64>, CraftRow)> = recipes
        .iter()
        .map(|&(recipe, cooldown)| {
            let c = craft::price_on(recipe, &on_sale, |item| vendor.get(&item).copied());
            let note = format!(
                "{} · {}, {}",
                recipe.made_by(),
                reagents_note(recipe, &known),
                every(recipe, cooldown)
            );
            let row = CraftRow {
                item: recipe_head(&known, recipe, house, note),
                cost: c.cost.map(Coins::of),
                sells: price_cell(recipe.product, &series.series, &series.sold, (since, now)),
                own: c.own.map(|o| with_per_day(o, cooldown)),
                buying: c.buying.map(|b| with_per_day(b, cooldown)),
            };
            (c.own.map(|o| cooldown.per_day(o)), row)
        })
        .collect();
    // What pays most a day first; what can't be priced last.
    rows.sort_by_key(|&(daily, _)| std::cmp::Reverse(daily));
    let hint = Hint {
        read: "What each cooldown craft earns in this house, most a day first: using your own \
               reagents instead of selling them, or buying them, and what that comes to a day \
               over the cooldown."
            .to_owned(),
        method: format!(
            "Reagents cost what buying them takes from the cheapest listing up, or a vendor's \
             price; the result sells at its cheapest listing, less the auction house's {}% \
             cut. Using your own reagents counts what selling them at their cheapest listing \
             would have left after the cut: gathered isn't free. Cooldowns are from wow.gg's \
             guide to Forever.",
            craft::CUT_PERCENT
        ),
        doc: Some((docs::CRAFTING, "how a craft's profit is worked out")),
    };
    let page = SectionPage::new(
        Section::Cooldowns,
        visit,
        (freshness(at, None, now), hint),
        Body::Cooldowns(rows.into_iter().map(|(_, r)| r).collect()),
    )
    .explain(at.is_some(), |house| {
        format!("None of these crafts' reagents and results are on sale in the {house} house.")
    });
    Ok(page)
}
