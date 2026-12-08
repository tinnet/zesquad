//! Auction house prices: which houses zesquad follows, and turning Battle.net's auction dumps
//! into prices per item. See "Auction houses" in `docs/battlenet-api.md`.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::Region;
use crate::sales::{Listing, TimeLeft};

/// Every ruleset lists the same houses with the same auctions, so any one does; this is Normal.
pub const RULESET: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Faction {
    Alliance,
    Horde,
}

impl Faction {
    pub const ALL: [Self; 2] = [Self::Alliance, Self::Horde];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Alliance => "Alliance",
            Self::Horde => "Horde",
        }
    }

    /// For links: `alliance`.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Self::Alliance => "alliance",
            Self::Horde => "horde",
        }
    }
}

/// Which servers a house serves. The API doesn't say; see [`HOUSES`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pool {
    Pvp,
    Pve,
}

impl Pool {
    pub const ALL: [Self; 2] = [Self::Pvp, Self::Pve];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Pvp => "PvP",
            Self::Pve => "PvE",
        }
    }

    /// For links: `pvp`.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Self::Pvp => "pvp",
            Self::Pve => "pve",
        }
    }
}

/// Which of a region's houses to look at: one faction's, one ruleset's, both, or (`None` for
/// each) all of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Scope {
    pub faction: Option<Faction>,
    pub pool: Option<Pool>,
}

impl Scope {
    /// Every scope: all houses first, then each faction, each ruleset, and each house.
    #[must_use]
    pub fn all() -> Vec<Self> {
        let factions = [None, Some(Faction::Alliance), Some(Faction::Horde)];
        let pools = [None, Some(Pool::Pvp), Some(Pool::Pve)];
        pools
            .into_iter()
            .flat_map(|pool| {
                factions
                    .into_iter()
                    .map(move |faction| Self { faction, pool })
            })
            .collect()
    }

    /// From a link's `faction` and `ruleset`, by [`Faction::slug`] and [`Pool::slug`]; anything
    /// else (missing, `all`, unknown) doesn't narrow it.
    #[must_use]
    pub fn parse(faction: Option<&str>, pool: Option<&str>) -> Self {
        Self {
            faction: Faction::ALL.into_iter().find(|f| Some(f.slug()) == faction),
            pool: Pool::ALL.into_iter().find(|p| Some(p.slug()) == pool),
        }
    }

    #[must_use]
    pub fn contains(self, house: House) -> bool {
        self.faction.is_none_or(|f| f == house.faction) && self.pool.is_none_or(|p| p == house.pool)
    }

    /// The houses in it, for sentences: `all four houses`, `both Alliance houses`, `both PvP
    /// houses`, `the Alliance PvP house`.
    #[must_use]
    pub fn houses(self) -> String {
        match (self.faction, self.pool) {
            (None, None) => "all four houses".to_owned(),
            (Some(f), None) => format!("both {} houses", f.name()),
            (None, Some(p)) => format!("both {} houses", p.name()),
            (Some(f), Some(p)) => format!("the {} {} house", f.name(), p.name()),
        }
    }
}

/// An auction house zesquad follows. House ids are the same in every region.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct House {
    pub region: Region,
    pub id: u32,
    pub faction: Faction,
    pub pool: Pool,
}

impl House {
    /// For people: `Alliance PvP`.
    #[must_use]
    pub fn label(self) -> String {
        format!("{} {}", self.faction.name(), self.pool.name())
    }
}

/// The regions whose houses are followed.
pub const REGIONS: [Region; 2] = [Region::Eu, Region::Us];

/// The houses followed in each region: the four big ones, about 100-150k auctions each. Which
/// of each faction's pair is PVP and which PVE is a community guess (Goldbook), not API data.
///
/// TODO: the other houses. 119/120 and 123/124 (Alliance/Horde, 12-25k auctions each) are
/// probably Roleplay and Roleplay PVP; 116, 117, 121 and 125 are Blackwater (neutral); 112,
/// 115 and 118 are empty.
pub const HOUSES: [(u32, Faction, Pool); 4] = [
    (110, Faction::Alliance, Pool::Pvp),
    (111, Faction::Alliance, Pool::Pve),
    (113, Faction::Horde, Pool::Pvp),
    (114, Faction::Horde, Pool::Pve),
];

