//! The auction pages beside the overview: cooldown crafts, processing materials, and each kind
//! of material's prices. Each shows one region's houses, narrowed like the overview.

use std::collections::HashMap;
use std::future::Future;

use askama::Template;
use askama_web::WebTemplate;
use axum::extract::{Path, Query, State};
use futures_util::{StreamExt as _, TryStreamExt as _};
use serde::Deserialize;
use sqlx::SqlitePool;
use zesquad_core::Region;
use zesquad_core::auctions::{self, House, ItemPrices, Money, Scope};
use zesquad_core::crafting::{self as craft, Cooldown, Group, Recipe};
use zesquad_core::items::Material;
use zesquad_core::theme::Theme;

use super::{
    AppError, AppState, Choice, Figure, Filter, HOUSES_AT_ONCE, Hint, HousePrices, Lead, Nav,
    Opens, OverviewRow, PRICE_DAYS, PriceCell, RegionPrices, Result, docs, freshness, house_series,
    item_row, overview_region, price_cell, reagents_note, region_prices, scope_filters,
    scope_query,
};
use crate::db;

/// One of the auction pages, for the links between them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Section {
    Overview,
    Cooldowns,
    Processing,
    Material(Material),
}

impl Section {
    fn label(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Cooldowns => "Cooldowns",
            Self::Processing => "Processing",
            Self::Material(m) => m.name(),
        }
    }

    fn path(self) -> String {
        match self {
            Self::Overview => "/auctions".to_owned(),
            Self::Cooldowns => "/auctions/cooldowns".to_owned(),
            Self::Processing => "/auctions/processing".to_owned(),
            Self::Material(m) => format!("/auctions/materials/{}", m.slug()),
        }
    }
}

/// The links between the auction pages, `on` picked, each keeping the region and houses.
pub(super) fn sections(on: Section, region: Region, scope: Scope) -> Vec<Filter> {
    let choice = |s: Section| Choice {
        label: s.label(),
        href: format!("{}?{}", s.path(), scope_query(region, scope)),
        on: s == on,
    };
    vec![
        Filter {
            label: "Pages",
            choices: [Section::Overview, Section::Cooldowns, Section::Processing]
                .into_iter()
                .map(choice)
                .collect(),
        },
        Filter {
            label: "Materials",
            choices: Material::ALL
                .into_iter()
                .map(|m| choice(Section::Material(m)))
                .collect(),
        },
    ]
}

#[derive(Deserialize)]
pub(super) struct ScopeQuery {
    region: Option<String>,
    faction: Option<String>,
    ruleset: Option<String>,
}

impl ScopeQuery {
    fn picked(&self, default: Region) -> (Region, Scope) {
        (
            overview_region(self.region.as_deref(), default),
            Scope::parse(self.faction.as_deref(), self.ruleset.as_deref()),
        )
    }
}

#[derive(Template, WebTemplate)]
#[template(path = "auction_section.html")]
pub(super) struct SectionPage {
    nav: Nav,
    on: Section,
    /// The links to the other auction pages.
    sections: Vec<Filter>,
    /// Region, faction and ruleset.
    filters: Vec<Filter>,
    /// When the latest snapshot of the houses shown was taken; empty without one.
    fresh: String,
    hint: Hint,
    body: Body,
}

pub(super) enum Body {
    Cooldowns(Vec<CooldownView>),
    /// The houses, a column each, and the groups of recipes.
    Processing(Vec<House>, Vec<GroupView>),
    Material(Vec<RegionPrices>),
}

impl SectionPage {
    fn new(
        nav: Nav,
        on: Section,
        (region, scope): (Region, Scope),
        (fresh, hint): (String, Hint),
        body: Body,
    ) -> Self {
        Self {
            nav,
            on,
            sections: sections(on, region, scope),
            filters: scope_filters(&on.path(), region, scope),
            fresh,
            hint,
            body,
        }
    }

    /// Whether there's nothing to show yet.
    fn is_empty(&self) -> bool {
        match &self.body {
            Body::Cooldowns(c) => c
                .iter()
                .flat_map(|c| &c.rows)
                .all(|r| r.cost.is_none() && r.sells.is_none()),
            Body::Processing(_, g) => g.is_empty(),
            Body::Material(r) => r.iter().all(|r| r.rows.is_empty()),
        }
    }
}

