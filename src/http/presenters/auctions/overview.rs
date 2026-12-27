//! The auction house page: the market overview or a search's results, and how collecting is
//! going.

use laravel::task;
use laravel::time::Timestamp;
use serde::Serialize;
use zesquad_core::auctions::{self, House, Scope};
use zesquad_core::{Region, crafting, items, market};

use super::prices::{Lead, PriceSearch, price_search};
use super::sections::{Section, only, sections};
use super::{
    Coins, Figure, Filter, Hint, Known, Opens, OverviewRow, docs, freshness, item_row,
    overview_href, overview_region, reagents_note, scope_fields, scope_filters, scope_query,
};
use crate::http::presenters::ago;
use crate::links::urlencode;
use crate::models::{AuctionHouse, AuctionSnapshot, Item, ItemCounts, KnownItem};
use crate::services::rankings::{self, Ranked};

#[derive(Serialize)]
pub struct AuctionsPage {
    enabled: bool,
    /// What was searched for and found; `None` shows the overview.
    results: Option<PriceSearch>,
    /// The market overview, when nothing was searched.
    overview: Option<Overview>,
    houses: Vec<HouseView>,
    /// Houses whose last check failed, said even with the collecting details folded away.
    failing: usize,
    items: ItemCounts,
    /// The overview's filters, sent with a search so its way back keeps them.
    keep: Vec<(&'static str, String)>,
}

/// A followed house and how collecting its prices is going.
#[derive(Serialize)]
struct HouseView {
    region: &'static str,
    id: u32,
    label: String,
    checked: Option<String>,
    error: Option<String>,
    snapshots: u64,
    since: Option<String>,
    last_items: u64,
}

#[laravel::query]
pub struct AuctionsQuery {
    q: Option<String>,
    /// The overview's region; the default region when missing or unknown.
    region: Option<String>,
    /// The overview's faction and ruleset (see [`Scope::parse`]); all when missing.
    faction: Option<String>,
    ruleset: Option<String>,
    /// The overview list to show all its rows of (an [`OverviewList`]'s key).
    more: Option<String>,
}

impl AuctionsPage {
    /// What was searched for or, without a search, the overview: of the region asked for, else
    /// `default`. `remembered` is the house the visitor picked last.
    pub async fn load(
        query: AuctionsQuery,
        (default, remembered): (Region, Option<House>),
        enabled: bool,
    ) -> laravel::Result<Self> {
        let now = laravel::now().timestamp().as_second();
        let region = overview_region(query.region.as_deref(), default);
        let scope = Scope::parse(query.faction.as_deref(), query.ruleset.as_deref());
        let (mut results, mut market) = (None, None);
        if let Some(search) = query.q.as_deref().and_then(items::search) {
            results = Some(search_overview(search, (region, scope), now).await?);
        } else {
            let house = (remembered, query.more.as_deref());
            market = Some(overview((region, scope), house, now).await?);
        }
        let (houses, items) = task::try_join!(HouseView::all(now), Item::counts())?;

        Ok(Self {
            enabled,
            results,
            overview: market,
            failing: houses.iter().filter(|h| h.error.is_some()).count(),
            houses,
            items,
            keep: scope_fields(region, scope),
        })
    }
}

impl HouseView {
    /// Every followed house's.
    async fn all(now: i64) -> laravel::Result<Vec<Self>> {
        let houses = AuctionHouse::query()
            .with(AuctionHouse::last_snapshot)
            .with_count(AuctionHouse::snapshots)
            .with_min(AuctionHouse::snapshots, AuctionSnapshot::taken_at);
        let since = |at: Timestamp| ago(now - at.as_second());

        Ok(AuctionHouse::followed(houses)
            .await?
            .into_iter()
            .map(|(house, row)| Self {
                region: house.region.name(),
                id: house.id,
                label: house.label(),
                checked: row.checked_at.map(since),
                snapshots: row.snapshots.count(),
                since: row.snapshots.min(AuctionSnapshot::taken_at).map(since),
                last_items: row
                    .last_snapshot
                    .as_ref()
                    .map_or(0, |last| last.items_count),
                error: row.error,
            })
            .collect())
    }
}

/// A search from the overview, led by the houses it's filtered to.
async fn search_overview(
    query: String,
    (region, scope): (Region, Scope),
    now: i64,
) -> laravel::Result<PriceSearch> {
    let href = |q: &str| {
        let scope = scope_query(region, scope);
        format!("/auctions?q={}&{scope}", urlencode(q))
    };

    price_search(
        (query, Lead::filtered(region, scope)),
        (overview_href(region, scope), href),
        now,
    )
    .await
}

/// What's going on in some of a region's houses, when nothing was searched.
#[derive(Serialize)]
struct Overview {
    /// Links to the other auction pages.
    sections: Vec<Filter>,
    /// Region, faction and ruleset, each a row of choices.
    filters: Vec<Filter>,
    /// How fresh it is: when the latest snapshot of its houses was taken, and the days
    /// rising and falling compare; empty before any snapshot.
    fresh: String,
    /// Rising and falling, side by side under the hint they share.
    moves: Moves,
    /// The other lists, each with its own hint.
    lists: Vec<OverviewList>,
}

/// The overview's rising and falling lists, read the same way: one hint for both.
#[derive(Serialize)]
struct Moves {
    hint: Hint,
    lists: [OverviewList; 2],
}

#[derive(Serialize)]
struct OverviewList {
    /// Names it in links (`?more=rising`) and its section's id (`list-rising`).
    key: &'static str,
    title: &'static str,
    /// Under the title; empty when a shared one says it (see [`Moves`]).
    hint: Hint,
    /// Said when the list is empty.
    empty: &'static str,
    /// The figure columns' headers.
    heads: Vec<&'static str>,
    rows: Vec<OverviewRow>,
    /// The link to more of its rows, or back to fewer; `None` when it has no more.
    toggle: Option<Toggle>,
    /// The auction page that says more, and what its link says.
    page: Option<(String, String)>,
}

/// A link that shows more of a list or fewer again: `href` reloads the overview at the list,
/// `get` is what htmx fetches to swap just the list in.
#[derive(Serialize)]
struct Toggle {
    label: String,
    href: String,
    get: String,
}

/// Rows an overview list shows until more are asked for; [`rankings::ROWS`] are kept.
const LIST_ROWS: usize = 8;

impl OverviewList {
    /// Cuts the list to [`LIST_ROWS`] unless `more` names it, with the link to the other way.
    fn fold(&mut self, (region, scope): (Region, Scope), more: Option<&str>) {
        let n = self.rows.len();
        if n <= LIST_ROWS {
            return;
        }
        let overview = overview_href(region, scope);
        let anchor = format!("#list-{}", self.key);
        self.toggle = Some(if more == Some(self.key) {
            Toggle {
                label: format!("Show the top {LIST_ROWS}"),
                href: format!("{overview}{anchor}"),
                get: overview,
            }
        } else {
            self.rows.truncate(LIST_ROWS);
            let get = format!("{overview}&more={}", self.key);
            Toggle {
                // A full list may have been cut where it's kept.
                label: if n < rankings::ROWS {
                    format!("Show all {n}")
                } else {
                    format!("Show the top {n}")
                },
                href: format!("{get}{anchor}"),
                get,
            }
        });
    }
}

/// The overview of `region`'s houses in `scope`, with the items' names; the list `more`
/// names shows all its rows kept.
async fn overview(
    (region, scope): (Region, Scope),
    (remembered, more): (Option<House>, Option<&str>),
    now: i64,
) -> laravel::Result<Overview> {
    let ranked = rankings::load(region, scope).await?;
    let known = KnownItem::by_id(&ranked.items()).await?;
    let latest = AuctionHouse::followed(AuctionHouse::query().with(AuctionHouse::latest_snapshot))
        .await?
        .iter()
        .filter(|(house, _)| house.region == region && scope.contains(*house))
        .filter_map(|(_, row)| row.latest_at())
        .max();
    let mut lists_for = remembered.filter(|h| h.region == region && scope.contains(*h));
    let picked = lists_for.is_some();
    lists_for = lists_for
        .or_else(|| auctions::followed().find(|h| h.region == region && scope.contains(*h)));
    let (mut moves, mut lists) = overview_lists(&ranked, (region, scope), &known);
    lists.extend(lists_for.map(|h| crafts_list(&ranked, (h, picked), &known)));
    for l in moves.lists.iter_mut().chain(&mut lists) {
        l.fold((region, scope), more);
    }
    Ok(Overview {
        sections: sections(Section::Overview, region, scope),
        filters: scope_filters("/auctions", region, scope),
        fresh: freshness(latest, ranked.last_day, now),
        moves,
        lists,
    })
}

/// The overview's gaps hint, with [`market::MIN_AUCTIONS`] and [`market::MIN_SOLD`].
fn gaps_hint() -> Hint {
    Hint {
        read: "The same item now on both factions' houses of a ruleset, whatever the faction \
               filter, and the side where it's cheaper. A neutral auction house can carry it \
               across."
            .to_owned(),
        method: format!(
            "Biggest first by the difference times the units on sale. Only items with {} \
             auctions up and {} sold a day on each side.",
            market::MIN_AUCTIONS,
            market::MIN_SOLD,
        ),
        doc: Some((docs::PRICES, "how the overview's lists are made")),
    }
}

fn overview_lists(
    r: &Ranked,
    (region, scope): (Region, Scope),
    known: &Known,
) -> (Moves, Vec<OverviewList>) {
    let on = |house: usize| Opens::House(r.houses[house]);
    let move_row = |m: &market::Move| {
        let way = if m.now > m.before { "up" } else { "down" };
        item_row(
            known,
            m.item,
            on(m.house),
            r.house(m.house),
            vec![
                Figure::money(m.before),
                Figure::money(m.now),
                Figure {
                    was: Some(Coins::of(m.before)),
                    ..Figure::text(market::change(m.before, m.now), way)
                },
            ],
        )
    };
    let moves_hint = Hint {
        read: "The typical price over a whole day against the day before, biggest first by \
               the money involved."
            .to_owned(),
        method: format!(
            "The money involved is the change times the units on sale. Only items with {} \
             units in {} auctions up and {} sold on both days. A rise to {big} times the price \
             or more reads ×{big} and up rather than a percentage.",
            market::MIN_UNITS,
            market::MIN_AUCTIONS,
            market::MIN_SOLD,
            big = market::BIG_RISE,
        ),
        doc: Some((docs::PRICES, "how the overview's lists are made")),
    };
    let no_days = "Nothing yet: this needs two whole days of prices.";
    let moves = Moves {
        hint: moves_hint,
        lists: [
            ("rising", "Rising", &r.rising),
            ("falling", "Falling", &r.falling),
        ]
        .map(|(key, title, moves)| OverviewList {
            key,
            title,
            hint: Hint::none(),
            empty: no_days,
            heads: vec!["Day before", "Last day", "Change"],
            rows: moves.iter().map(move_row).collect(),
            toggle: None,
            page: None,
        }),
    };
    let lists = vec![
        gaps_list(r, (region, scope), known),
        vendor_list(r, known),
        OverviewList {
            key: "biggest",
            title: "Biggest markets",
            hint: Hint::read(format!(
                "What's on sale now in {}, by its worth at the median price. Only items with \
                 {} auctions up.",
                scope.houses(),
                market::MIN_AUCTIONS,
            )),
            empty: "No prices yet.",
            heads: vec!["Units", "Worth"],
            rows: r
                .biggest
                .iter()
                .map(|m| {
                    let worth = Figure::coins(Coins::brief(m.value), "");
                    let units = Figure::text(m.quantity.to_string(), "");
                    let opens = Opens::Scope(region, scope);
                    item_row(
                        known,
                        m.item,
                        opens,
                        (String::new(), ""),
                        vec![units, worth],
                    )
                })
                .collect(),
            toggle: None,
            page: None,
        },
        sold_list(r, (region, scope), known),
    ];
    (moves, lists)
}

/// The overview's list of listings under the vendor price.
fn vendor_list(r: &Ranked, known: &Known) -> OverviewList {
    OverviewList {
        key: "vendor",
        title: "Under the vendor price",
        hint: Hint::read(
            "Listings in the latest snapshot that cost less than a vendor pays for them.",
        ),
        empty: "Nothing is listed below what a vendor pays right now.",
        heads: vec!["Cheapest", "Vendor pays", "Profit"],
        rows: r
            .bargains
            .iter()
            .map(|b| {
                let profit = Figure::coins(Coins::of(b.profit()), "up");
                let figures = vec![Figure::money(b.price), Figure::money(b.vendor), profit];
                let on = Opens::House(r.houses[b.house]);
                item_row(known, b.item, on, r.house(b.house), figures)
            })
            .collect(),
        toggle: None,
        page: None,
    }
}

/// The overview's list of faction gaps.
fn gaps_list(r: &Ranked, (region, scope): (Region, Scope), known: &Known) -> OverviewList {
    OverviewList {
        key: "gaps",
        title: "Faction gaps",
        hint: gaps_hint(),
        empty: "No item is on sale on both sides with enough auctions and sales.",
        heads: vec!["Alliance", "Horde", "Cheaper"],
        rows: r
            .gaps
            .iter()
            .map(|g| {
                let (side, class) = if g.horde < g.alliance {
                    ("Horde", "faction-horde")
                } else {
                    ("Alliance", "faction-alliance")
                };
                let dear = g.alliance.max(g.horde);
                let cheap = g.alliance.min(g.horde);
                // Brief, so three columns fit beside the name on a phone.
                let figures = vec![
                    Figure::coins(Coins::brief(g.alliance), ""),
                    Figure::coins(Coins::brief(g.horde), ""),
                    Figure {
                        sub: format!("by {}", market::cheaper(dear, cheap)),
                        ..Figure::text(side.to_owned(), class)
                    },
                ];
                // Both factions' houses of the ruleset: the item page opens on the one
                // with the most on sale, of the faction filtered by if any.
                let pool = rankings::POOLS[g.pool];
                let gap_scope = Scope {
                    pool: Some(pool),
                    ..scope
                };
                item_row(
                    known,
                    g.item,
                    Opens::Scope(region, gap_scope),
                    (format!("{} houses", pool.name()), ""),
                    figures,
                )
            })
            .collect(),
        toggle: None,
        page: None,
    }
}

/// The overview's list of what sold most.
fn sold_list(r: &Ranked, (region, scope): (Region, Scope), known: &Known) -> OverviewList {
    OverviewList {
        key: "sold",
        title: "Most sold",
        hint: Hint {
            read: format!(
                "What sold for the most over the last 24 hours in {}, per day. An estimate: \
                 Battle.net doesn't say what sold.",
                scope.houses()
            ),
            method: "Units in all of them together (an item's page counts one house, over a \
                     week), worth the typical price now or what they asked, whichever is less. \
                     Sold means gone from one hourly dump to the next while it still had hours \
                     left, so bought or cancelled (gear relisted counts again); ones bought \
                     within the hour aren't seen."
                .to_owned(),
            doc: Some((docs::SALES, "how sales are estimated")),
        },
        empty: "Nothing yet: this needs a few hours of hourly dumps to compare.",
        heads: vec!["Units a day", "Worth a day"],
        rows: r
            .sold
            .iter()
            .map(|s| {
                let worth = Figure::coins(Coins::brief(s.value), "");
                let units = Figure::text(s.units.to_string(), "");
                let opens = Opens::Scope(region, scope);
                item_row(
                    known,
                    s.item,
                    opens,
                    (String::new(), ""),
                    vec![units, worth],
                )
            })
            .collect(),
        toggle: None,
        page: None,
    }
}

/// The overview's list of what cooldown crafts make in `house`, which the visitor `picked`
/// on an auction page (else it's the first in the overview's houses).
fn crafts_list(r: &Ranked, (house, picked): (House, bool), known: &Known) -> OverviewList {
    let which = if picked {
        "the house you picked last"
    } else {
        "the first of these houses until you pick one on the Cooldowns page"
    };
    OverviewList {
        key: "crafts",
        title: "Cooldown crafts",
        hint: Hint {
            read: format!(
                "Crafts that can only be made every day or few, in {}: {which}.",
                house.label()
            ),
            method: format!(
                "The reagents bought from the cheapest listings up, against the result sold \
                 at its cheapest listing, less the auction house's {}% cut.",
                crafting::CUT_PERCENT
            ),
            doc: Some((docs::CRAFTING, "how a craft's profit is worked out")),
        },
        empty: "This house doesn't have these crafts' reagents and results on sale.",
        heads: vec!["Reagents", "Sells for", "Profit"],
        rows: r
            .crafts
            .iter()
            .filter(|m| r.houses[m.house] == house)
            .map(|m| {
                // Brief, so three columns of gold fit beside the name and reagents.
                let figures = vec![
                    Figure::coins(Coins::brief(m.cost), ""),
                    Figure::coins(Coins::brief(m.price), ""),
                    Figure::signed(m.profit()),
                ];
                OverviewRow {
                    note: crafting::recipe_for(m.craft)
                        .map_or_else(String::new, |recipe| reagents_note(recipe, known)),
                    ..item_row(
                        known,
                        m.craft,
                        Opens::House(house),
                        (String::new(), ""),
                        figures,
                    )
                }
            })
            .collect(),
        toggle: None,
        page: Some((
            format!(
                "{}?{}",
                Section::Cooldowns.path(),
                scope_query(house.region, only(house))
            ),
            "What each makes a day, on the Cooldowns page".to_owned(),
        )),
    }
}
