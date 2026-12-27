//! An item's page: its price in every house, how it moves and sells in one, what to list it at
//! and what crafting it costs.

use laravel::task;
use serde::Serialize;
use zesquad_core::auctions::{self, House, ItemPrices, Scope};
use zesquad_core::candles::{self, Candle, Resolution};
use zesquad_core::sales::{self, Listing, Sales};
use zesquad_core::time_of_day::{self, Zone};
use zesquad_core::{Region, items, market};

use super::card::item_card_path;
use super::charts::{HoursChart, ItemChart, hours_chart, item_chart};
use super::crafting::{Crafting, crafting};
use super::prices::{Lead, PriceSearch, price_search};
use super::selling::{Listed, selling};
use super::{Choice, Coins, Filter, PRICE_DAYS, overview_href, overview_region, sold_a_day};
use crate::http::presenters::ago;
use crate::links::urlencode;
use crate::models::{
    AuctionHistory, AuctionHours, AuctionHouse, AuctionListings, AuctionSnapshot, Item,
};
use crate::services::auctions::KEEP_DAYS;

#[derive(Serialize)]
pub struct ItemPage {
    head: ItemHead,
    /// What a link to the page previews as.
    preview: Preview,
    /// Region, house and resolution, each a row of choices.
    filters: Vec<Filter>,
    stats: Vec<Stat>,
    chart: Option<ItemChart>,
    /// What the chart covers, for people.
    span: &'static str,
    /// What to list it at, from what's on sale now and how it sells.
    selling: Listed,
    /// What crafting it costs, when its recipe is one priced.
    crafting: Option<Crafting>,
    /// Its hours of the day over the snapshots kept; `None` when there are too few, or its
    /// market is `thin`.
    hours: Option<HoursChart>,
    /// Whether its market here is thin (see [`market::thin`]), and what it takes not to be.
    thin: bool,
    min_auctions: u64,
    min_sold: u64,
    /// The clock those hours are read on, in full.
    zone: String,
    /// Whether that clock is a guess (realm time), not picked or known from the browser: the
    /// page's script then reloads it once it has told the server the browser's.
    zone_guessed: bool,
    /// The item now in every house followed.
    houses: Vec<HouseNow>,
}

/// An item's page while searching from it: its head, then what was found in place of the rest.
#[derive(Serialize)]
pub struct ItemSearchPage {
    head: ItemHead,
    found: PriceSearch,
}

