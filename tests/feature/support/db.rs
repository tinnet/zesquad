//! The database, for what no page shows or no form sets. This is the only file of the tests that
//! knows tables, columns and how models are stored: a helper is named for what it means.

use std::collections::BTreeMap;

use laravel::db::{col, query, table, values};
use laravel::model::update;
use zesquad::models::{
    ArmoryCharacter, ArmoryRender, AuctionDay, AuctionHouse, AuctionListings, AuctionSales,
    AuctionSnapshot, Character, Item, ItemCounts, KnownItem, PricePoint, Squad, Tag, Text,
    Turnover, UnixTime, User,
};
use zesquad::services::rankings;
use zesquad_core::auctions::{ItemPrices, Snapshot};
use zesquad_core::refresh::Status;
use zesquad_core::sales::{Listing, Sales};
use zesquad_core::{CharacterName, SquadName};

use super::auctions::house;
use super::*;

pub use zesquad::models::AuctionRanking as StoredRanking;
pub use zesquad_core::access::{Role, Visibility};

/// The app's time, in seconds.
pub fn now() -> i64 {
    UnixTime::now().0
}

// People

/// Someone with an account, to act as.
pub async fn user(battletag: &str) -> User {
    User::factory().battletag(battletag).create().await.unwrap()
}

pub async fn user_count() -> u64 {
    User::query().count().await.unwrap()
}

/// Sessions somebody is logged in with.
pub async fn logins() -> u64 {
    table("sessions")
        .filter(col("user_id").is_not_null())
        .count()
        .await
        .unwrap()
}

/// Whether the session table has this id.
pub async fn has_session(id: &str) -> bool {
    table("sessions")
        .filter(col("id").eq(id))
        .exists()
        .await
        .unwrap()
}

// Squads

/// The squad at `path`, `/s/<id>`.
async fn squad(path: &str) -> Squad {
    let id = path.strip_prefix("/s/").unwrap();

    Squad::find(id).await.unwrap().expect("a squad")
}

/// Makes a squad from before accounts: nobody's, for anyone to edit. Returns its path.
pub async fn open_squad(name: &str) -> String {
    let squad = Squad::factory().named(name).open().create().await.unwrap();

    path(&squad)
}

/// Like [`open_squad`], with this id.
pub async fn open_squad_with_id(id: &str, name: &str) {
    let id = id.to_owned();
    Squad::factory()
        .named(name)
        .open()
        .state(move |squad, _| squad.id(&id))
        .create()
        .await
        .unwrap();
}

/// Makes a public squad that's nobody's. Returns its path.
pub async fn public_squad(name: &SquadName) -> String {
    let squad = Squad::factory()
        .named(name.as_str())
        .visible(Visibility::Public)
        .create()
        .await
        .unwrap();

    path(&squad)
}

/// Makes `owner`'s squad, unlisted. Returns its path.
pub async fn squad_of(owner: &User, name: &str) -> String {
    let squad = Squad::factory()
        .named(name)
        .owned_by(owner)
        .create()
        .await
        .unwrap();

    path(&squad)
}

fn path(squad: &Squad) -> String {
    zesquad::links::squad(&squad.id)
}

pub async fn squad_count() -> u64 {
    Squad::query().count().await.unwrap()
}

pub async fn set_visibility(path: &str, visibility: Visibility) {
    let mut squad = squad(path).await;

    update!(squad {
        visibility: Text(visibility)
    })
    .await
    .unwrap();
}

pub async fn visibility(path: &str) -> Visibility {
    *squad(path).await.visibility
}

/// The secret in a squad's invite link.
pub async fn invite_token(path: &str) -> Option<String> {
    squad(path).await.invite_token
}

/// Puts `user` in a squad without an invite.
pub async fn join(path: &str, user: &User) {
    squad(path).await.admit(user).await.unwrap();
}

/// Everyone in a squad with their role: the owner, then in the order they joined.
pub async fn members(path: &str) -> Vec<(String, Role)> {
    let people = squad(path).await.people().await.unwrap();

    people
        .iter()
        .map(|person| (person.battletag.clone(), *person.join.role))
        .collect()
}

/// Puts a character in a squad whose Armory lookup hasn't started.
pub async fn unfetched_character(path: &str, name: &CharacterName) {
    Character::factory()
        .named(name)
        .for_(Character::squad, &squad(path).await)
        .create()
        .await
        .unwrap();
}

/// Asks for a character's Armory data again, without starting the lookup.
pub async fn want_refresh(path: &str, member: &str) {
    let squad = squad(path).await;
    let member = squad.characters().filter(Character::page_id.eq(member));
    let character = member.first_or_fail().await.unwrap();

    update!(character.armory() {
        status: Text(Status::Pending)
    })
    .await
    .unwrap();
}