/// The houses of `region` in `scope`, as followed.
fn houses(region: Region, scope: Scope) -> Vec<House> {
    auctions::followed()
        .filter(|h| h.region == region && scope.contains(*h))
        .collect()
}

/// `f` for each of `houses`, a few at a time like the overview's, in their order.
async fn each_house<T, F, Fut>(houses: &[House], f: F) -> anyhow::Result<Vec<T>>
where
    F: Fn(House) -> Fut,
    Fut: Future<Output = anyhow::Result<T>>,
{
    futures_util::stream::iter(houses.iter().copied().map(f))
        .buffered(HOUSES_AT_ONCE)
        .try_collect()
        .await
}

/// Some items' prices in a house's latest snapshot of the last [`PRICE_DAYS`], and when it was
/// taken; no prices when it has none that recent.
struct Latest {
    house: House,
    at: Option<i64>,
    prices: HashMap<u32, ItemPrices>,
}

async fn latest(
    db: &SqlitePool,
    houses: &[House],
    items: &[u32],
    since: i64,
) -> anyhow::Result<Vec<Latest>> {
    each_house(houses, |house| async move {
        let now = db::items_now(db, house.region, house.id, items, since).await?;
        let (at, prices) = now.map_or((None, Vec::new()), |(at, p)| (Some(at), p));
        Ok(Latest {
            house,
            at,
            prices: prices.into_iter().map(|p| (p.item, p)).collect(),
        })
    })
    .await
}

/// The freshness line for the houses in `latest`.
fn fresh(latest: &[Latest], now: i64) -> String {
    freshness(latest.iter().filter_map(|l| l.at).max(), None, now)
}

/// Every item `recipes` use or make, once.
fn recipe_items<'a>(recipes: impl IntoIterator<Item = &'a Recipe>) -> Vec<u32> {
    let mut ids: Vec<u32> = recipes
        .into_iter()
        .flat_map(|r| std::iter::once(r.product).chain(r.reagents.iter().map(|g| g.item)))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// Prices one craft of `recipe` in a house: reagents and product at their median now, vendors'
/// reagents at what vendors charge.
fn costing(
    recipe: &Recipe,
    now: &HashMap<u32, ItemPrices>,
    vendor: &HashMap<u32, u64>,
) -> craft::Costing {
    craft::price(
        recipe,
        |item| now.get(&item).map(|p| p.median_price),
        |item| vendor.get(&item).copied(),
    )
}

/// What vendors charge for `recipes`' reagents that vendors sell. One whose details were never
/// looked up, as it's never listed (Salt), is queued to be, so it's priced from the next round.
async fn vendor_prices<'a>(
    db: &SqlitePool,
    recipes: impl IntoIterator<Item = &'a Recipe>,
) -> anyhow::Result<HashMap<u32, u64>> {
    let mut ids: Vec<u32> = recipes
        .into_iter()
        .flat_map(|r| r.reagents)
        .filter(|g| g.source == craft::Source::Vendor)
        .map(|g| g.item)
        .collect();
    ids.sort_unstable();
    ids.dedup();
    let prices = db::buy_prices(db, &ids).await?;
    ids.retain(|id| !prices.contains_key(id));
    if !ids.is_empty() {
        db::want_items(db, &ids).await?;
    }
    Ok(prices)
}

async fn known(db: &SqlitePool, ids: &[u32]) -> anyhow::Result<HashMap<u32, db::FoundItem>> {
    Ok(db::items_by_id(db, ids)
        .await?
        .into_iter()
        .map(|f| (f.id, f))
        .collect())
}

/// An item as a row's head, without figures, its page opening in `region` and `scope`.
fn head(
    known: &HashMap<u32, db::FoundItem>,
    item: u32,
    (region, scope): (Region, Scope),
) -> OverviewRow {
    item_row(
        known,
        item,
        Opens::Scope(region, scope),
        (String::new(), ""),
        Vec::new(),
    )
}

// ---- cooldowns ----

pub(super) struct CooldownView {
    item: OverviewRow,
    /// The recipe's name and who can make it: `Transmute: Arcanite · Alchemy 275`.
    recipe: String,
    from: String,
    /// `Every 47 hours, shared with Transmute: Legionite.`
    every: String,
    rows: Vec<CooldownRow>,
}