/// The top of an item's page, kept while searching from it.
#[derive(Serialize)]
struct ItemHead {
    id: u32,
    name: String,
    /// For the `q-<quality>` class; empty when unknown.
    quality: String,
    icon: String,
    vendor: Option<Coins>,
    wowhead: String,
    /// The house shown, for people: `Europe · Horde PvP`.
    place: String,
    /// The page's choices (region, house, candles, clock), sent with a search so emptying it
    /// comes back to the same view.
    keep: Vec<(&'static str, String)>,
    /// What was searched for; empty when nothing was.
    query: String,
    /// The overview the crumbs lead back to: the item's region, filtered as it was opened.
    back: String,
    /// The item's page as it is, without the search: where a search's way back leads.
    here: String,
}

/// A figure above the chart.
#[derive(Serialize)]
struct Stat {
    label: &'static str,
    money: Option<Coins>,
    text: String,
    /// `up`, `down`, `thin` (a change in a thin market, muted) or empty.
    class: &'static str,
    /// What the figure is, in a few words, when its label alone doesn't say; may be empty.
    about: &'static str,
    /// Small print under it, such as when the figure is from, in parts it breaks between;
    /// may be empty.
    note: Vec<String>,
}

#[derive(Serialize)]
struct HouseNow {
    region: &'static str,
    label: String,
    faction: &'static str,
    href: String,
    on: bool,
    /// Its median, lowest listing and units on sale in its latest snapshot, and how long
    /// ago that was taken; `None` when none are on sale.
    now: Option<(Coins, Coins, u64, String)>,
}

#[laravel::query]
pub struct ItemQuery {
    region: Option<String>,
    house: Option<u32>,
    res: Option<String>,
    tz: Option<String>,
    /// Items searched for from the page, shown in place of the item.
    q: Option<String>,
    /// The overview's filters it was opened from: without a house, the page opens on the
    /// house with the most on sale among those, and its crumbs lead back to them.
    faction: Option<String>,
    ruleset: Option<String>,
}

/// How far back an item page reads prices for its tiles: the longest change (7 days), and
/// two hours more so the snapshot before it is there whatever the minute.
const TILE_REACH: i64 = 7 * auctions::DAY + 2 * 3_600;

/// The cookie the page's script keeps the browser's time zone in (`static/time-zone.js`).
pub const TZ_COOKIE: &str = "zesquad_tz";

/// Hours of the day are read over the snapshots kept.
const HOURS_DAYS: i64 = KEEP_DAYS;

/// The clock an item page reads hours on.
struct Clock {
    zone: Zone,
    /// Picked on the page (`?tz=`), kept in its links.
    picked: Option<Zone>,
    /// The browser's, from the cookie.
    browser: Option<Zone>,
}

impl Clock {
    /// The one picked, else the browser's, else the house's realm time.
    fn new(tz: Option<&str>, browser: Option<&str>, region: Region) -> Self {
        let picked = tz.and_then(Zone::get);
        let browser = browser.and_then(Zone::get);
        let zone = picked
            .clone()
            .or_else(|| browser.clone())
            .unwrap_or_else(|| Zone::realm(region));
        Self {
            zone,
            picked,
            browser,
        }
    }
}

/// The item page's link for a house and resolution, and the clock its hours are read on when
/// one was picked.
pub fn item_href(item: u32, house: House, res: Resolution, zone: Option<&Zone>) -> String {
    let mut href = format!(
        "/auctions/items/{item}?region={}&house={}&res={}",
        house.region.as_str(),
        house.id,
        res.slug()
    );
    if let Some(z) = zone {
        href.push_str("&tz=");
        href.push_str(&urlencode(z.slug()));
    }
    href
}

/// An item's page, or a search from it.
pub enum ItemView {
    Page(Box<ItemPage>),
    Search(Box<ItemSearchPage>),
}

impl ItemView {
    /// `item`'s page as `query` asks for it, in `default`'s houses unless it says; hours are
    /// read on the clock of `browser`'s time zone.
    pub async fn load(
        item: &Item,
        query: ItemQuery,
        (default, browser): (Region, Option<&str>),
    ) -> laravel::Result<Self> {
        let now = laravel::now().timestamp().as_second();
        let res = Resolution::parse(query.res.as_deref());
        let houses = in_houses(item).await?;
        let region = overview_region(query.region.as_deref(), default);
        let scope = Scope::parse(query.faction.as_deref(), query.ruleset.as_deref());
        let Some((house, latest)) = opened(&houses, region, query.house, scope) else {
            return Err(laravel::abort(404));
        };
        let clock = Clock::new(query.tz.as_deref(), browser, house.region);
        let search = query.q.as_deref().and_then(items::search);
        let head = ItemHead {
            back: overview_href(house.region, scope),
            ..item_head(
                item,
                (house, res, clock.picked.as_ref()),
                search.clone().unwrap_or_default(),
            )
        };

        if let Some(query) = search {
            let found = item_search(&head, (query, house), now).await?;
            return Ok(Self::Search(Box::new(ItemSearchPage { head, found })));
        }

        let page = ItemPage::load((item, head), (house, latest), (res, &clock), houses, now);
        Ok(Self::Page(Box::new(page.await?)))
    }
}

/// An item's prices in each house's latest snapshot, and when that was taken; `None` where
/// none are on sale.
type InHouses = Vec<(House, Option<(i64, ItemPrices)>)>;

/// `item` in every house.
async fn in_houses(item: &Item) -> laravel::Result<InHouses> {
    let houses =
        AuctionHouse::followed(AuctionHouse::query().with(AuctionHouse::latest_snapshot)).await?;
    let latest = houses
        .iter()
        .filter_map(|(_, row)| row.latest_snapshot.as_ref())
        .map(|snapshot| snapshot.id);
    let on_sale = item
        .snapshots()
        .joined()
        .query(|query| query.filter(AuctionSnapshot::id.is_in(latest)))
        .get()
        .await?;

    Ok(houses
        .into_iter()
        .map(|(house, row)| {
            let now = on_sale.iter().find(|now| now.auction_house_id == row.id);
            let now = now.map(|now| (now.taken_at.as_second(), ItemPrices::from(&now.join)));
            (house, now)
        })
        .collect())
}

/// The house an item's page opens on, with its prices there: the one asked for, else in
/// `region` where most is on sale now, among the houses the overview was filtered to if any is.
fn opened(
    houses: &InHouses,
    region: Region,
    asked: Option<u32>,
    scope: Scope,
) -> Option<(House, Option<(i64, ItemPrices)>)> {
    let most_on_sale = |in_scope: bool| {
        houses
            .iter()
            .filter(|(h, _)| h.region == region && (!in_scope || scope.contains(*h)))
            .max_by_key(|(_, p)| p.map_or(0, |(_, p)| p.quantity))
    };

    houses
        .iter()
        .find(|(h, _)| h.region == region && Some(h.id) == asked)
        .or_else(|| most_on_sale(true))
        .or_else(|| most_on_sale(false))
        .copied()
}

impl ItemPage {
    async fn load(
        (item, head): (&Item, ItemHead),
        (house, latest): (House, Option<(i64, ItemPrices)>),
        (res, clock): (Resolution, &Clock),
        houses: InHouses,
        now: i64,
    ) -> laravel::Result<Self> {
        let picked = clock.picked.as_ref();
        let id = item.id;
        let row = &AuctionHouse::of(house).await?;
        let ids = [id];
        let week = now - PRICE_DAYS * auctions::DAY;
        let ((history, candles), sold, (hours, selling), crafting) = task::try_join!(
            item_history(row, item, res, now),
            row.sales(week, Some(&ids)),
            item_hours_and_selling(row, item, &clock.zone, now),
            crafting((house, row), id, (res, picked)),
        )?;
        let (taken, current) = latest.unzip();
        // Few auctions or sales: its moves and hours are a seller's or buyer's whim, so
        // they're shown muted or not at all.
        let thin = market::thin(current.map(|p| p.auctions), sold_a_day(&sold, id));
        // When the snapshot the figures are from was taken, on the page's clock.
        let when = taken.map(|at| vec![format!("{},", clock.zone.time(at)), ago(now - at)]);
        let stats = item_stats(current, when, &history.readings, &sold, (id, thin));
        let price = current.map(|p| p.median_price);
        let card = item_card_path(id, house, taken.unwrap_or(0));

        Ok(Self {
            preview: Preview::new(&head.name, card, (house, price), &stats),
            head,
            filters: item_filters(id, house, res, clock),
            stats,
            chart: item_chart(&candles, res),
            span: match res {
                Resolution::Hour => "the last 7 days, a candle an hour",
                Resolution::Day => "the last 90 days, a candle a day",
                Resolution::Week => "the last two years, a candle a week",
            },
            selling,
            crafting,
            hours: hours.filter(|_| !thin),
            thin,
            min_auctions: market::MIN_AUCTIONS,
            min_sold: market::MIN_SOLD,
            zone: clock.zone.name(),
            zone_guessed: clock.picked.is_none() && clock.browser.is_none(),
            houses: houses_now(houses, id, house, res, picked, now),
        })
    }
}

/// A search from an item's page (`head`, on `house`): led by that house, another search
/// linked from the page as it is.
async fn item_search(
    head: &ItemHead,
    (query, house): (String, House),
    now: i64,
) -> laravel::Result<PriceSearch> {
    let here = &head.here;
    let href = |q: &str| format!("{here}&q={}", urlencode(q));
    price_search((query, Lead::house(house)), (head.back.clone(), href), now).await
}

/// `item`'s readings in `house`, from a week before its last for the tiles, and its
/// candles at `res` over the chart's span.
async fn item_history(
    house: &AuctionHouse,
    item: &Item,
    res: Resolution,
    now: i64,
) -> laravel::Result<(AuctionHistory, Vec<Candle>)> {
    let since = res.start(now - res.span());
    // The 7 days tile needs a price from a week before the last snapshot, a little before
    // the hourly chart's first candle: read from then, but chart from `since`.
    let history = AuctionHistory::of(house, item, since.min(now - TILE_REACH)).await?;
    let charted = |at: i64| at >= since;
    let readings: Vec<_> = history
        .readings
        .iter()
        .filter(|r| charted(r.at))
        .copied()
        .collect();
    let sales: Vec<_> = history
        .sales
        .iter()
        .filter(|(at, _)| charted(*at))
        .copied()
        .collect();
    let candles = candles::candles(&readings, &sales, res);
    Ok((history, candles))
}

/// What a link to a page previews as, beyond its title.
#[derive(Serialize)]
struct Preview {
    /// Its card's path, and what it shows for people who can't see it.
    card: String,
    alt: String,
    description: String,
}

impl Preview {
    /// An item's page's: its `card`, and a line of its `price` in `house` and the `stats` the
    /// page starts with.
    fn new(name: &str, card: String, (house, price): (House, Option<u64>), stats: &[Stat]) -> Self {
        let place = format!("{} ({})", house.label(), house.region.name());
        let stat = |label: &str| {
            stats
                .iter()
                // A thin market's change isn't news to put in a preview.
                .find(|s| s.label == label && s.text != "–" && s.class != "thin")
                .map(|s| s.text.clone())
        };
        let mut parts = vec![match price {
            Some(copper) => format!("{} in {place}", auctions::money(copper)),
            None => format!("Not on sale in {place}"),
        }];
        parts.extend(stat("24 hours").map(|c| format!("{c} in 24 hours")));
        parts.extend(stat("Sold a day").map(|n| format!("{n} sold a day")));
        let description = format!("{}.", parts.join(", "));

        Self {
            card,
            alt: format!("{name}: {description} With its price over the last 7 days."),
            description,
        }
    }
}

/// The top of `item`'s page, on `house` with `res` and the clock picked, and what was
/// searched for from it.
fn item_head(
    item: &Item,
    (house, res, picked): (House, Resolution, Option<&Zone>),
    query: String,
) -> ItemHead {
    let id = item.id;
    let keep: Vec<(&'static str, String)> = [
        ("region", Some(house.region.as_str().to_owned())),
        ("house", Some(house.id.to_string())),
        ("res", Some(res.slug().to_owned())),
        ("tz", picked.map(|z| z.slug().to_owned())),
    ]
    .into_iter()
    .filter_map(|(k, v)| Some((k, v?)))
    .collect();
    let params: Vec<String> = keep
        .iter()
        .map(|(k, v)| format!("{k}={}", urlencode(v)))
        .collect();

    ItemHead {
        id,
        name: item.name.clone().unwrap_or_else(|| format!("Item {id}")),
        quality: item
            .quality
            .as_deref()
            .map_or_else(String::new, items::quality_class),
        icon: items::icon_url(item.icon, 56),
        vendor: item.sell_price.map(Coins::of),
        wowhead: format!("{}{id}", zesquad_core::armory::WOWHEAD_ITEM),
        place: format!("{} · {}", house.region.name(), house.label()),
        here: format!("/auctions/items/{id}?{}", params.join("&")),
        keep,
        query,
        back: "/auctions".to_owned(),
    }
}

/// Each house's row of the item page's table, from its latest snapshot (`None` when the item
/// isn't in it); `house` is the one shown.
fn houses_now(
    houses: InHouses,
    id: u32,
    house: House,
    res: Resolution,
    picked: Option<&Zone>,
    now: i64,
) -> Vec<HouseNow> {
    houses
        .into_iter()
        .map(|(h, latest)| HouseNow {
            region: h.region.name(),
            label: h.label(),
            faction: h.faction.slug(),
            href: item_href(id, h, res, picked),
            on: h == house,
            now: latest.map(|(at, p)| {
                (
                    Coins::of(p.median_price),
                    Coins::of(p.min_price),
                    p.quantity,
                    ago(now - at),
                )
            }),
        })
        .collect()
}

/// An item's hours of the day on `zone`'s clock and what to list it at, both from the
/// snapshots kept in `house`.
async fn item_hours_and_selling(
    house: &AuctionHouse,
    item: &Item,
    zone: &Zone,
    now: i64,
) -> laravel::Result<(Option<HoursChart>, Listed)> {
    // Half a day before too, if still kept, so the first hours can be measured.
    let kept = now - HOURS_DAYS * auctions::DAY;
    let (history, last) = task::try_join!(
        AuctionHours::of(house, item, kept - time_of_day::HALF_WINDOW),
        house.listings().first(),
    )?;
    let AuctionHours {
        points,
        compared,
        reached,
    } = history;
    let reach = reached
        .into_iter()
        .filter(|&(at, _)| at >= kept)
        .map(|(_, high)| high)
        .collect();
    let hours = time_of_day::profile(&points, &compared, zone, kept)
        .and_then(|p| hours_chart(&p, zone, now));
    let listed = match last {
        Some(last) => item_listings(last, item.id).await?,
        None => None,
    };

    Ok((
        hours,
        selling(listed, &compared, reach, item.sell_price, now),
    ))
}

/// `item`'s auctions in a house's last dump, and when that was taken; `None` when it can't be
/// read.
async fn item_listings(
    last: AuctionListings,
    item: u32,
) -> laravel::Result<Option<(i64, Vec<Listing>)>> {
    // The whole house's dump is decoded for one item's auctions: off the threads serving pages.
    let listings = task::spawn_blocking(move || {
        let mut listings = last.unpack().ok()?;
        listings.retain(|l| l.item == item);
        Some((last.taken_at.as_second(), listings))
    })
    .await?;

    Ok(listings)
}

fn item_filters(id: u32, house: House, res: Resolution, clock: &Clock) -> Vec<Filter> {
    let zone = clock.picked.as_ref();
    let in_region = |region: Region| {
        auctions::followed()
            .find(|h| h.region == region && h.id == house.id)
            .unwrap_or(house)
    };
    vec![
        Filter {
            label: "Region",
            choices: auctions::REGIONS
                .iter()
                .map(|&r| Choice {
                    label: r.name().to_owned(),
                    href: item_href(id, in_region(r), res, zone),
                    on: r == house.region,
                })
                .collect(),
        },
        Filter {
            label: "House",
            choices: auctions::followed()
                .filter(|h| h.region == house.region)
                .map(|h| Choice {
                    label: h.label(),
                    href: item_href(id, h, res, zone),
                    on: h == house,
                })
                .collect(),
        },
        Filter {
            label: "Candles",
            choices: Resolution::ALL
                .iter()
                .map(|&r| Choice {
                    label: r.label().to_owned(),
                    href: item_href(id, house, r, zone),
                    on: r == res,
                })
                .collect(),
        },
        Filter {
            label: "Hours in",
            choices: zone_choices(id, house, res, clock),
        },
    ]
}

/// The clocks to read hours on: the browser's when known (the default then), one picked from
/// a shared link, and the presets. Without the browser's, realm time is the default.
fn zone_choices(id: u32, house: House, res: Resolution, clock: &Clock) -> Vec<Choice> {
    let realm = Zone::realm(house.region);
    let mut choices = Vec::new();
    if let Some(b) = &clock.browser {
        choices.push(Choice {
            label: format!("{} (yours)", b.label()),
            href: item_href(id, house, res, None),
            on: clock.picked.as_ref().is_none_or(|p| p == b),
        });
    }
    if let Some(p) = clock
        .picked
        .as_ref()
        .filter(|p| !p.is_preset() && clock.browser.as_ref() != Some(*p))
    {
        choices.push(Choice {
            label: p.label(),
            href: item_href(id, house, res, Some(p)),
            on: true,
        });
    }
    for z in Zone::presets() {
        // Without the browser's, realm time needs no `tz`, as before there was a choice.
        let default = clock.browser.is_none() && z == realm;
        choices.push(Choice {
            label: z.label(),
            href: item_href(id, house, res, (!default).then_some(&z)),
            on: match &clock.picked {
                Some(p) => *p == z && clock.browser.as_ref() != Some(p),
                None => default,
            },
        });
    }
    choices
}

/// The figures above the chart: the item in the house now, how it moved, how it sells. In a
/// `thin` market the moves are muted and say so.
fn item_stats(
    now: Option<ItemPrices>,
    taken: Option<Vec<String>>,
    readings: &[candles::Reading],
    sold: &Sales,
    (item, thin): (u32, bool),
) -> Vec<Stat> {
    let money = |label, copper: Option<u64>| Stat {
        label,
        money: copper.map(Coins::of),
        text: if copper.is_some() {
            String::new()
        } else {
            "–".to_owned()
        },
        class: "",
        about: "",
        note: Vec::new(),
    };
    let last = readings.last();
    let change = |label: &'static str, ago: i64| {
        let before = last.and_then(|l| readings.iter().rev().find(|r| r.at <= l.at - ago));
        match (before, last) {
            (Some(b), Some(l)) => Stat {
                label,
                money: None,
                text: market::change(b.median, l.median),
                class: match l.median.cmp(&b.median) {
                    _ if thin => "thin",
                    std::cmp::Ordering::Greater => "up",
                    std::cmp::Ordering::Less => "down",
                    std::cmp::Ordering::Equal => "",
                },
                about: "",
                note: if thin {
                    vec!["thin market".to_owned()]
                } else {
                    Vec::new()
                },
            },
            // Prices are only kept while it's on sale: none that long before the last.
            _ => Stat {
                label,
                money: None,
                text: "–".to_owned(),
                class: "",
                about: "",
                note: if last.is_some() {
                    vec!["no price from".to_owned(), format!("{} before", label)]
                } else {
                    Vec::new()
                },
            },
        }
    };
    let per_day = sold_a_day(sold, item).map(sales::rate);
    // The median of what's on sale: the price the chart draws, and the overview's typical.
    let mut typical = money("Typical price", now.map(|p| p.median_price));
    if now.is_some() {
        typical.about = "half on sale cost less";
    }
    typical.note = taken.unwrap_or_default();
    // How many, then in how many auctions under it.
    let (on_sale, auctions) = now.map_or_else(
        || ("none".to_owned(), Vec::new()),
        |p| {
            let s = if p.auctions == 1 { "" } else { "s" };
            (
                p.quantity.to_string(),
                vec![format!("in {} auction{s}", p.auctions)],
            )
        },
    );
    vec![
        typical,
        money("Lowest listing", now.map(|p| p.min_price)),
        Stat {
            label: "On sale",
            money: None,
            text: on_sale,
            class: "",
            about: "",
            note: auctions,
        },
        change("24 hours", auctions::DAY),
        change("7 days", 7 * auctions::DAY),
        Stat {
            label: "Sold a day",
            money: None,
            text: per_day.map_or_else(|| "–".to_owned(), |n| format!("≈{n}")),
            class: "",
            about: "",
            note: Vec::new(),
        },
    ]
}