/// Every house followed, region by region.
pub fn followed() -> impl Iterator<Item = House> {
    REGIONS.into_iter().flat_map(|region| {
        HOUSES.into_iter().map(move |(id, faction, pool)| House {
            region,
            id,
            faction,
            pool,
        })
    })
}

/// An amount of copper split into the coins the game shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Money {
    pub gold: u64,
    pub silver: u64,
    pub copper: u64,
    /// Copper is left out next to gold, see [`Money::brief`].
    pub brief: bool,
}

impl Money {
    #[must_use]
    pub fn from_copper(copper: u64) -> Self {
        Self {
            gold: copper / 10_000,
            silver: copper / 100 % 100,
            copper: copper % 100,
            brief: false,
        }
    }

    /// For small print: from a gold up, rounded to the silver and shown without copper.
    #[must_use]
    pub fn brief(copper: u64) -> Self {
        if copper < 10_000 {
            return Self::from_copper(copper);
        }
        Self {
            brief: true,
            ..Self::from_copper((copper + 50) / 100 * 100)
        }
    }

    /// The coins shown, largest first: each amount, written out, with its coin's name and
    /// letter. Empty coins are left out (`2s`, not `2s 0c`), copper next to gold in brief, and
    /// nothing at all is `0c`. Gold is grouped in thousands (`131,596`). The page and [`money`]
    /// both show these.
    #[must_use]
    pub fn coins(self) -> Vec<(String, &'static str, &'static str)> {
        let shown: Vec<_> = [
            (self.gold, "gold", "g"),
            (self.silver, "silver", "s"),
            (self.copper, "copper", "c"),
        ]
        .into_iter()
        .filter(|&(n, coin, _)| n > 0 && !(coin == "copper" && self.brief && self.gold > 0))
        .collect();
        if shown.is_empty() {
            return vec![("0".to_owned(), "copper", "c")];
        }
        shown
            .into_iter()
            .map(|(n, coin, letter)| (thousands(n), coin, letter))
            .collect()
    }
}

/// A whole number grouped in thousands with commas: `1,234,567`.
#[must_use]
pub fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(d);
    }
    out
}

/// Copper as text, with the coins the page shows: `1g 2s 3c`, empty coins left out (`45c`,
/// `2s`, `400g`, `1g 3c`), `0c` for nothing.
#[must_use]
pub fn money(copper: u64) -> String {
    Money::from_copper(copper).text()
}

impl Money {
    /// As text, with its coins' letters: `1g 2s 3c` (see [`money`]).
    #[must_use]
    pub fn text(self) -> String {
        self.coins()
            .iter()
            .map(|(n, _, letter)| format!("{n}{letter}"))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// One item's prices in one snapshot of a house, in copper per unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ItemPrices {
    pub item: u32,
    pub min_price: u64,
    /// Half the units on sale cost this much or less.
    pub median_price: u64,
    /// Units on sale.
    pub quantity: u64,
    pub auctions: u64,
}

/// A house's snapshot: prices per item, sorted by item id, and a fingerprint of the auctions in
/// it, equal for two dumps with the same auctions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub items: Vec<ItemPrices>,
    pub fingerprint: u64,
}

/// A house's dumps (`/auctions/{house}` with items, `/commodities` with stackables) share the
/// shape; items have a `buyout` for the whole auction, commodities a `unit_price`.
#[derive(Deserialize)]
struct Dump {
    #[serde(default)]
    auctions: Vec<Auction>,
}

#[derive(Deserialize)]
struct Auction {
    id: u64,
    item: ItemRef,
    quantity: u64,
    buyout: Option<u64>,
    unit_price: Option<u64>,
    #[serde(default)]
    time_left: TimeLeft,
}

#[derive(Deserialize)]
struct ItemRef {
    id: u32,
}

