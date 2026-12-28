//! The database, for what no page shows or no form sets. This is the only file of the tests that
//! knows tables, columns and how models are stored: a helper is named for what it means.

use std::collections::BTreeMap;

use laravel::db::{col, table};
use laravel::model::{JoinRow, create, joined, update};
use laravel::time::Timestamp;
use zesquad::models::{
    ArmoryCharacter, ArmoryRender, AuctionDay, AuctionDayPrice, AuctionHouse, AuctionListings,
    AuctionPrice, AuctionRanking, AuctionSale, AuctionSnapshot, Character, Item, ItemCounts,
    PricePoint, Squad, Tag, Text, Turnover, User,
};
use zesquad::services::rankings;
use zesquad_core::auctions::{ItemPrices, Snapshot};
use zesquad_core::refresh::Status;
use zesquad_core::sales::{Listing, Sales};
use zesquad_core::{CharacterName, SquadName};

use super::*;

pub use zesquad_core::access::{Role, Visibility};

/// The app's time, in seconds.
pub fn now() -> i64 {
    laravel::now().timestamp().as_second()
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
    format!("/s/{}", squad.id)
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
    assert!(squad(path).await.admit(user).await.unwrap());
}

/// Has `user` join by an invite link that's reset after it was found to work. Whether they're in.
pub async fn join_while_reset(path: &str, user: &User) -> bool {
    let invited = squad(path).await;
    squad(path).await.reset_invite().await.unwrap();

    invited.admit(user).await.unwrap()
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

/// The character with this key (`name-surname`), as the Armory knows it.
pub async fn armory_character(key: &str) -> ArmoryCharacter {
    ArmoryCharacter::first_where(ArmoryCharacter::key.eq(key))
        .await
        .unwrap()
        .unwrap()
}

/// The membership of the one character called `name`.
pub async fn character(name: &str) -> Character {
    Character::first_where(Character::name.eq(name))
        .await
        .unwrap()
        .unwrap()
}

/// Everything the queue keeps of jobs waiting and failed: payloads and errors.
pub async fn queued() -> Vec<String> {
    let waiting = table("jobs").pluck::<String>("payload").await.unwrap();
    let failed = table("failed_jobs")
        .select([col("payload"), col("error")])
        .get::<(String, String)>()
        .await
        .unwrap();

    waiting
        .into_iter()
        .chain(failed.into_iter().map(|(payload, error)| payload + &error))
        .collect()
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
    Item::query()
        .order_by(Item::id)
        .pluck(Item::id)
        .await
        .unwrap()
}

/// Stores an item as Forever's item data has it, with the numbers `document` has of it. With a
/// `subclass` it's a trade good.
pub async fn know_item(id: u32, name: &str, subclass: Option<u32>, document: serde_json::Value) {
    let number = |field: &str| document[field].as_u64();
    let level = number("level").map(|level| u32::try_from(level).unwrap());
    let (price, quantity) = (number("purchase_price"), number("purchase_quantity"));
    let mut item = Item::factory().named(id, name);
    if let Some(subclass) = subclass {
        item = item.trade_good(subclass);
    }

    item.state(move |item, _| {
        item.level(level)
            .purchase_price(price)
            .purchase_quantity(quantity)
    })
    .create()
    .await
    .unwrap();
}

pub async fn set_icon(item: u32, icon: u32) {
    let mut item = Item::find(item).await.unwrap().expect("an item");

    update!(item { icon }).await.unwrap();
}

pub async fn item_counts() -> ItemCounts {
    Item::counts().await.unwrap()
}

pub async fn item_name(id: u32) -> Option<String> {
    Item::find(id).await.unwrap()?.name
}

/// An item with its document.
pub async fn item(id: u32) -> Item {
    Item::query()
        .with(Item::document)
        .find_or_fail(id)
        .await
        .unwrap()
}

// Auction houses: snapshots

fn time(at: i64) -> Timestamp {
    Timestamp::from_second(at).unwrap()
}

/// The followed house `id` of `region`.
async fn house(region: Region, id: u32) -> AuctionHouse {
    AuctionHouse::of(auctions::house(region, id)).await.unwrap()
}

/// EU house `id`'s snapshot at `at`, made without prices if there's none.
async fn snapshot(id: u32, at: i64) -> AuctionSnapshot {
    let house = house(Region::Eu, id).await;

    AuctionSnapshot::first_or_create(
        AuctionSnapshot::auction_house_id.eq(house.id) & AuctionSnapshot::taken_at.eq(time(at)),
        create!(AuctionSnapshot { items_count: 1, .. }),
    )
    .await
    .unwrap()
}

/// Stores a snapshot as following the houses does; `true` when it was new.
pub async fn store_snapshot(region: Region, id: u32, at: i64, snapshot: &Snapshot) -> bool {
    let mut house = house(region, id).await;

    house.store(at, snapshot, None).await.unwrap()
}

/// [`store_snapshot`], with the packed listings of its dumps, made at `taken_at`, and what sold
/// since the last ones.
pub async fn store_compared_snapshot(
    region: Region,
    id: u32,
    at: i64,
    snapshot: &Snapshot,
    (taken_at, listings): (i64, Vec<u8>),
    sales: Option<&Sales>,
) -> bool {
    let mut house = house(region, id).await;
    let turnover = Turnover {
        taken_at,
        listings,
        sales,
    };

    house.store(at, snapshot, Some(turnover)).await.unwrap()
}

/// When a house's latest snapshot with any items was taken.
pub async fn latest_snapshot_at(region: Region, id: u32) -> Option<i64> {
    let house = house(region, id).await;
    let latest = house.latest(None).await.unwrap()?;

    Some(latest.taken_at.as_second())
}

pub async fn latest_snapshot(region: Region, id: u32) -> Option<(i64, Vec<ItemPrices>)> {
    let house = house(region, id).await;
    let latest = house.latest(None).await.unwrap()?;

    Some((latest.taken_at.as_second(), latest.prices().await.unwrap()))
}

/// `items`' prices in the snapshots since `since`.
pub async fn price_series(region: Region, id: u32, items: &[u32], since: i64) -> Vec<PricePoint> {
    let house = house(region, id).await;

    house.series(items, since).await.unwrap()
}

/// Prices kept in all snapshots, and the snapshots there are.
pub async fn snapshots_left() -> (u64, u64) {
    let prices = table(AuctionPrice::TABLE).count().await.unwrap();
    let snapshots = AuctionSnapshot::query().count().await.unwrap();

    (prices, snapshots)
}

/// As if EU house `id` was never followed before `at`.
pub async fn forget_snapshots_before(id: u32, at: i64) {
    let house = house(Region::Eu, id).await;

    house
        .snapshots()
        .filter(AuctionSnapshot::taken_at.lt(time(at)))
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
    pub snapshots: usize,
    pub first_at: Option<i64>,
    /// Items in the latest snapshot.
    pub last_items: u64,
}

pub async fn house_status(region: Region, id: u32) -> HouseStatus {
    let mut house = house(region, id).await;
    house
        .load(AuctionHouse::snapshots.query(|all| all.oldest(AuctionSnapshot::taken_at)))
        .await
        .unwrap();
    let (first, last) = (house.snapshots.first(), house.snapshots.last());

    HouseStatus {
        checked_at: house.checked_at.map(Timestamp::as_second),
        snapshots: house.snapshots.len(),
        first_at: first.map(|snapshot| snapshot.taken_at.as_second()),
        last_items: last.map_or(0, |snapshot| snapshot.items_count),
        error: house.error,
        modified: [house.items_modified, house.commodities_modified],
    }
}

/// Records that asking for a house failed.
pub async fn check_failed(region: Region, id: u32, at: i64, error: &str) {
    let mut house = house(region, id).await;

    update!(house {
        checked_at: time(at),
        error
    })
    .await
    .unwrap();
}

// Auction houses: listings and sales

/// When a house's kept listings were made, and them, packed.
pub async fn packed_listings(region: Region, id: u32) -> Option<(i64, Vec<u8>)> {
    let house = house(region, id).await;
    let last = house.listings().first().await.unwrap()?;

    Some((last.taken_at.as_second(), last.listings))
}

/// The listings kept of EU house `id`.
pub async fn listings(id: u32) -> Vec<Listing> {
    let house = house(Region::Eu, id).await;

    match house.listings().first().await.unwrap() {
        Some(last) => last.unpack().unwrap(),
        None => Vec::new(),
    }
}

/// Keeps `listings` as EU house `id`'s last dumps, made at `taken_at`.
pub async fn keep_listings(id: u32, taken_at: i64, listings: &[Listing]) {
    let house = house(Region::Eu, id).await;

    AuctionListings::update_or_create(
        AuctionListings::auction_house_id.eq(house.id),
        create!(AuctionListings {
            taken_at: time(taken_at),
            listings: AuctionListings::pack(listings).unwrap(),
            ..
        }),
    )
    .await
    .unwrap();
}

/// What sold in a house since `since`, of `items` or of everything.
pub async fn sales_since(region: Region, id: u32, items: Option<&[u32]>, since: i64) -> Sales {
    let house = house(region, id).await;

    house.sales(since, items).await.unwrap()
}

/// Records `n` of `item` sold for `value` in all in EU house `id`, in the hour up to `at`, none
/// with a price of its own.
pub async fn sold(id: u32, at: i64, item: u32, n: u64, value: u64) {
    add_sale(id, at, item, (n, value, 0)).await;
}

/// Records `n` of `item` sold in EU house `id` in the hour up to `at`, the dearest for `high`.
pub async fn sold_up_to(id: u32, at: i64, item: u32, n: u64, high: u64) {
    add_sale(id, at, item, (n, n * high, high)).await;
}

async fn add_sale(id: u32, at: i64, item: u32, (sold, value, high): (u64, u64, u64)) {
    let sale = joined!(AuctionSale { sold, value, high });

    snapshot(id, at)
        .await
        .sold_items()
        .attach((item, sale))
        .await
        .unwrap();
}

/// Forgets where `item` sold only `n` in an hour.
pub async fn forget_sales_of(item: u32, n: u64) {
    table(AuctionSale::TABLE)
        .filter(AuctionSale::item_id.eq(item) & AuctionSale::sold.eq(n))
        .delete()
        .await
        .unwrap();
}

/// Forgets everything that sold in EU house `id`.
pub async fn forget_house_sales(id: u32) {
    let mut house = house(Region::Eu, id).await;
    house
        .load((AuctionHouse::snapshots, AuctionHouse::days))
        .await
        .unwrap();

    for snapshot in &house.snapshots {
        snapshot.sold_items().sync([0_u32; 0]).await.unwrap();
    }
    for day in &house.days {
        day.sold_items().sync([0_u32; 0]).await.unwrap();
    }
}

/// Marks EU house `id`'s snapshot at `at`, making an empty one if there's none, as compared with
/// one an hour before, in which the house sold `sold` units.
pub async fn compared(id: u32, at: i64, sold: Option<u64>) {
    let mut snapshot = snapshot(id, at).await;

    update!(snapshot {
        compared: 3_600,
        sold
    })
    .await
    .unwrap();
}

/// Sales kept by the hour.
pub async fn hourly_sales_left() -> u64 {
    table(AuctionSale::TABLE).count().await.unwrap()
}

// Auction houses: days

/// Condenses a house's finished days and prunes what's older than `keep_days`.
pub async fn condense(region: Region, id: u32, now: i64, keep_days: i64) {
    let mut house = house(region, id).await;

    house.condense(now, keep_days).await.unwrap();
}

/// EU house `id`'s `day` (since the epoch), made without prices if there's none.
async fn day(id: u32, day: i64) -> AuctionDay {
    let house = house(Region::Eu, id).await;

    AuctionDay::first_or_create(
        AuctionDay::auction_house_id.eq(house.id) & AuctionDay::day.eq(day),
        create!(AuctionDay { .. }),
    )
    .await
    .unwrap()
}

/// The prices condensed on `day` (days since the epoch), by item.
pub async fn days(region: Region, id: u32, day: i64) -> Vec<AuctionDayPrice> {
    let house = house(region, id).await;
    let Some(day) = house
        .days()
        .with(AuctionDay::items.query(|items| items.order_by(Item::id)))
        .filter(AuctionDay::day.eq(day))
        .first()
        .await
        .unwrap()
    else {
        return Vec::new();
    };

    day.items.iter().map(|item| item.join.clone()).collect()
}

/// Every condensed day's sales: the day, the item, how many sold and for how much.
pub async fn daily_sales() -> Vec<(i64, u32, u64, u64)> {
    let days = AuctionDay::query()
        .with(AuctionDay::sold_items.query(|items| items.order_by(Item::id)))
        .order_by(AuctionDay::day)
        .get()
        .await
        .unwrap();

    days.iter()
        .flat_map(|day| {
            day.sold_items
                .iter()
                .map(|item| (day.day, item.id, item.join.sold, item.join.value))
        })
        .collect()
}

/// How many seconds of each condensed day were compared.
pub async fn compared_days() -> Vec<(i64, i64)> {
    let days = AuctionDay::query()
        .order_by(AuctionDay::day)
        .get()
        .await
        .unwrap();

    days.iter()
        .filter_map(|day| Some((day.day, day.compared?)))
        .collect()
}

/// Stores a condensed day of `item` in EU house `id`, at one price all day.
pub async fn condensed_day(id: u32, on: i64, item: u32, price: u64) {
    let row = joined!(AuctionDayPrice {
        min_price: price,
        median_price: price,
        low_price: price,
        max_price: price,
        quantity: 50,
        auctions: 6,
        snapshots: 24,
    });

    day(id, on).await.items().attach((item, row)).await.unwrap();
}

/// Says that EU house `id`'s days are condensed up to `day`, whether they are or not.
pub async fn condensed_through(id: u32, day: i64) {
    let mut house = house(Region::Eu, id).await;

    update!(house {
        condensed_through: day
    })
    .await
    .unwrap();
}

/// Changes how low and high `item`'s median went on a condensed day in EU house `id`.
pub async fn median_ranged(id: u32, on: i64, item: u32, low: u64, high: u64) {
    let range = joined!(AuctionDayPrice {
        low_price: low,
        max_price: high,
    });

    day(id, on)
        .await
        .items()
        .update_join_row(item, range)
        .await
        .unwrap();
}

// Rankings

pub async fn ranking(region: Region) -> Option<AuctionRanking> {
    AuctionRanking::first_where(AuctionRanking::region.eq(Text(region)))
        .await
        .unwrap()
}

/// Puts what `ranking` says in place of what's stored for its region.
pub async fn store_ranking(ranking: &AuctionRanking) {
    let mut stored = ranking.clone();
    stored.refresh().await.unwrap();

    update!(stored {
        version: ranking.version,
        source: &ranking.source,
        ranked: &ranking.ranked,
    })
    .await
    .unwrap();
}

/// Ranks `region`'s overview again if its data changed; whether it did.
pub async fn refresh_ranking(region: Region) -> bool {
    rankings::refresh(region).await.unwrap()
}