/// What a squad looks like: its name, webhook, characters with their tags, and tag colours.
pub async fn squad_state(path: &str) -> String {
    let mut squad = squad(path).await;
    squad.load_roster().await.unwrap();
    let characters: Vec<_> = squad
        .characters
        .iter()
        .map(|character| {
            let tags: Vec<_> = character.tags.iter().map(|tag| &tag.key).collect();

            (character.full_name(), tags)
        })
        .collect();
    let colours: Vec<_> = squad
        .coloured_tags
        .iter()
        .map(|tag| (&tag.key, &tag.colour))
        .collect();

    format!(
        "{} {:?} {characters:?} {colours:?}",
        squad.name, squad.discord_webhook
    )
}

/// Rows about squads: them, who's in them, their characters and those's tags.
pub async fn squad_rows() -> u64 {
    let mut rows = Squad::query().count().await.unwrap()
        + Character::query().count().await.unwrap()
        + Tag::query().count().await.unwrap();
    // These join models, and have none of their own.
    for name in ["squad_members", "character_tag"] {
        rows += table(name).count().await.unwrap();
    }

    rows
}

// The Armory

/// What's kept of the character Battle.net knows by `key`.
async fn armory(key: &str) -> ArmoryCharacter {
    ArmoryCharacter::query()
        .filter(ArmoryCharacter::key.eq(key))
        .first_or_fail()
        .await
        .unwrap()
}

/// How many versions of each of a character's documents are kept, by endpoint.
pub async fn document_versions(character: &str) -> Vec<(String, i64)> {
    let mut versions = BTreeMap::new();
    for snapshot in armory(character).await.snapshots().get().await.unwrap() {
        *versions.entry(snapshot.endpoint.to_string()).or_default() += 1;
    }

    versions.into_iter().collect()
}

/// The renders kept of a character, oldest first, with its level then.
pub async fn looks(character: &str) -> Vec<(Option<u64>, Vec<u8>)> {
    let renders = armory(character)
        .await
        .renders()
        .with(ArmoryRender::picture)
        .order_by(ArmoryRender::id)
        .get()
        .await
        .unwrap();

    renders
        .iter()
        .map(|render| (render.level, render.picture.png.clone()))
        .collect()
}

/// As if no render was ever had.
pub async fn forget_looks() {
    ArmoryRender::query().delete().await.unwrap();
}

// Items

/// Items whose details are known or looked up next.
pub async fn items() -> Vec<u32> {
    table("items")
        .order_by(col("id").asc())
        .pluck("id")
        .await
        .unwrap()
}

/// Stores an item as Forever's item data has it, as `document` where that's read. With a
/// `subclass` it's a trade good.
pub async fn know_item(id: u32, name: &str, subclass: Option<u32>, document: serde_json::Value) {
    let (now, class, document) = (now(), subclass.map(|_| 7), document.to_string());

    query!(
        "INSERT INTO items (id, fetched_at, source, name, quality, class_id, subclass_id, json)
         VALUES ({id}, {now}, 'forever', {name}, 'COMMON', {class}, {subclass}, {document})"
    )
    .insert()
    .await
    .unwrap();
}

pub async fn set_icon(item: u32, icon: u32) {
    table("items")
        .filter(col("id").eq(item))
        .update(values! { icon: icon })
        .await
        .unwrap();
}

pub async fn item_counts() -> ItemCounts {
    Item::counts().await.unwrap()
}

pub async fn item_name(id: u32) -> Option<String> {
    KnownItem::find(id).await.unwrap().map(|item| item.name)
}

// Auction houses: snapshots

/// Stores a snapshot as following the houses does; `true` when it was new.
pub async fn store_snapshot(region: Region, id: u32, at: i64, snapshot: &Snapshot) -> bool {
    AuctionSnapshot::store(house(region, id), at, snapshot, None)
        .await
        .unwrap()
}

/// [`store_snapshot`], with the packed listings of its dumps, made at `taken`, and what sold
/// since the last ones.
pub async fn store_compared_snapshot(
    region: Region,
    id: u32,
    at: i64,
    snapshot: &Snapshot,
    (taken, listings): (i64, Vec<u8>),
    sales: Option<&Sales>,
) -> bool {
    let turnover = Turnover {
        listings: &AuctionListings { taken, listings },
        sales,
    };

    AuctionSnapshot::store(house(region, id), at, snapshot, Some(turnover))
        .await
        .unwrap()
}

