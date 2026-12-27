//! Items' prices in every house: what a search finds, and the tables a page shows of them.

use laravel::task;
use serde::Serialize;
use zesquad_core::auctions::{self, House, Scope};
use zesquad_core::sales::{self, Sales};
use zesquad_core::sparkline::sparkline;
use zesquad_core::{Region, items, pricing};

use super::{Coins, ICON_SIZE, PRICE_DAYS, Px, sold_a_day};
use crate::models::{AuctionSales, AuctionSnapshot, KnownItem, PricePoint};

/// Items found by name and their prices in every house followed, as the auctions page and an
/// item's page show them.
#[derive(Serialize)]
pub struct PriceSearch {
    /// What was searched for, tidied.
    query: String,
    /// More items matched than are shown.
    more: bool,
    regions: Vec<RegionPrices>,
    /// The price lines' width and height.
    spark: (Px, Px),
    /// The market overview, filtered as the search was made from it.
    back: String,
    /// With nothing found: a shorter search that finds something, and its link.
    shorter: Option<(String, String)>,
    /// Which houses lead each table and why, when a filter or a house picked them: `The
    /// Horde PvP house first, as you were looking at it.`
    led: Option<String>,
}

/// The houses a search's tables lead with: a region's first, its houses in a scope first
/// among them, and the sentence saying so.
pub struct Lead {
    region: Region,
    scope: Scope,
    why: Option<String>,
}

impl Lead {
    /// As the overview a search was made from is filtered.
    pub fn filtered(region: Region, scope: Scope) -> Self {
        let why = (scope.faction.is_some() || scope.pool.is_some()).then(|| {
            let houses = scope.houses();
            let mut first = houses.chars();
            let houses = first.next().map_or_else(String::new, |c| {
                c.to_uppercase().chain(first).collect::<String>()
            });
            format!("{houses} first, as the overview is filtered.")
        });
        Self { region, scope, why }
    }

    /// The house an item's page was on.
    pub fn house(house: House) -> Self {
        Self {
            region: house.region,
            scope: Scope {
                faction: Some(house.faction),
                pool: Some(house.pool),
            },
            why: Some(format!(
                "The {} house first, as you were looking at it.",
                house.label()
            )),
        }
    }
}

impl PriceSearch {
    /// Whether nothing was found.
    fn is_empty(&self) -> bool {
        self.regions.iter().all(|r| r.rows.is_empty())
    }

    /// Offers the first shorter search ([`items::shorter`]) that finds something, linked by
    /// `href`, when nothing was found.
    async fn offer_shorter(mut self, href: impl Fn(&str) -> String) -> laravel::Result<Self> {
        if !self.is_empty() {
            return Ok(self);
        }
        for shorter in items::shorter(&self.query) {
            let (found, _) = KnownItem::search(&shorter, 1).await?;
            if !found.is_empty() {
                let link = href(&shorter);
                self.shorter = Some((shorter, link));
                break;
            }
        }
        Ok(self)
    }
}

/// Items' prices in one region's houses: a row per item, a cell per house.
#[derive(Serialize)]
pub struct RegionPrices {
    #[serde(skip)]
    region: Region,
    /// The region's, for people.
    name: &'static str,
    houses: Vec<HouseHead>,
    pub rows: Vec<PriceRow>,
}

/// A house's column header.
#[derive(Serialize)]
struct HouseHead {
    label: String,
    faction: &'static str,
    /// Whether it leads (see [`Lead`]).
    lead: bool,
}

#[derive(Serialize)]
pub struct PriceRow {
    name: String,
    /// The item's page, on this region.
    link: String,
    /// For the `q-<quality>` class; empty when unknown.
    quality: String,
    /// Its icon's URL; the unknown item's when it has none.
    icon: String,
    /// What a vendor pays for one; `None` when it can't be sold or isn't known.
    vendor: Option<Coins>,
    cells: Vec<Option<PriceCell>>,
}

#[derive(Serialize)]
pub struct PriceCell {
    /// The latest snapshot's median.
    now: Coins,
    /// The lowest and highest median, when they differ.
    range: Option<(Coins, Coins)>,
    /// For the tooltip.
    summary: String,
    line: Option<PriceLine>,
    /// Units sold a day, estimated (`≈3`, `<1`); `None` until enough was compared.
    sold: Option<String>,
}

/// A price's line over the last days, and where its latest is.
#[derive(Serialize)]
struct PriceLine {
    path: String,
    last_x: Px,
    last_y: Px,
}

/// Search results shown at most.
const SEARCH_RESULTS: usize = 20;

/// The price lines' size in pixels, and how far their ends stay from the edges.
const SPARK_WIDTH: f64 = 96.0;
const SPARK_HEIGHT: f64 = 24.0;
const SPARK_PAD: f64 = 3.0;