impl Auction {
    /// `None` for bid-only auctions, which have no price to compare.
    fn unit_price(&self) -> Option<u64> {
        self.unit_price
            .or_else(|| self.buyout?.checked_div(self.quantity))
    }
}

/// Reads a house's dumps into one snapshot. Item variants (random suffixes, in `bonus_lists`)
/// count as the plain item.
///
/// # Errors
///
/// When a dump isn't the JSON expected.
pub fn snapshot(dumps: &[&str]) -> Result<Snapshot, serde_json::Error> {
    read(dumps).map(|(snapshot, _)| snapshot)
}

/// Like [`snapshot`], with every auction as a listing too, sorted by id, to compare with the
/// next dump (see [`crate::sales`]).
///
/// # Errors
///
/// When a dump isn't the JSON expected.
pub fn read(dumps: &[&str]) -> Result<(Snapshot, Vec<Listing>), serde_json::Error> {
    let mut by_item: BTreeMap<u32, Vec<(u64, u64)>> = BTreeMap::new();
    let mut listings = Vec::new();
    let mut fingerprint: u64 = 0;
    for dump in dumps {
        let dump: Dump = serde_json::from_str(dump)?;
        listings.reserve(dump.auctions.len());
        for auction in dump.auctions {
            listings.push(Listing {
                id: auction.id,
                item: auction.item.id,
                quantity: auction.quantity,
                unit_price: auction.unit_price(),
                time_left: auction.time_left,
                // Only the commodities dump gives a price per unit.
                commodity: auction.unit_price.is_some(),
            });
            // Order-independent: a sum of the ids, spread out so near ids don't cancel.
            fingerprint = fingerprint.wrapping_add(auction.id.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            fingerprint = fingerprint.wrapping_add(1);
            if let Some(price) = auction.unit_price()
                && auction.quantity > 0
            {
                by_item
                    .entry(auction.item.id)
                    .or_default()
                    .push((price, auction.quantity));
            }
        }
    }
    let items = by_item
        .into_iter()
        .map(|(item, mut offers)| {
            offers.sort_unstable();
            ItemPrices {
                item,
                min_price: offers[0].0,
                median_price: weighted_median(&offers),
                quantity: offers.iter().map(|&(_, q)| q).sum(),
                auctions: offers.len() as u64,
            }
        })
        .collect();
    listings.sort_unstable_by_key(|l| l.id);
    Ok((Snapshot { items, fingerprint }, listings))
}

/// The lower median of `(value, weight)` pairs sorted by value, each value counted `weight`
/// times. `sorted` isn't empty.
fn weighted_median(sorted: &[(u64, u64)]) -> u64 {
    let total: u64 = sorted.iter().map(|&(_, w)| w).sum();
    let half = total.div_ceil(2);
    let mut seen = 0;
    for &(value, weight) in sorted {
        seen += weight;
        if seen >= half {
            return value;
        }
    }
    sorted[sorted.len() - 1].0
}

/// One item's prices over a day, from that day's snapshots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DailyPrices {
    pub item: u32,
    /// The lowest price seen.
    pub min_price: u64,
    /// The median of the snapshots' medians: a typical price that day.
    pub median_price: u64,
    /// The lowest of the snapshots' medians.
    pub low_price: u64,
    /// The highest of the snapshots' medians.
    pub max_price: u64,
    /// Units on sale, on average over the snapshots that had the item.
    pub quantity: u64,
    /// How many snapshots had the item.
    pub snapshots: u64,
    /// Auctions on sale, on average over the snapshots that had the item.
    pub auctions: u64,
}

/// Condenses one item's snapshots from one day. `None` without any.
#[must_use]
pub fn daily(item: u32, snapshots: &[ItemPrices]) -> Option<DailyPrices> {
    let count = snapshots.len() as u64;
    let mut medians: Vec<u64> = snapshots.iter().map(|s| s.median_price).collect();
    medians.sort_unstable();
    Some(DailyPrices {
        item,
        min_price: snapshots.iter().map(|s| s.min_price).min()?,
        median_price: medians[(medians.len() - 1) / 2],
        low_price: *medians.first()?,
        max_price: *medians.last()?,
        quantity: snapshots.iter().map(|s| s.quantity).sum::<u64>() / count,
        snapshots: count,
        auctions: snapshots.iter().map(|s| s.auctions).sum::<u64>() / count,
    })
}