/// When a house's latest snapshot with any items was taken.
pub async fn latest_snapshot_at(region: Region, id: u32) -> Option<i64> {
    AuctionSnapshot::latest_at(house(region, id)).await.unwrap()
}

pub async fn latest_snapshot(region: Region, id: u32) -> Option<(i64, Vec<ItemPrices>)> {
    AuctionSnapshot::latest(house(region, id)).await.unwrap()
}

/// `items`' prices in the snapshots since `since`.
pub async fn price_series(region: Region, id: u32, items: &[u32], since: i64) -> Vec<PricePoint> {
    AuctionSnapshot::series(house(region, id), items, since)
        .await
        .unwrap()
}

/// Prices kept in all snapshots, and the snapshots there are.
pub async fn snapshots_left() -> (u64, u64) {
    let prices = table("auction_snapshots").count().await.unwrap();
    let times = table("auction_snapshot_times").count().await.unwrap();

    (prices, times)
}

/// As if EU house `id` was never followed before `at`.
pub async fn forget_snapshots_before(id: u32, at: i64) {
    query!("DELETE FROM auction_snapshot_times WHERE region = 'eu' AND house = {id} AND at < {at}")
        .delete()
        .await
        .unwrap();
}

/// How following a house is going.
pub struct HouseStatus {
    pub checked_at: Option<i64>,
    pub error: Option<String>,
    /// The `Last-Modified` of its dumps, items and commodities, in its last stored snapshot.
    pub modified: [Option<String>; 2],
    pub snapshots: i64,
    pub first_at: Option<i64>,
    /// Items in the latest snapshot.
    pub last_items: i64,
}

pub async fn house_status(region: Region, id: u32) -> HouseStatus {
    let house = house(region, id);
    let status = AuctionHouse::of(house).await.unwrap();
    let kept = AuctionHouse::snapshots_kept(house).await.unwrap();

    HouseStatus {
        checked_at: status.checked_at,
        error: status.error,
        modified: [status.items_modified, status.commodities_modified],
        snapshots: kept.snapshots,
        first_at: kept.first_at,
        last_items: kept.last_items,
    }
}

/// Records that asking for a house failed.
pub async fn check_failed(region: Region, id: u32, at: i64, error: &str) {
    AuctionHouse::checked(house(region, id), at, Some(error))
        .await
        .unwrap();
}

// Auction houses: listings and sales

/// When a house's kept listings were made, and them, packed.
pub async fn packed_listings(region: Region, id: u32) -> Option<(i64, Vec<u8>)> {
    let last = AuctionListings::last(house(region, id)).await.unwrap();

    last.map(|last| (last.taken, last.listings))
}

/// The listings kept of EU house `id`.
pub async fn listings(id: u32) -> Vec<Listing> {
    match AuctionListings::last(house(Region::Eu, id)).await.unwrap() {
        Some(last) => last.unpack().unwrap(),
        None => Vec::new(),
    }
}

/// Keeps `listings` as EU house `id`'s last dumps, made at `taken`.
pub async fn keep_listings(id: u32, taken: i64, listings: &[Listing]) {
    let packed = AuctionListings::pack(taken, listings).unwrap().listings;

    query!(
        "INSERT OR REPLACE INTO auction_listings (region, house, taken, listings)
         VALUES ('eu', {id}, {taken}, {packed})"
    )
    .insert()
    .await
    .unwrap();
}

/// What sold in a house since `since`, of `items` or of everything.
pub async fn sales_since(region: Region, id: u32, items: Option<&[u32]>, since: i64) -> Sales {
    let house = house(region, id);
    let sales = match items {
        Some(items) => AuctionSales::of_items(house, items, since).await,
        None => AuctionSales::since(house, since).await,
    };

    sales.unwrap()
}

/// Records `n` of `item` sold for `value` in all in EU house `id`, in the hour up to `at`.
pub async fn sold(id: u32, at: i64, item: u32, n: u64, value: u64) {
    insert_sales(id, at, item, n, value, None).await;
}

/// Records `n` of `item` sold in EU house `id` in the hour up to `at`, the dearest for `high`.
pub async fn sold_up_to(id: u32, at: i64, item: u32, n: u64, high: u64) {
    insert_sales(id, at, item, n, n * high, Some(high)).await;
}

async fn insert_sales(id: u32, at: i64, item: u32, n: u64, value: u64, high: Option<u64>) {
    query!(
        "INSERT INTO auction_sales (region, house, at, item, sold, value, high)
         VALUES ('eu', {id}, {at}, {item}, {n}, {value}, {high})"
    )
    .insert()
    .await
    .unwrap();
}

