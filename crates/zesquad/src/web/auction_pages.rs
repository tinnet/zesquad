//! The auction pages beside the overview: cooldown crafts, processing materials, and each kind
//! of material's prices. Each shows one house at a time, the one picked last: a character
//! trades in one house, so comparing houses is left to switching between them.

use std::collections::HashMap;

use askama::Template;
use askama_web::WebTemplate;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use sqlx::SqlitePool;
use zesquad_core::Region;
use zesquad_core::auctions::{self, House, ItemPrices, Money, Scope};
use zesquad_core::crafting::{self as craft, Brew, Cooldown, Group, Recipe};
use zesquad_core::items::{self, Material, Origin};
use zesquad_core::theme::Theme;
use zesquad_core::waylaid;

use super::{
    AppError, AppState, Choice, Figure, Filter, Hint, Lead, Nav, Opens, OverviewRow, PRICE_DAYS,
    PriceCell, RegionPrices, Result, docs, freshness, house_series, item_row, overview_region,
    reagents_note, region_prices, scope_fields, scope_query, sells_cell,
};
use crate::db;

/// One of the auction pages, for the links between them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Section {
    Overview,
    Cooldowns,
    Processing,
    Potions,
    Waylaid,
    Material(Material),
}

impl Section {
    fn label(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Cooldowns => "Cooldowns",
            Self::Processing => "Processing",
            Self::Potions => "Potions",
            Self::Waylaid => "Waylaid crates",
            Self::Material(m) => m.name(),
        }
    }

    pub(super) fn path(self) -> String {
        match self {
            Self::Overview => "/auctions".to_owned(),
            Self::Cooldowns => "/auctions/cooldowns".to_owned(),
            Self::Processing => "/auctions/processing".to_owned(),
            Self::Potions => "/auctions/potions".to_owned(),
            Self::Waylaid => "/auctions/waylaid".to_owned(),
            Self::Material(m) => format!("/auctions/materials/{}", m.slug()),
        }
    }
}

