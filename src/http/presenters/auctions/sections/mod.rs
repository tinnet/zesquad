//! The auction pages beside the overview: cooldown crafts, processing materials, and each kind
//! of material's prices. Each shows one house at a time, the one picked last: a character
//! trades in one house, so comparing houses is left to switching between them.

pub mod cooldowns;
pub mod materials;
pub mod potions;
pub mod processing;
pub mod waylaid;

use std::collections::HashMap;

use laravel::url;
use serde::Serialize;
use zesquad_core::Region;
use zesquad_core::auctions::{self, House, Scope};
use zesquad_core::crafting::{Recipe, Source};
use zesquad_core::items::Material;

use super::prices::{PriceCell, spark};
use super::{
    Choice, Coins, Fields, Figure, Filter, Hint, Known, Opens, OverviewRow, PRICE_DAYS, Px,
    item_row, overview_region, scope_fields,
};
use crate::http::handlers::auctions as pages;
use crate::links;
use crate::models::Item;
use materials::MaterialSection;
use potions::BrewView;
use processing::GroupView;
use waylaid::Crates;

/// One of the auction pages, for the links between them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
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

    /// Its link, with these fields in its query.
    pub fn href(self, mut fields: Fields) -> String {
        links::to(match self {
            Self::Overview => url::route(pages::index, fields),
            Self::Cooldowns => url::route(pages::cooldowns::index, fields),
            Self::Processing => url::route(pages::processing::index, fields),
            Self::Potions => url::route(pages::potions::index, fields),
            Self::Waylaid => url::route(pages::waylaid::index, fields),
            Self::Material(m) => {
                fields.push(("material", m.slug().to_owned()));
                url::route(pages::materials::show, fields)
            }
        })
    }
}