/// The UTC day (days since the Unix epoch) a time in seconds falls on.
#[must_use]
pub fn day(at: i64) -> i64 {
    at.div_euclid(DAY)
}

/// Seconds in a day.
pub const DAY: i64 = 86_400;

/// A day (days since the epoch, UTC) for people: `Tue 24 Nov`.
#[must_use]
pub fn day_label(day: i64) -> String {
    const WEEKDAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let date = crate::archive::Utc::from_unix(day * DAY);
    let index = |n: i64| usize::try_from(n).unwrap_or(0);
    format!(
        "{} {} {}",
        WEEKDAYS[index(day.rem_euclid(7))],
        date.day,
        MONTHS[index(i64::from(date.month) - 1)]
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(format!(
            "{}/fixtures/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    }

    fn prices(item: u32, min: u64, median: u64, quantity: u64, auctions: u64) -> ItemPrices {
        ItemPrices {
            item,
            min_price: min,
            median_price: median,
            quantity,
            auctions,
        }
    }

    #[test]
    fn follows_pve_and_pvp_of_both_factions_in_eu_and_us() {
        let houses: Vec<_> = followed().map(|h| (h.region, h.id)).collect();
        assert_eq!(houses.len(), 8);
        for region in [Region::Eu, Region::Us] {
            for id in [110, 111, 113, 114] {
                assert!(houses.contains(&(region, id)));
            }
        }
    }

    #[test]
    fn items_and_commodities_make_one_snapshot() {
        let (items, commodities) = (fixture("auctions"), fixture("commodities"));
        let snapshot = snapshot(&[&items, &commodities]).unwrap();
        assert_eq!(
            snapshot.items,
            [
                // Commodities: a median by units, not by auctions.
                prices(2318, 45, 45, 10, 1),
                prices(2589, 10, 10, 26, 3),
                prices(2592, 40, 40, 6, 2),
                // Items: a buyout for two is 150 each.
                prices(4306, 150, 150, 2, 1),
                // Variants count as the plain item; the bid-only 7005 is left out.
                prices(11208, 1401, 1500, 3, 3),
                prices(19019, 4_000_000, 4_000_000, 2, 2),
            ]
        );
    }

    #[test]
    fn every_auction_is_listed_by_id() {
        let (items, commodities) = (fixture("auctions"), fixture("commodities"));
        let (_, listings) = read(&[&commodities, &items]).unwrap();
        let ids: Vec<u64> = listings.iter().map(|l| l.id).collect();
        assert!(ids.is_sorted() && ids.len() == 13, "{ids:?}");
        assert_eq!(
            listings[1],
            Listing {
                id: 1002,
                item: 11208,
                quantity: 1,
                unit_price: Some(1401),
                time_left: TimeLeft::Short,
                commodity: false,
            }
        );
        // Commodities are marked, items not.
        assert_eq!(
            listings.iter().filter(|l| l.commodity).count(),
            commodities.matches("\"unit_price\"").count()
        );
        assert!(listings.iter().any(|l| l.commodity) && !listings[1].commodity);
        // Bid-only, and a whole buyout split per unit.
        assert_eq!(listings[6].unit_price, None);
        assert_eq!(
            (listings[5].quantity, listings[5].unit_price),
            (2, Some(150))
        );
        assert_eq!(listings[3].time_left, TimeLeft::VeryLong);
        // Missing or unknown, it may be about to expire.
        let odd = r#"{"auctions":[
            {"id":1,"item":{"id":5},"quantity":1,"buyout":10},
            {"id":2,"item":{"id":5},"quantity":1,"buyout":10,"time_left":"FOREVER"}]}"#;
        let (_, listings) = read(&[odd]).unwrap();
        assert!(listings.iter().all(|l| l.time_left == TimeLeft::Unknown));
    }

    #[test]
    fn fingerprints_follow_the_auctions_not_their_order() {
        let a = r#"{"auctions":[
            {"id":1,"item":{"id":5},"quantity":1,"buyout":10},
            {"id":2,"item":{"id":5},"quantity":1,"buyout":20}]}"#;
        let swapped = r#"{"auctions":[
            {"id":2,"item":{"id":5},"quantity":1,"buyout":20},
            {"id":1,"item":{"id":5},"quantity":1,"buyout":10}]}"#;
        let other = r#"{"auctions":[
            {"id":1,"item":{"id":5},"quantity":1,"buyout":10},
            {"id":3,"item":{"id":5},"quantity":1,"buyout":20}]}"#;
        let print = |s: &str| snapshot(&[s]).unwrap().fingerprint;
        assert_eq!(print(a), print(swapped));
        assert_ne!(print(a), print(other));
    }

    #[test]
    fn empty_houses_have_no_items() {
        for empty in ["{}", r#"{"auctions":[]}"#] {
            assert_eq!(snapshot(&[empty]).unwrap().items, []);
        }
    }

    #[test]
    fn other_json_is_an_error() {
        assert!(snapshot(&["not json"]).is_err());
        assert!(snapshot(&[r#"{"auctions":[{"id":1}]}"#]).is_err());
    }

    #[test]
    fn a_day_from_its_snapshots() {
        let day = daily(
            7,
            &[
                prices(7, 90, 100, 10, 2),
                prices(7, 80, 120, 20, 3),
                prices(7, 95, 110, 3, 1),
            ],
        )
        .unwrap();
        assert_eq!(
            day,
            DailyPrices {
                item: 7,
                min_price: 80,
                median_price: 110,
                low_price: 100,
                max_price: 120,
                quantity: 11,
                snapshots: 3,
                auctions: 2,
            }
        );
        assert_eq!(daily(7, &[]), None);
    }

    #[test]
    fn money_reads_like_the_game() {
        assert_eq!(money(0), "0c");
        assert_eq!(money(45), "45c");
        assert_eq!(money(200), "2s");
        assert_eq!(money(1_234), "12s 34c");
        assert_eq!(money(4_000_000), "400g");
        assert_eq!(money(10_203), "1g 2s 3c");
        assert_eq!(money(10_003), "1g 3c");
        assert_eq!(money(10_200), "1g 2s");
        assert_eq!(money(9_990_000), "999g");
        assert_eq!(money(10_000_000), "1,000g");
        assert_eq!(money(1_315_965_800), "131,596g 58s");
    }

    #[test]
    fn thousands_groups_by_three() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1_000), "1,000");
        assert_eq!(thousands(12_345), "12,345");
        assert_eq!(thousands(1_234_567), "1,234,567");
    }

    proptest! {
        #[test]
        fn thousands_reads_back(n in 0u64..u64::MAX) {
            let text = thousands(n);
            prop_assert_eq!(text.replace(',', "").parse::<u64>().unwrap(), n);
            prop_assert!(text.split(',').skip(1).all(|group| group.len() == 3), "{}", text);
            prop_assert!(text.split(',').next().is_some_and(|g| (1..=3).contains(&g.len())), "{}", text);
        }

        #[test]
        fn money_adds_back_up(copper in 0u64..10_000_000_000) {
            let m = Money::from_copper(copper);
            prop_assert!(m.silver < 100 && m.copper < 100);
            prop_assert_eq!(m.gold * 10_000 + m.silver * 100 + m.copper, copper);
        }

        #[test]
        fn money_shows_no_empty_coins(copper in 0u64..10_000_000_000) {
            let text = money(copper);
            prop_assert!(copper == 0 || !text.split(' ').any(|part| part.starts_with('0')), "{}", text);
            prop_assert!(!text.is_empty());
            for brief in [false, true] {
                let m = if brief { Money::brief(copper) } else { Money::from_copper(copper) };
                prop_assert!(!m.coins().is_empty(), "something shows");
            }
        }
    }

    #[test]
    fn brief_money_rounds_to_the_silver_from_a_gold_up() {
        let show = |m: Money| {
            m.coins()
                .iter()
                .map(|(n, _, letter)| format!("{n}{letter}"))
                .collect::<Vec<_>>()
                .join(" ")
        };
        assert_eq!(show(Money::brief(9_999)), "99s 99c");
        assert_eq!(show(Money::brief(17_249)), "1g 72s");
        assert_eq!(show(Money::brief(17_250)), "1g 73s");
        assert_eq!(show(Money::brief(19_990)), "2g", "not 2g 0s");
    }

    #[test]
    fn scopes_pick_houses() {
        let all = Scope::all();
        assert_eq!(all.len(), 9);
        assert_eq!(all[0], Scope::default());
        let count = |scope: Scope| followed().filter(|h| scope.contains(*h)).count();
        let counts: Vec<usize> = all.iter().map(|&s| count(s)).collect();
        // Both regions' houses.
        assert_eq!(counts, [8, 4, 4, 4, 2, 2, 4, 2, 2]);
        let horde_pve = Scope::parse(Some("horde"), Some("pve"));
        assert_eq!(
            horde_pve,
            Scope {
                faction: Some(Faction::Horde),
                pool: Some(Pool::Pve)
            }
        );
        assert!(
            followed()
                .filter(|h| horde_pve.contains(*h))
                .all(|h| h.id == 114)
        );
        assert_eq!(horde_pve.houses(), "the Horde PvE house");
        assert_eq!(Scope::parse(Some("all"), Some("RP")), Scope::default());
        assert_eq!(Scope::parse(None, None).houses(), "all four houses");
        assert_eq!(
            Scope::parse(Some("alliance"), None).houses(),
            "both Alliance houses"
        );
        assert_eq!(Scope::parse(None, Some("pvp")).houses(), "both PvP houses");
    }

    #[test]
    fn houses_have_labels() {
        let house = followed().next().unwrap();
        assert_eq!((house.id, house.label().as_str()), (110, "Alliance PvP"));
    }

    #[test]
    fn days_read_like_dates() {
        assert_eq!(day_label(0), "Thu 1 Jan");
        assert_eq!(day_label(20_782), "Wed 25 Nov", "2026-11-25");
        assert_eq!(day_label(19_782), "Thu 29 Feb", "2024-02-29");
        assert_eq!(day_label(-1), "Wed 31 Dec");
    }

    #[test]
    fn days_are_utc() {
        assert_eq!(day(0), 0);
        assert_eq!(day(DAY - 1), 0);
        assert_eq!(day(DAY), 1);
        assert_eq!(day(-1), -1);
    }

    proptest! {
        #[test]
        fn prices_stay_within_what_was_offered(
            offers in prop::collection::vec((1u32..4, 1u64..1_000_000, 1u64..200), 0..60)
        ) {
            let auctions: Vec<_> = offers.iter().enumerate().map(|(i, (item, price, quantity))| {
                serde_json::json!({"id": i, "item": {"id": item}, "quantity": quantity, "unit_price": price})
            }).collect();
            let dump = serde_json::json!({"auctions": auctions}).to_string();
            let snapshot = snapshot(&[&dump]).unwrap();
            for p in &snapshot.items {
                let mine: Vec<_> = offers.iter().filter(|(i, _, _)| *i == p.item).collect();
                prop_assert_eq!(p.auctions, mine.len() as u64);
                prop_assert_eq!(p.quantity, mine.iter().map(|(_, _, q)| q).sum::<u64>());
                prop_assert_eq!(p.min_price, mine.iter().map(|(_, price, _)| *price).min().unwrap());
                prop_assert!(p.min_price <= p.median_price);
                prop_assert!(mine.iter().any(|(_, price, _)| *price == p.median_price));
            }
            let items: std::collections::BTreeSet<_> = offers.iter().map(|(i, _, _)| *i).collect();
            prop_assert_eq!(snapshot.items.len(), items.len());
        }

        #[test]
        fn any_json_never_panics(s in ".*") {
            let _ = snapshot(&[&s]);
        }
    }
}