/// Forgets where `item` sold only `n` in an hour.
pub async fn forget_sales_of(item: u32, n: u64) {
    table("auction_sales")
        .filter(col("item").eq(item) & col("sold").eq(n))
        .delete()
        .await
        .unwrap();
}

/// Forgets everything that sold in EU house `id`.
pub async fn forget_house_sales(id: u32) {
    for sales in ["auction_sales", "auction_daily_sales"] {
        table(sales)
            .filter(col("house").eq(id))
            .delete()
            .await
            .unwrap();
    }
}

/// Marks EU house `id`'s snapshot at `at`, making an empty one if there's none, as compared with
/// one an hour before, in which the house sold `sold` units.
pub async fn compared(id: u32, at: i64, sold: Option<u64>) {
    query!(
        "INSERT INTO auction_snapshot_times (region, house, at, items, compared, sold)
         VALUES ('eu', {id}, {at}, 1, 3600, {sold})
         ON CONFLICT (region, house, at) DO UPDATE SET compared = 3600, sold = excluded.sold"
    )
    .insert()
    .await
    .unwrap();
}

/// Sales kept by the hour.
pub async fn hourly_sales_left() -> u64 {
    table("auction_sales").count().await.unwrap()
}

// Auction houses: days

/// Condenses a house's finished days and prunes what's older than `keep_days`.
pub async fn condense(region: Region, id: u32, now: i64, keep_days: i64) {
    AuctionDay::condense(house(region, id), now, keep_days)
        .await
        .unwrap();
}

/// An item's condensed day.
#[derive(Debug, PartialEq, Eq, laravel::db::FromRow)]
pub struct Day {
    pub min_price: i64,
    pub median_price: i64,
    pub max_price: i64,
    pub snapshots: i64,
    pub auctions: Option<i64>,
}

/// The items condensed on `day` (days since the epoch).
pub async fn days(region: Region, id: u32, day: i64) -> Vec<Day> {
    let region = region.as_str();

    query!(
        "SELECT min_price, median_price, max_price, snapshots, auctions
         FROM auction_daily WHERE region = {region} AND house = {id} AND day = {day} ORDER BY item"
    )
    .select_as()
    .await
    .unwrap()
}

/// Every condensed day's sales: the day, the item, how many sold and for how much.
pub async fn daily_sales() -> Vec<(i64, u32, i64, i64)> {
    table("auction_daily_sales")
        .order_by(col("day").asc())
        .order_by(col("item").asc())
        .select(["day", "item", "sold", "value"])
        .get()
        .await
        .unwrap()
}

/// How many seconds of each condensed day were compared.
pub async fn compared_days() -> Vec<(i64, i64)> {
    query!("SELECT day, compared FROM auction_days ORDER BY day")
        .select_as()
        .await
        .unwrap()
}

/// Stores a condensed day of `item` in EU house `id`, at one price all day.
pub async fn condensed_day(id: u32, day: i64, item: u32, price: i64) {
    query!(
        "INSERT INTO auction_daily
         (region, house, day, item, min_price, median_price, max_price, quantity, snapshots)
         VALUES ('eu', {id}, {day}, {item}, {price}, {price}, {price}, 50, 24)"
    )
    .insert()
    .await
    .unwrap();
}

/// Says that EU house `id`'s days are condensed up to `day`, whether they are or not.
pub async fn condensed_through(id: u32, day: i64) {
    query!(
        "INSERT INTO auction_houses (region, house, condensed_through) VALUES ('eu', {id}, {day})
         ON CONFLICT (region, house) DO UPDATE SET condensed_through = excluded.condensed_through"
    )
    .insert()
    .await
    .unwrap();
}

/// Changes how low and high `item`'s median went on a condensed day in EU house `id`.
pub async fn median_ranged(id: u32, day: i64, item: u32, low: i64, high: i64) {
    query!(
        "UPDATE auction_daily SET low_price = {low}, max_price = {high}
         WHERE region = 'eu' AND house = {id} AND day = {day} AND item = {item}"
    )
    .update()
    .await
    .unwrap();
}

// Rankings

pub async fn ranking(region: Region) -> Option<StoredRanking> {
    StoredRanking::of(region).await.unwrap()
}

pub async fn store_ranking(region: Region, ranking: &StoredRanking, at: i64) {
    ranking.store(region, at).await.unwrap();
}

/// Ranks `region`'s overview again if its data changed; whether it did.
pub async fn refresh_ranking(region: Region) -> bool {
    rankings::refresh(region).await.unwrap()
}