pub(super) struct CooldownRow {
    house: House,
    cost: Option<Money>,
    /// The product's price now and over the last days.
    sells: Option<PriceCell>,
    buying: Option<Figure>,
    own: Option<Figure>,
}

/// A gain or loss as text, brief: `−4s 75c`, `1g 20s`.
fn signed_text(copper: i64) -> String {
    let sign = if copper < 0 { "−" } else { "" };
    format!("{sign}{}", Money::brief(copper.unsigned_abs()).text())
}

/// A profit and, under it, what it comes to a day over the cooldown.
fn per_day(amount: Option<i64>, cooldown: Cooldown) -> Option<Figure> {
    let amount = amount?;
    Some(Figure {
        sub: format!("{} a day", signed_text(cooldown.per_day(amount))),
        ..Figure::signed(amount)
    })
}

/// How often `recipe` can be made, and what shares the wait.
fn every(recipe: &Recipe, cooldown: Cooldown) -> String {
    let mut line = format!("Every {} hours", cooldown.hours);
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
    line.push('.');
    line
}

pub(super) async fn cooldowns_page(
    State(state): State<AppState>,
    nav: Nav,
    Query(query): Query<ScopeQuery>,
) -> Result<SectionPage> {
    let now = db::now();
    let since = now - PRICE_DAYS * auctions::DAY;
    let picked = query.picked(state.default_region);
    let shown = houses(picked.0, picked.1);
    let recipes: Vec<(&Recipe, Cooldown)> = craft::cooldowns().collect();
    let ids = recipe_items(recipes.iter().map(|(r, _)| *r));
    let products: Vec<u32> = recipes.iter().map(|(r, _)| r.product).collect();
    let db = &state.db;
    let (latest, series, known, vendor) = tokio::try_join!(
        latest(db, &shown, &ids, since),
        each_house(&shown, |house| house_series(db, house, &products, since)),
        known(db, &ids),
        vendor_prices(db, recipes.iter().map(|(r, _)| *r)),
    )?;
    let crafts = recipes
        .iter()
        .map(|&(recipe, cooldown)| CooldownView {
            item: head(&known, recipe.product, picked),
            recipe: format!("{} · {}", recipe.name, recipe.made_by()),
            from: reagents_note(recipe, &known),
            every: every(recipe, cooldown),
            rows: latest
                .iter()
                .zip(&series)
                .map(|(l, p)| {
                    let c = costing(recipe, &l.prices, &vendor);
                    CooldownRow {
                        house: l.house,
                        cost: c.cost.map(Money::from_copper),
                        sells: price_cell(recipe.product, &p.series, &p.sold, (since, now)),
                        buying: per_day(c.buying, cooldown),
                        own: per_day(c.own, cooldown),
                    }
                })
                .collect(),
        })
        .collect();
    let hint = Hint {
        read: format!(
            "What each cooldown craft makes in {}: buying the reagents, or using your own \
             instead of selling them, and what that comes to a day over the cooldown.",
            picked.1.houses()
        ),
        method: format!(
            "Reagents and results at their typical price now (the median of what's on sale), \
             reagents vendors sell at the vendor's price, the result less the auction house's \
             {}% cut. Using your own reagents counts what selling them would have left after \
             the cut: gathered isn't free. Cooldowns are from wow.gg's guide to Forever.",
            craft::CUT_PERCENT
        ),
        doc: Some((docs::CRAFTING, "how a craft's profit is worked out")),
    };
    Ok(SectionPage::new(
        nav,
        Section::Cooldowns,
        picked,
        (fresh(&latest, now), hint),
        Body::Cooldowns(crafts),
    ))
}

// ---- processing ----

pub(super) struct GroupView {
    slug: &'static str,
    name: &'static str,
    rows: Vec<ProcessRow>,
}

pub(super) struct ProcessRow {
    /// The product, with the recipe under its name.
    item: OverviewRow,
    /// Per house: using your own reagents, with buying them under it; `None` when a price is
    /// missing.
    cells: Vec<Option<Figure>>,
}