/// The links between the auction pages, `on` picked, each keeping the region and houses.
pub(super) fn sections(on: Section, region: Region, scope: Scope) -> Vec<Filter> {
    let choice = |s: Section| Choice {
        label: s.label().into(),
        href: format!("{}?{}", s.path(), scope_query(region, scope)),
        on: s == on,
    };
    vec![
        Filter {
            label: "Pages",
            choices: [
                Section::Overview,
                Section::Cooldowns,
                Section::Processing,
                Section::Potions,
                Section::Waylaid,
            ]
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
    /// How a material page sorts (see [`Sort`]); others ignore it.
    sort: Option<String>,
}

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

/// The cookie that remembers the house picked last: `eu-113`.
const HOUSE_COOKIE: &str = "zesquad_house";

/// The scope that holds `house` alone, for links.
pub(super) fn only(house: House) -> Scope {
    Scope {
        faction: Some(house.faction),
        pool: Some(house.pool),
    }
}

/// How the house shown was picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Picked {
    /// In the link: remember it.
    Now,
    /// Remembered from before.
    Before,
    /// Not yet: the region's first is shown, and the page asks.
    Never,
}

/// The house this browser picked last on an auction page, if it's still followed.
pub(super) fn remembered(headers: &HeaderMap) -> Option<House> {
    crate::auth::cookie(headers, HOUSE_COOKIE).and_then(|v| {
        let (region, id) = v.split_once('-')?;
        let (region, id) = (region.parse::<Region>().ok()?, id.parse::<u32>().ok()?);
        auctions::followed().find(|h| h.region == region && h.id == id)
    })
}

/// The house a page shows: the one the link names (faction and ruleset), else the one this
/// browser picked last if it's among those asked for, else the first of those.
fn pick_house(query: &ScopeQuery, headers: &HeaderMap, default: Region) -> (House, Picked) {
    let remembered = remembered(headers);
    let region = match (&query.region, remembered) {
        (None, Some(h)) => h.region,
        (asked, _) => overview_region(asked.as_deref(), default),
    };
    let scope = Scope::parse(query.faction.as_deref(), query.ruleset.as_deref());
    let mut asked = auctions::followed().filter(|h| h.region == region && scope.contains(*h));
    if scope.faction.is_some()
        && scope.pool.is_some()
        && let Some(house) = asked.next()
    {
        return (house, Picked::Now);
    }
    if let Some(house) = remembered.filter(|h| h.region == region && scope.contains(*h)) {
        return (house, Picked::Before);
    }
    let house = asked
        .next()
        .or_else(|| auctions::followed().find(|h| h.region == region))
        .unwrap_or_else(|| auctions::followed().next().expect("houses are followed"));
    (house, Picked::Never)
}

/// The page, with the cookie that remembers its house when the link picked it.
fn respond(page: SectionPage, picked: Picked, headers: &HeaderMap) -> Response {
    if picked != Picked::Now {
        return page.into_response();
    }
    let cookie = format!(
        "{HOUSE_COOKIE}={}-{}; Path=/; Max-Age=31536000; SameSite=Lax{}",
        page.house.region.as_str(),
        page.house.id,
        crate::auth::secure(headers)
    );
    ([(header::SET_COOKIE, cookie)], page).into_response()
}

/// Switching house: the region, then its houses. `keep` is the rest of the query the links
/// keep (`&sort=price`).
fn house_choices(on: Section, house: House, keep: &str) -> Vec<Filter> {
    let path = on.path();
    let regions = auctions::REGIONS
        .into_iter()
        .map(|region| Choice {
            label: region.name().into(),
            href: format!("{path}?region={}{keep}", region.as_str()),
            on: region == house.region,
        })
        .collect();
    let houses = auctions::followed()
        .filter(|h| h.region == house.region)
        .map(|h| Choice {
            label: h.label().into(),
            href: format!("{path}?{}{keep}", scope_query(h.region, only(h))),
            on: h == house,
        })
        .collect();
    vec![
        Filter {
            label: "Region",
            choices: regions,
        },
        Filter {
            label: "House",
            choices: houses,
        },
    ]
}

#[derive(Template, WebTemplate)]
#[template(path = "auction_section.html")]
pub(super) struct SectionPage {
    nav: Nav,
    on: Section,
    house: House,
    /// Asks the visitor to pick their house, until they have.
    ask: bool,
    /// The links to the other auction pages.
    sections: Vec<Filter>,
    /// Region and house, and how to sort where the page can.
    filters: Vec<Filter>,
    /// The search's hidden fields, so the overview it leads back to keeps the house.
    keep: Vec<(&'static str, String)>,
    /// When the house's latest snapshot was taken; empty without one.
    fresh: String,
    hint: Hint,
    /// Said instead of the page's tables when it has none, and why.
    empty: Option<String>,
    /// Said above them when some may be missing.
    pending: Option<String>,
    body: Body,
}

pub(super) enum Body {
    Cooldowns(Vec<CraftRow>),
    Processing(Vec<GroupView>),
    Potions(Vec<BrewView>),
    Material(Vec<MaterialSection>),
    /// The crates and the table's headers, which sort it.
    Waylaid(Vec<CrateRow>, Vec<SortHead>),
}

/// Some of a material page's items, by where they come from.
pub(super) struct MaterialSection {
    name: &'static str,
    regions: Vec<RegionPrices>,
}

impl SectionPage {
    /// What a link to it previews as: `Cooldowns: Alliance PvE, Europe`.
    fn preview_title(&self) -> String {
        format!(
            "{}: {}, {}",
            self.on.label(),
            self.house.label(),
            self.house.region.name()
        )
    }

    /// The preview's line under its title.
    fn description(&self) -> String {
        let house = format!("{}, {}", self.house.label(), self.house.region.name());
        match self.on {
            Section::Overview => String::new(),
            Section::Cooldowns => format!(
                "What each cooldown craft makes in {house}, buying the reagents or using your \
                 own, and what that comes to a day."
            ),
            Section::Processing => format!(
                "Whether processing materials pays better than selling them as they are, in \
                 {house}."
            ),
            Section::Potions => format!(
                "What flasks, potions and elixirs cost to make in {house}, against what they \
                 sell for."
            ),
            Section::Waylaid => format!(
                "What a Merchant's Favor costs in {house}: each Waylaid crate, its cheapest \
                 bundle to fill it, and the price per Favor."
            ),
            Section::Material(m) => format!(
                "{}: what's on sale in {house}, its prices now and over the week, by where \
                 it comes from.",
                m.name()
            ),
        }
    }

    fn new(
        nav: Nav,
        (on, house, picked): (Section, House, Picked),
        (fresh, hint): (String, Hint),
        body: Body,
    ) -> Self {
        let scope = only(house);
        Self {
            nav,
            on,
            house,
            ask: picked == Picked::Never,
            sections: sections(on, house.region, scope),
            filters: house_choices(on, house, ""),
            keep: scope_fields(house.region, scope),
            fresh,
            hint,
            empty: None,
            pending: None,
            body,
        }
    }

    /// Whether there's nothing to show.
    fn is_empty(&self) -> bool {
        match &self.body {
            Body::Cooldowns(rows) => rows.iter().all(|r| r.cost.is_none() && r.sells.is_none()),
            Body::Processing(g) => g.is_empty(),
            Body::Potions(b) => b.is_empty(),
            Body::Material(sections) => sections
                .iter()
                .flat_map(|s| &s.regions)
                .all(|r| r.rows.is_empty()),
            Body::Waylaid(rows, _) => rows.iter().all(|r| r.bundle.is_none() && r.empty.is_none()),
        }
    }

    /// Says why it's empty: `none` for the house's label, or that the house has no snapshot
    /// lately unless it was `collected`.
    fn explain(mut self, collected: bool, none: impl FnOnce(&str) -> String) -> Self {
        if !self.is_empty() {
            return self;
        }
        let house = self.house.label();
        self.empty = Some(if collected {
            none(&house)
        } else {
            format!(
                "No prices from the {house} house in the last {PRICE_DAYS} days: it hasn't \
                 been collected lately."
            )
        });
        self
    }
}

/// Some items' prices in a house's latest snapshot of the last [`PRICE_DAYS`], by item, and
/// when it was taken; `None` when it has none that recent.
async fn latest(
    db: &SqlitePool,
    house: House,
    items: &[u32],
    since: i64,
) -> anyhow::Result<Option<(i64, HashMap<u32, ItemPrices>)>> {
    let now = db::items_now(db, house.region, house.id, items, since).await?;
    Ok(now.map(|(at, prices)| (at, prices.into_iter().map(|p| (p.item, p)).collect())))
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

/// A recipe's product as a row's head, opening on `house`, with `note` under it: named after
/// the recipe while the item's own name isn't known (`Mooncloth`, not `Item 14342`).
fn recipe_head(
    known: &HashMap<u32, db::FoundItem>,
    recipe: &Recipe,
    house: House,
    note: String,
) -> OverviewRow {
    let row = item_row(
        known,
        recipe.product,
        Opens::House(house),
        (String::new(), ""),
        Vec::new(),
    );
    OverviewRow {
        name: if known.contains_key(&recipe.product) {
            row.name.clone()
        } else {
            recipe.name.to_owned()
        },
        note,
        ..row
    }
}

/// A gain or loss, with what it comes to a day over a cooldown under it.
fn with_per_day(amount: i64, cooldown: Cooldown) -> Figure {
    let daily = cooldown.per_day(amount);
    Figure {
        sub_money: Some((
            if daily < 0 { "−" } else { "" },
            Money::brief(daily.unsigned_abs()),
            "a day",
        )),
        ..Figure::signed(amount)
    }
}

// ---- cooldowns ----

/// A craft's row on the Cooldowns and Alchemy pages.
pub(super) struct CraftRow {
    /// The product, with its recipe (and cooldown) under it.
    item: OverviewRow,
    cost: Option<Money>,
    /// What the product sells for now, and its typical price over the last days.
    sells: Option<PriceCell>,
    own: Option<Figure>,
    buying: Option<Figure>,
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

pub(super) async fn cooldowns_page(
    State(state): State<AppState>,
    nav: Nav,
    headers: HeaderMap,
    Query(query): Query<ScopeQuery>,
) -> Result<Response> {
    let now = db::now();
    let since = now - PRICE_DAYS * auctions::DAY;
    let (house, picked) = pick_house(&query, &headers, state.default_region);
    let recipes: Vec<(&Recipe, Cooldown)> = craft::cooldowns().collect();
    let ids = craft::items(recipes.iter().map(|(r, _)| *r));
    let products: Vec<u32> = recipes.iter().map(|(r, _)| r.product).collect();
    let db = &state.db;
    let (on_sale, series, known, vendor) = tokio::try_join!(
        db::on_sale(db, house.region, house.id, &ids, since),
        house_series(db, house, &products, since),
        known(db, &ids),
        vendor_prices(db, recipes.iter().map(|(r, _)| *r)),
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
                cost: c.cost.map(Money::from_copper),
                sells: sells_cell(
                    c.sells_for,
                    recipe.product,
                    &series.series,
                    &series.sold,
                    (since, now),
                ),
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
             cut. The line and the prices under it are the result's typical price over the last \
             {PRICE_DAYS} days. Using your own reagents counts what selling them at their \
             cheapest listing would have left after the cut: gathered isn't free. Cooldowns \
             are from wow.gg's guide to Forever.",
            craft::CUT_PERCENT
        ),
        doc: Some((docs::CRAFTING, "how a craft's profit is worked out")),
    };
    let page = SectionPage::new(
        nav,
        (Section::Cooldowns, house, picked),
        (freshness(at, None, now), hint),
        Body::Cooldowns(rows.into_iter().map(|(_, r)| r).collect()),
    )
    .explain(at.is_some(), |house| {
        format!("None of these crafts' reagents and results are on sale in the {house} house.")
    });
    Ok(respond(page, picked, &headers))
}

// ---- processing ----

pub(super) struct GroupView {
    slug: &'static str,
    name: &'static str,
    /// What pays one way or the other, best first.
    rows: Vec<ProcessRow>,
    /// What loses both ways, folded away.
    losing: Vec<ProcessRow>,
}

pub(super) struct ProcessRow {
    /// The product, with its recipe under it.
    item: OverviewRow,
    /// What a craft's results sell for, before the cut.
    sells: Money,
    /// What its materials cost to buy.
    cost: Money,
    /// Using your own materials instead of selling them.
    own: Figure,
    /// Buying the materials.
    buying: Figure,
}

pub(super) async fn processing_page(
    State(state): State<AppState>,
    nav: Nav,
    headers: HeaderMap,
    Query(query): Query<ScopeQuery>,
) -> Result<Response> {
    let now = db::now();
    let since = now - PRICE_DAYS * auctions::DAY;
    let (house, picked) = pick_house(&query, &headers, state.default_region);
    let ids = craft::items(Group::ALL.into_iter().flat_map(craft::processing));
    let db = &state.db;
    let (on_sale, known, vendor) = tokio::try_join!(
        db::on_sale(db, house.region, house.id, &ids, since),
        known(db, &ids),
        vendor_prices(db, Group::ALL.into_iter().flat_map(craft::processing)),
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
                        sells: Money::brief(c.sells_for?),
                        cost: Money::brief(c.cost?),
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
        nav,
        (Section::Processing, house, picked),
        (freshness(at, None, now), hint),
        Body::Processing(groups),
    )
    .explain(at.is_some(), |house| {
        format!("No recipe here has its materials and results on sale in the {house} house.")
    });
    Ok(respond(page, picked, &headers))
}

// ---- potions ----

/// One of the Potions page's sections.
pub(super) struct BrewView {
    slug: &'static str,
    name: &'static str,
    /// Most profitable to buy for first, then what can be made but not sold here, cheapest
    /// first.
    rows: Vec<CraftRow>,
    /// How many of its recipes have neither their reagents nor their result on sale.
    unpriced: usize,
}

pub(super) async fn potions_page(
    State(state): State<AppState>,
    nav: Nav,
    headers: HeaderMap,
    Query(query): Query<ScopeQuery>,
) -> Result<Response> {
    let now = db::now();
    let since = now - PRICE_DAYS * auctions::DAY;
    let (house, picked) = pick_house(&query, &headers, state.default_region);
    let recipes = || Brew::ALL.into_iter().flat_map(craft::brews);
    let ids = craft::items(recipes());
    let products: Vec<u32> = recipes().map(|r| r.product).collect();
    let db = &state.db;
    let (on_sale, series, known, vendor) = tokio::try_join!(
        db::on_sale(db, house.region, house.id, &ids, since),
        house_series(db, house, &products, since),
        known(db, &ids),
        vendor_prices(db, recipes()),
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
                    let sells = sells_cell(
                        c.sells_for,
                        recipe.product,
                        &series.series,
                        &series.sold,
                        (since, now),
                    );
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
                        cost: c.cost.map(Money::from_copper),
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
             the auction house's {}% cut. The line and the prices under it are the result's \
             typical price over the last {PRICE_DAYS} days. Recipes are Battle.net's, which \
             don't say the skill each needs. Forever's healing potions are First Aid's, and the \
             Discolored ones, which carry a debuff, Alchemy's.",
            craft::CUT_PERCENT
        ),
        doc: Some((docs::CRAFTING, "how a craft's profit is worked out")),
    };
    let page = SectionPage::new(
        nav,
        (Section::Potions, house, picked),
        (freshness(at, None, now), hint),
        Body::Potions(brews),
    )
    .explain(at.is_some(), |house| {
        format!("No potion's reagents or results are on sale in the {house} house.")
    });
    Ok(respond(page, picked, &headers))
}

// ---- materials ----

pub(super) async fn material_page(
    State(state): State<AppState>,
    nav: Nav,
    headers: HeaderMap,
    Path(slug): Path<String>,
    Query(query): Query<ScopeQuery>,
) -> Result<Response> {
    let material = Material::parse(&slug).ok_or(AppError::NotFound)?;
    let now = db::now();
    let since = now - PRICE_DAYS * auctions::DAY;
    let (house, picked) = pick_house(&query, &headers, state.default_region);
    let db = &state.db;
    let (mut found, counts) = tokio::try_join!(
        db::trade_goods(db, material.subclass()),
        db::item_counts(db)
    )?;
    // Only what's on sale now: the item data knows every cloth ever made.
    let ids: Vec<u32> = found.iter().map(|f| f.id).collect();
    let (at, prices) = latest(db, house, &ids, since).await?.unzip();
    let prices = prices.unwrap_or_default();
    found.retain(|f| prices.contains_key(&f.id));
    let sort = Sort::parse(query.sort.as_deref());
    if sort == Sort::Price {
        // Stable: equal prices keep their level order.
        found.sort_by_key(|f| std::cmp::Reverse(prices.get(&f.id).map(|p| p.median_price)));
    }
    let ids: Vec<u32> = found.iter().map(|f| f.id).collect();
    let series = house_series(db, house, &ids, since).await?;
    let sections = Origin::ALL
        .into_iter()
        .filter_map(|o| {
            let of: Vec<db::FoundItem> = found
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
        nav,
        (Section::Material(material), house, picked),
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
        label: label.into(),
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
    Ok(respond(page, picked, &headers))
}

// ---- Waylaid crates ----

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

/// A table header: its text wide and on a phone, and the link that sorts by it, if it does.
pub(super) struct SortHead {
    wide: &'static str,
    phone: &'static str,
    /// A figure's column, right-aligned.
    num: bool,
    href: Option<String>,
    /// The table is sorted by it.
    on: bool,
}

pub(super) struct CrateRow {
    /// The crate, with its level and bundles under it.
    item: OverviewRow,
    favor: Figure,
    /// The empty crate's cheapest listing.
    empty: Option<Money>,
    /// The cheapest bundle's cost, with what it is under it.
    bundle: Option<Figure>,
    /// A Favor's cost filling a crate you have, and buying the crate too.
    found: Option<Figure>,
    bought: Option<Figure>,
}

/// `20 Peacebloom`, or `Item 2447` while neither is known.
fn bundle_name(known: &HashMap<u32, db::FoundItem>, b: &waylaid::Bundle) -> String {
    let name = known.get(&b.item).map_or(b.name, |f| f.name.as_str());
    format!("{} {name}", b.count)
}

/// `c`'s row, `f` its pricing in `house`.
fn crate_row(
    c: &waylaid::Crate,
    f: &waylaid::Filling,
    known: &HashMap<u32, db::FoundItem>,
    house: House,
) -> CrateRow {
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
        let coins = Money::from_copper(copper.unsigned_abs());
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
        empty: f.empty.map(Money::from_copper),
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

pub(super) async fn waylaid_page(
    State(state): State<AppState>,
    nav: Nav,
    headers: HeaderMap,
    Query(query): Query<ScopeQuery>,
) -> Result<Response> {
    let now = db::now();
    let since = now - PRICE_DAYS * auctions::DAY;
    let (house, picked) = pick_house(&query, &headers, state.default_region);
    let ids = waylaid::items();
    let db = &state.db;
    let (on_sale, known) = tokio::try_join!(
        db::on_sale(db, house.region, house.id, &ids, since),
        known(db, &ids),
    )?;
    let (at, on_sale) = on_sale.unzip();
    let on_sale = on_sale.unwrap_or_default();
    let sort = CrateSort::parse(query.sort.as_deref());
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
        nav,
        (Section::Waylaid, house, picked),
        (freshness(at, None, now), hint),
        Body::Waylaid(rows.into_iter().map(|(_, _, r)| r).collect(), heads),
    )
    .explain(at.is_some(), |house| {
        format!("No Waylaid crates or their materials are on sale in the {house} house.")
    });
    page.filters = house_choices(page.on, house, sort.query());
    Ok(respond(page, picked, &headers))
}