/// Items whose names match `query`, and their prices over the last [`PRICE_DAYS`], led by
/// `lead`'s houses; `back` is the overview to lead back to, `href` links another search.
pub async fn price_search(
    (query, lead): (String, Lead),
    (back, href): (String, impl Fn(&str) -> String),
    now: i64,
) -> laravel::Result<PriceSearch> {
    let since = now - PRICE_DAYS * auctions::DAY;
    let (found, more) = KnownItem::search(&query, SEARCH_RESULTS).await?;
    let ids: Vec<u32> = found.iter().map(|f| f.id).collect();
    let prices = task::map(auctions::followed(), HOUSES_AT_ONCE, async |house| {
        HousePrices::of(house, &ids, since).await
    })
    .await?;
    PriceSearch {
        query,
        more,
        regions: region_prices(&found, &prices, (since, now), &lead, region_link),
        spark: spark(),
        back,
        shorter: None,
        led: lead.why,
    }
    .offer_shorter(href)
    .await
}

/// The `found` items' prices, a table per region with a cell per house, over `window`:
/// `lead`'s region first, and its houses first in their table.
pub fn region_prices(
    found: &[KnownItem],
    prices: &[HousePrices],
    window: (i64, i64),
    lead: &Lead,
    link: impl Fn(u32, Region) -> String,
) -> Vec<RegionPrices> {
    let leads = |h: &House| h.region == lead.region && lead.scope.contains(*h);
    let mut ordered: Vec<&HousePrices> = prices.iter().collect();
    // Stable: otherwise as followed.
    ordered.sort_by_key(|p| (p.house.region != lead.region, !leads(&p.house)));
    let mut regions: Vec<RegionPrices> = Vec::new();
    for HousePrices {
        house,
        series,
        sold,
    } in ordered
    {
        if regions.last().is_none_or(|r| r.region != house.region) {
            regions.push(RegionPrices {
                region: house.region,
                name: house.region.name(),
                houses: Vec::new(),
                rows: found
                    .iter()
                    .map(|f| PriceRow {
                        name: f.name.clone(),
                        link: link(f.id, house.region),
                        quality: items::quality_class(&f.quality),
                        icon: items::icon_url(f.icon, ICON_SIZE),
                        vendor: f.sell_price.map(Coins::of),
                        cells: Vec::new(),
                    })
                    .collect(),
            });
        }
        let Some(region) = regions.last_mut() else {
            continue;
        };
        region.houses.push(HouseHead {
            label: house.label(),
            faction: house.faction.slug(),
            lead: leads(house),
        });
        for (row, f) in region.rows.iter_mut().zip(found) {
            row.cells.push(price_cell(f.id, series, sold, window));
        }
    }
    regions
}

/// An item's page on `region`, as a search links it.
fn region_link(item: u32, region: Region) -> String {
    format!("/auctions/items/{item}?region={}", region.as_str())
}

/// How many houses a page queries at once, each with a few queries side by side: one after
/// another they'd add up to most of the page's time, all at once they'd leave no connections
/// for the sync's writes and other pages.
pub const HOUSES_AT_ONCE: usize = 4;

/// The price lines' width and height, for the views.
pub fn spark() -> (Px, Px) {
    (Px(SPARK_WIDTH), Px(SPARK_HEIGHT))
}

/// The prices and sales of some items in one house over the last days.
pub struct HousePrices {
    pub house: House,
    pub series: Vec<PricePoint>,
    pub sold: Sales,
}

impl HousePrices {
    pub async fn of(house: House, items: &[u32], since: i64) -> laravel::Result<Self> {
        if items.is_empty() {
            return Ok(Self {
                house,
                series: Vec::new(),
                sold: Sales::default(),
            });
        }
        let (series, sold) = task::try_join!(
            AuctionSnapshot::series(house, items, since),
            AuctionSales::of_items(house, items, since),
        )?;

        Ok(Self {
            house,
            series,
            sold,
        })
    }
}

/// An item's cell in one house: its prices from `series` and its sales from `sold`, over
/// `(since, now)`. `None` when it wasn't on sale.
pub fn price_cell(
    item: u32,
    series: &[PricePoint],
    sold: &Sales,
    (since, now): (i64, i64),
) -> Option<PriceCell> {
    let points: Vec<(i64, u64)> = series
        .iter()
        .filter(|p| p.item == item)
        .map(|p| (p.at, p.median))
        .collect();
    let per_day = sold_a_day(sold, item).map(sales::rate);
    let r = pricing::range(points.iter().map(|&(_, median)| median))?;
    let &(_, latest) = points.last()?;
    Some(PriceCell {
        now: Coins::of(latest),
        range: (r.min < r.max).then(|| (Coins::brief(r.min), Coins::brief(r.max))),
        summary: format!(
            "{PRICE_DAYS} days: average {}, lowest {}, highest {}, {} snapshots{}",
            auctions::money(r.avg),
            auctions::money(r.min),
            auctions::money(r.max),
            r.count,
            per_day
                .as_ref()
                .map_or_else(String::new, |n| format!(", about {n} sold a day")),
        ),
        // One point is a dot, not a line.
        line: (points.len() > 1)
            .then(|| sparkline(&points, since, now, SPARK_WIDTH, SPARK_HEIGHT, SPARK_PAD))
            .flatten()
            .map(|line| PriceLine {
                path: line.path,
                last_x: Px(line.last_x),
                last_y: Px(line.last_y),
            }),
        // `<1` is already a bound; an estimate of a number gets `≈`.
        sold: per_day.map(|n| {
            if n.starts_with('<') {
                n
            } else {
                format!("≈{n}")
            }
        }),
    })
}