pub(super) async fn processing_page(
    State(state): State<AppState>,
    nav: Nav,
    Query(query): Query<ScopeQuery>,
) -> Result<SectionPage> {
    let now = db::now();
    let since = now - PRICE_DAYS * auctions::DAY;
    let picked = query.picked(state.default_region);
    let shown = houses(picked.0, picked.1);
    let ids = recipe_items(Group::ALL.into_iter().flat_map(craft::processing));
    let db = &state.db;
    let (latest, known, vendor) = tokio::try_join!(
        latest(db, &shown, &ids, since),
        known(db, &ids),
        vendor_prices(db, Group::ALL.into_iter().flat_map(craft::processing)),
    )?;
    let groups = Group::ALL
        .into_iter()
        .map(|group| GroupView {
            slug: group.slug(),
            name: group.name(),
            rows: craft::processing(group)
                .map(|recipe| ProcessRow {
                    item: OverviewRow {
                        note: format!("{} · {}", reagents_note(recipe, &known), recipe.made_by()),
                        ..head(&known, recipe.product, picked)
                    },
                    cells: latest
                        .iter()
                        .map(|l| {
                            let c = costing(recipe, &l.prices, &vendor);
                            Some(Figure {
                                sub: format!("buying {}", signed_text(c.buying?)),
                                ..Figure::signed(c.own?)
                            })
                        })
                        .collect(),
                })
                // Only recipes priced in some house: most of a quiet house's aren't.
                .filter(|row| row.cells.iter().any(Option::is_some))
                .collect(),
        })
        .filter(|g| !g.rows.is_empty())
        .collect();
    let hint = Hint {
        read: "Whether turning a material into another pays: what the result sells for against \
               selling the materials as they are, per craft. Under it, the profit buying the \
               materials instead."
            .to_owned(),
        method: format!(
            "Materials and results at their typical price now (the median of what's on sale), \
             each sale less the auction house's {}% cut; reagents vendors sell (salt, vials) \
             at the vendor's price. Recipes are Battle.net's.",
            craft::CUT_PERCENT
        ),
        doc: Some((docs::CRAFTING, "how a craft's profit is worked out")),
    };
    Ok(SectionPage::new(
        nav,
        Section::Processing,
        picked,
        (fresh(&latest, now), hint),
        Body::Processing(shown, groups),
    ))
}

// ---- materials ----

pub(super) async fn material_page(
    State(state): State<AppState>,
    nav: Nav,
    Path(slug): Path<String>,
    Query(query): Query<ScopeQuery>,
) -> Result<SectionPage> {
    let material = Material::parse(&slug).ok_or(AppError::NotFound)?;
    let now = db::now();
    let since = now - PRICE_DAYS * auctions::DAY;
    let (region, scope) = query.picked(state.default_region);
    let shown = houses(region, scope);
    let db = &state.db;
    let mut found = db::trade_goods(db, material.subclass()).await?;
    // Only what's on sale now: the item data knows every cloth ever made.
    let ids: Vec<u32> = found.iter().map(|f| f.id).collect();
    let latest = latest(db, &shown, &ids, since).await?;
    found.retain(|f| latest.iter().any(|l| l.prices.contains_key(&f.id)));
    let ids: Vec<u32> = found.iter().map(|f| f.id).collect();
    let prices: Vec<HousePrices> =
        each_house(&shown, |house| house_series(db, house, &ids, since)).await?;
    let regions = region_prices(
        &found,
        &prices,
        (since, now),
        &Lead::filtered(region, scope),
        |item, region| Opens::Scope(region, scope).href(item),
    );
    let hint = Hint {
        read: format!(
            "Every {} item on sale now in {}, lowest level first: its typical price per unit \
             (the median of what's on sale), how it moved over the last {PRICE_DAYS} days, its \
             lowest and highest, and about how many sell a day.",
            material.name().to_lowercase(),
            scope.houses()
        ),
        method: "Items are the item data's trade goods of this kind, so one shows up once its \
                 details have been looked up. Sold means gone between hourly dumps while it \
                 still had hours left, so bought or cancelled."
            .to_owned(),
        doc: Some((docs::SALES, "how sales are estimated")),
    };
    Ok(SectionPage::new(
        nav,
        Section::Material(material),
        (region, scope),
        (fresh(&latest, now), hint),
        Body::Material(regions),
    ))
}
