//! Whether processing materials pays.

use laravel::task;
use serde::Serialize;
use zesquad_core::auctions;
use zesquad_core::crafting::{self as craft, Group};

use super::{Body, Section, SectionPage, Visit, recipe_head, vendor_prices};
use crate::http::presenters::auctions::{
    Coins, Figure, Hint, OverviewRow, PRICE_DAYS, docs, freshness, reagents_note,
};
use crate::models::{AuctionHouse, KnownItem};

#[derive(Serialize)]
pub struct GroupView {
    slug: &'static str,
    name: &'static str,
    /// What pays one way or the other, best first.
    rows: Vec<ProcessRow>,
    /// What loses both ways, folded away.
    losing: Vec<ProcessRow>,
}

#[derive(Serialize)]
pub struct ProcessRow {
    /// The product, with its recipe under it.
    item: OverviewRow,
    /// What a craft's results sell for, before the cut.
    sells: Coins,
    /// What its materials cost to buy.
    cost: Coins,
    /// Using your own materials instead of selling them.
    own: Figure,
    /// Buying the materials.
    buying: Figure,
}

pub async fn page(visit: &Visit) -> laravel::Result<SectionPage> {
    let now = laravel::now().timestamp().as_second();
    let since = now - PRICE_DAYS * auctions::DAY;
    let house = visit.house;
    let row = AuctionHouse::of(house).await?;
    let ids = craft::items(Group::ALL.into_iter().flat_map(craft::processing));
    let (on_sale, known, vendor) = task::try_join!(
        row.on_sale(&ids, Some(since)),
        KnownItem::by_id(&ids),
        vendor_prices(Group::ALL.into_iter().flat_map(craft::processing)),
    )?;
    let (at, on_sale) = on_sale.unzip();
    let on_sale = on_sale.unwrap_or_default();
    let groups = Group::ALL
        .into_iter()
        .filter_map(|group| {
            // Only recipes priced here: most of a quiet house's aren't.
            let mut costed: Vec<(i64, i64, ProcessRow)> = craft::processing(group)
                .filter_map(|recipe| {
                    let c = craft::price_on(recipe, &on_sale, |item| vendor.get(&item).copied());
                    let (own, buying) = (c.own?, c.buying?);
                    let note = format!("{} · {}", reagents_note(recipe, &known), recipe.made_by());
                    let row = ProcessRow {
                        item: recipe_head(&known, recipe, house, note),
                        sells: Coins::brief(c.sells_for?),
                        cost: Coins::brief(c.cost?),
                        own: Figure::signed(own),
                        buying: Figure::signed(buying),
                    };
                    Some((own, buying, row))
                })
                .collect();
            if costed.is_empty() {
                return None;
            }
            costed.sort_by_key(|&(own, buying, _)| std::cmp::Reverse(own.max(buying)));
            let (rows, losing): (Vec<_>, Vec<_>) = costed
                .into_iter()
                .partition(|&(own, buying, _)| own >= 0 || buying >= 0);
            Some(GroupView {
                slug: group.slug(),
                name: group.name(),
                rows: rows.into_iter().map(|(_, _, r)| r).collect(),
                losing: losing.into_iter().map(|(_, _, r)| r).collect(),
            })
        })
        .collect();
    let hint = Hint {
        read: "Whether processing a material pays in this house, most profitable first: \
               against selling the materials as they are, and when you buy them. What loses \
               both ways is folded under each group."
            .to_owned(),
        method: format!(
            "Materials cost what buying them takes from the cheapest listing up, or a vendor's \
             price (salt, vials); results and your own materials sell at their cheapest \
             listing, each sale less the auction house's {}% cut. Recipes are Battle.net's.",
            craft::CUT_PERCENT
        ),
        doc: Some((docs::CRAFTING, "how a craft's profit is worked out")),
    };
    let page = SectionPage::new(
        Section::Processing,
        visit,
        (freshness(at, None, now), hint),
        Body::Processing(groups),
    )
    .explain(at.is_some(), |house| {
        format!("No recipe here has its materials and results on sale in the {house} house.")
    });
    Ok(page)
}