/// The links between the auction pages, `on` picked, each keeping the region and houses.
pub fn sections(on: Section, region: Region, scope: Scope) -> Vec<Filter> {
    let choice = |s: Section| Choice {
        label: s.label().to_owned(),
        href: s.href(scope_fields(region, scope)),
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

/// The scope that holds `house` alone, for links.
pub fn only(house: House) -> Scope {
    Scope {
        faction: Some(house.faction),
        pool: Some(house.pool),
    }
}

#[laravel::query]
pub struct ScopeQuery {
    region: Option<String>,
    faction: Option<String>,
    ruleset: Option<String>,
    /// How a material page and the Waylaid one sort (see [`materials`] and [`waylaid`]); others ignore it.
    sort: Option<String>,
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

/// The house a page shows, and how it sorts.
pub struct Visit {
    pub house: House,
    picked: Picked,
    sort: Option<String>,
}

impl Visit {
    /// The house the link names (faction and ruleset), else the one this browser picked last
    /// (`remembered`) if it's among those asked for, else the first of those. In `default`
    /// when neither says a region.
    pub fn new(
        query: ScopeQuery,
        remembered: Option<House>,
        default: Region,
    ) -> laravel::Result<Self> {
        let region = match (&query.region, remembered) {
            (None, Some(h)) => h.region,
            (asked, _) => overview_region(asked.as_deref(), default),
        };
        let scope = Scope::parse(query.faction.as_deref(), query.ruleset.as_deref());
        let mut asked = auctions::followed().filter(|h| h.region == region && scope.contains(*h));
        let remembered = remembered.filter(|h| h.region == region && scope.contains(*h));
        let named = (scope.faction.is_some() && scope.pool.is_some())
            .then(|| asked.next())
            .flatten();
        let (house, picked) = match (named, remembered) {
            (Some(house), _) => (house, Picked::Now),
            (None, Some(house)) => (house, Picked::Before),
            (None, None) => {
                let first = asked
                    .next()
                    .or_else(|| auctions::followed().find(|h| h.region == region))
                    .ok_or_else(|| laravel::Error::msg("no house is followed in the region"))?;
                (first, Picked::Never)
            }
        };

        Ok(Self {
            house,
            picked,
            sort: query.sort,
        })
    }

    /// Whether the link picked the house: remember it.
    pub fn picked_now(&self) -> bool {
        self.picked == Picked::Now
    }
}

/// Switching house: the region, then its houses. The links keep the page's `sort`, when it
/// isn't the default.
fn house_choices(on: Section, house: House, sort: Option<&str>) -> Vec<Filter> {
    let regions = auctions::REGIONS
        .into_iter()
        .map(|region| Choice {
            label: region.name().to_owned(),
            href: on.href(sorted(vec![("region", region.as_str().to_owned())], sort)),
            on: region == house.region,
        })
        .collect();
    let houses = auctions::followed()
        .filter(|h| h.region == house.region)
        .map(|h| Choice {
            label: h.label(),
            href: on.href(sorted(scope_fields(h.region, only(h)), sort)),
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

/// `fields` with the page's `sort`, when it isn't the default.
fn sorted(mut fields: Fields, sort: Option<&str>) -> Fields {
    fields.extend(sort.map(|sort| ("sort", sort.to_owned())));

    fields
}

#[derive(Serialize)]
pub struct SectionPage {
    #[serde(skip)]
    on: Section,
    #[serde(skip)]
    house: House,
    title: &'static str,
    house_label: String,
    region: &'static str,
    /// What a link to it previews as: `Cooldowns: Alliance PvE, Europe`, and the line under it.
    preview_title: String,
    description: String,
    /// The price lines' width and height.
    spark: (Px, Px),
    /// Asks the visitor to pick their house, until they have.
    ask: bool,
    /// The links to the other auction pages.
    sections: Vec<Filter>,
    /// Region and house, and how to sort where the page can.
    filters: Vec<Filter>,
    /// The search's hidden fields, so the overview it leads back to keeps the house.
    keep: Fields,
    /// When the house's latest snapshot was taken; empty without one.
    fresh: String,
    hint: Hint,
    /// Said instead of the page's tables when it has none, and why.
    empty: Option<String>,
    /// Said above them when some may be missing.
    pending: Option<String>,
    #[serde(flatten)]
    body: Body,
}

/// The page's tables.
#[derive(Serialize)]
#[serde(tag = "kind", content = "tables", rename_all = "snake_case")]
enum Body {
    Cooldowns(Vec<CraftRow>),
    Processing(Vec<GroupView>),
    Potions(Vec<BrewView>),
    Material(Vec<MaterialSection>),
    Waylaid(Crates),
}

impl SectionPage {
    /// The preview's line under its title.
    fn description(on: Section, house: &str) -> String {
        match on {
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

    fn new(on: Section, visit: &Visit, (fresh, hint): (String, Hint), body: Body) -> Self {
        let house = visit.house;
        let scope = only(house);
        let place = format!("{}, {}", house.label(), house.region.name());

        Self {
            on,
            house,
            title: on.label(),
            house_label: house.label(),
            region: house.region.name(),
            preview_title: format!("{}: {place}", on.label()),
            description: Self::description(on, &place),
            spark: spark(),
            ask: visit.picked == Picked::Never,
            sections: sections(on, house.region, scope),
            filters: house_choices(on, house, None),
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
            Body::Waylaid(crates) => crates
                .rows
                .iter()
                .all(|r| r.bundle.is_none() && r.empty.is_none()),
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

/// What vendors charge for `recipes`' reagents that vendors sell. One whose details were never
/// looked up, as it's never listed (Salt), is queued to be, so it's priced from the next round.
async fn vendor_prices<'a>(
    recipes: impl IntoIterator<Item = &'a Recipe>,
) -> laravel::Result<HashMap<u32, u64>> {
    let mut ids: Vec<u32> = recipes
        .into_iter()
        .flat_map(|r| r.reagents)
        .filter(|g| g.source == Source::Vendor)
        .map(|g| g.item)
        .collect();
    ids.sort_unstable();
    ids.dedup();
    let items = Item::find_many(&ids).await?;
    let prices: HashMap<u32, u64> = items
        .iter()
        .filter_map(|item| Some((item.id, item.buy_price()?)))
        .collect();
    ids.retain(|id| !prices.contains_key(id));
    if !ids.is_empty() {
        Item::want(ids).await?;
    }
    Ok(prices)
}

/// A recipe's product as a row's head, opening on `house`, with `note` under it: named after
/// the recipe while the item's own name isn't known (`Mooncloth`, not `Item 14342`).
fn recipe_head(known: &Known, recipe: &Recipe, house: House, note: String) -> OverviewRow {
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

/// A craft's row on the Cooldowns and Alchemy pages.
#[derive(Serialize)]
struct CraftRow {
    /// The product, with its recipe (and cooldown) under it.
    item: OverviewRow,
    cost: Option<Coins>,
    /// The product's price now and over the last days.
    sells: Option<PriceCell>,
    own: Option<Figure>,
    buying: Option<Figure>,
}
