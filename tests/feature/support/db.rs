//! The app's database, opened next to it, and the app's own code called on it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use laravel::time::Timestamp;
use zesquad::models::{AuctionHouse, Item, ItemCounts, PricePoint, Turnover};
use zesquad::services::rankings;
use zesquad_core::auctions::{House, ItemPrices, Snapshot};
use zesquad_core::sales::Sales;

use super::*;

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        .cast_signed()
}

pub async fn open(path: &Path) -> sqlx::SqlitePool {
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(path)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(5));
    sqlx::SqlitePool::connect_with(options).await.unwrap()
}

/// A squad as starting one stores it, and its id: `owner`'s and unlisted, or nobody's and open.
pub async fn create_squad(
    db: &sqlx::SqlitePool,
    name: &zesquad_core::SquadName,
    region: Region,
    owner: Option<i64>,
) -> sqlx::Result<String> {
    let id = zesquad_core::squad_id::encode(laravel::str::uuid().as_u128());
    let visibility = owner.map_or("open", |_| "unlisted");
    sqlx::query(
        "INSERT INTO squads (id, name, region, visibility, created_at) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(name.as_str())
    .bind(region.as_str())
    .bind(visibility)
    .bind(now())
    .execute(db)
    .await?;
    if let Some(owner) = owner {
        sqlx::query(
            "INSERT INTO squad_members (squad_id, user_id, role, joined_at)
             VALUES (?, ?, 'owner', ?)",
        )
        .bind(&id)
        .bind(owner)
        .bind(now())
        .execute(db)
        .await?;
    }

    Ok(id)
}

/// The app whose database file `db` has open.
fn app_of(db: &sqlx::SqlitePool) -> laravel::Application {
    let options = db.connect_options();
    let apps = APPS.lock().unwrap();
    apps[options.get_filename()].clone()
}

/// The apps made by [`super::app`], by their database file: what's called with a pool runs in
/// the one it belongs to.
static APPS: LazyLock<Mutex<HashMap<PathBuf, laravel::Application>>> =
    LazyLock::new(Mutex::default);

pub fn register(path: PathBuf, app: laravel::Application) {
    APPS.lock().unwrap().insert(path, app);
}

/// The followed house `id` of `region`.
pub fn house(region: Region, id: u32) -> House {
    zesquad_core::auctions::followed()
        .find(|h| h.region == region && h.id == id)
        .unwrap()
}

/// `at` as the database keeps times.
pub fn time(at: i64) -> String {
    let at = Timestamp::from_second(at).unwrap();
    format!("{at}").replace('Z', "+00:00")
}

/// The row id of the followed house `id` of `region`.
pub async fn house_row(db: &sqlx::SqlitePool, region: Region, id: u32) -> i64 {
    auction_house(db, region, id).await.unwrap().id
}

/// The id of EU `house`'s snapshot taken at `at`, stored without prices if there's none.
pub async fn snapshot_at(db: &sqlx::SqlitePool, house: u32, at: i64) -> i64 {
    let house = house_row(db, Region::Eu, house).await;
    sqlx::query(
        "INSERT OR IGNORE INTO auction_snapshots (auction_house_id, taken_at, items_count)
         VALUES (?, ?, 1)",
    )
    .bind(house)
    .bind(time(at))
    .execute(db)
    .await
    .unwrap();
    sqlx::query_scalar(
        "SELECT id FROM auction_snapshots WHERE auction_house_id = ? AND taken_at = ?",
    )
    .bind(house)
    .bind(time(at))
    .fetch_one(db)
    .await
    .unwrap()
}

/// Notes that EU `house`'s snapshot at `at` was compared with one an hour before, and what the
/// whole house sold in between.
pub async fn compared(db: &sqlx::SqlitePool, house: u32, at: i64, sold: Option<i64>) {
    let snapshot = snapshot_at(db, house, at).await;
    sqlx::query("UPDATE auction_snapshots SET compared = 3600, sold = ? WHERE id = ?")
        .bind(sold)
        .bind(snapshot)
        .execute(db)
        .await
        .unwrap();
}

/// Records `(units, their value, the dearest)` of `item` sold in EU `house` up to its snapshot
/// at `at`.
pub async fn sale(
    db: &sqlx::SqlitePool,
    house: u32,
    at: i64,
    item: u32,
    (sold, value, high): (i64, i64, i64),
) {
    let snapshot = snapshot_at(db, house, at).await;
    sqlx::query(
        "INSERT INTO auction_sales (auction_snapshot_id, item_id, sold, value, high)
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind(snapshot)
    .bind(item)
    .bind(sold)
    .bind(value)
    .bind(high)
    .execute(db)
    .await
    .unwrap();
}

/// Puts `listings`, packed, in place of EU `house`'s last ones.
pub async fn replace_listings(db: &sqlx::SqlitePool, house: u32, taken: i64, listings: Vec<u8>) {
    sqlx::query(
        "INSERT OR REPLACE INTO auction_listings (auction_house_id, taken_at, listings)
         VALUES (?, ?, ?)",
    )
    .bind(house_row(db, Region::Eu, house).await)
    .bind(time(taken))
    .bind(listings)
    .execute(db)
    .await
    .unwrap();
}

/// Stores a snapshot as following the houses does; `true` when it was new.
pub async fn store_auctions(
    db: &sqlx::SqlitePool,
    region: Region,
    id: u32,
    at: i64,
    snapshot: &Snapshot,
) -> laravel::Result<bool> {
    store_auctions_with(db, region, id, at, snapshot, None).await
}

/// [`store_auctions`], with what its dumps add for estimating sales.
pub async fn store_auctions_with(
    db: &sqlx::SqlitePool,
    region: Region,
    id: u32,
    at: i64,
    snapshot: &Snapshot,
    turnover: Option<Turnover<'_>>,
) -> laravel::Result<bool> {
    app_of(db)
        .scope(async || {
            let mut house = AuctionHouse::of(house(region, id)).await?;
            house.store(at, snapshot, turnover).await
        })
        .await
}

pub async fn last_listings(
    db: &sqlx::SqlitePool,
    region: Region,
    id: u32,
) -> laravel::Result<Option<(i64, Vec<u8>)>> {
    let last = app_of(db)
        .scope(async || {
            let house = AuctionHouse::of(house(region, id)).await?;
            house.listings().first().await
        })
        .await?;
    Ok(last.map(|l| (l.taken_at.as_second(), l.listings)))
}

pub async fn condense_auctions(
    db: &sqlx::SqlitePool,
    region: Region,
    id: u32,
    now: i64,
    keep_days: i64,
) -> laravel::Result<()> {
    app_of(db)
        .scope(async || {
            let mut house = AuctionHouse::of(house(region, id)).await?;
            house.condense(now, keep_days).await
        })
        .await
}

pub async fn latest_snapshot_at(
    db: &sqlx::SqlitePool,
    region: Region,
    id: u32,
) -> laravel::Result<Option<i64>> {
    app_of(db)
        .scope(async || {
            let house = AuctionHouse::of(house(region, id)).await?;
            let latest = house.latest_snapshot().first().await?;
            Ok(latest.map(|latest| latest.taken_at.as_second()))
        })
        .await
}

pub async fn latest_auctions(
    db: &sqlx::SqlitePool,
    region: Region,
    id: u32,
) -> laravel::Result<Option<(i64, Vec<ItemPrices>)>> {
    app_of(db)
        .scope(async || {
            let house = AuctionHouse::of(house(region, id)).await?;
            match house.latest_snapshot().first().await? {
                Some(latest) => {
                    let prices = latest.prices().await?;
                    Ok(Some((latest.taken_at.as_second(), prices)))
                }
                None => Ok(None),
            }
        })
        .await
}

pub async fn sales_since(
    db: &sqlx::SqlitePool,
    region: Region,
    id: u32,
    items: Option<&[u32]>,
    since: i64,
) -> laravel::Result<Sales> {
    let house = house(region, id);
    app_of(db)
        .scope(async || AuctionHouse::of(house).await?.sales(since, items).await)
        .await
}

pub async fn price_series(
    db: &sqlx::SqlitePool,
    region: Region,
    id: u32,
    items: &[u32],
    since: i64,
) -> laravel::Result<Vec<PricePoint>> {
    app_of(db)
        .scope(async || {
            let house = AuctionHouse::of(house(region, id)).await?;
            house.series(items, since).await
        })
        .await
}

async fn auction_house(
    db: &sqlx::SqlitePool,
    region: Region,
    id: u32,
) -> laravel::Result<AuctionHouse> {
    app_of(db)
        .scope(async || AuctionHouse::of(house(region, id)).await)
        .await
}

pub async fn auctions_checked_at(
    db: &sqlx::SqlitePool,
    region: Region,
    id: u32,
) -> laravel::Result<Option<i64>> {
    let checked_at = auction_house(db, region, id).await?.checked_at;
    Ok(checked_at.map(Timestamp::as_second))
}

pub async fn auctions_failed(
    db: &sqlx::SqlitePool,
    region: Region,
    id: u32,
    at: i64,
    error: &str,
) -> laravel::Result<()> {
    let house = house_row(db, region, id).await;
    sqlx::query("UPDATE auction_houses SET checked_at = ?, error = ? WHERE id = ?")
        .bind(time(at))
        .bind(error)
        .bind(house)
        .execute(db)
        .await?;
    Ok(())
}

/// The `Last-Modified` of a house's dumps in its last stored snapshot.
#[derive(Debug, PartialEq, Eq)]
pub struct DumpsModified {
    pub items: Option<String>,
    pub commodities: Option<String>,
}

pub async fn auctions_modified(
    db: &sqlx::SqlitePool,
    region: Region,
    id: u32,
) -> laravel::Result<DumpsModified> {
    let house = auction_house(db, region, id).await?;
    Ok(DumpsModified {
        items: house.items_modified,
        commodities: house.commodities_modified,
    })
}

pub struct HouseStatus {
    pub checked_at: Option<i64>,
    pub error: Option<String>,
    pub snapshots: i64,
    pub first_at: Option<i64>,
    pub last_items: i64,
}

pub async fn house_status(
    db: &sqlx::SqlitePool,
    region: Region,
    id: u32,
) -> laravel::Result<HouseStatus> {
    let status = auction_house(db, region, id).await?;
    let snapshots: Vec<_> = app_of(db)
        .scope(async || status.snapshots().get().await)
        .await?;
    let first = snapshots.iter().min_by_key(|s| s.taken_at);
    let last = snapshots.iter().max_by_key(|s| s.taken_at);
    Ok(HouseStatus {
        checked_at: status.checked_at.map(Timestamp::as_second),
        error: status.error,
        snapshots: i64::try_from(snapshots.len()).unwrap(),
        first_at: first.map(|s| s.taken_at.as_second()),
        last_items: last.map_or(0, |s| s.items_count.cast_signed()),
    })
}

/// A condensed day, as stored.
#[derive(Debug, PartialEq, Eq, sqlx::FromRow)]
pub struct Day {
    pub min_price: i64,
    pub median_price: i64,
    pub low_price: i64,
    pub max_price: i64,
    pub quantity: i64,
    pub snapshots: i64,
    pub auctions: i64,
}

pub async fn daily_auctions(
    db: &sqlx::SqlitePool,
    region: Region,
    id: u32,
    day: i64,
) -> sqlx::Result<Vec<Day>> {
    sqlx::query_as(
        "SELECT min_price, median_price, low_price, max_price, quantity, snapshots, auctions
         FROM auction_day_prices JOIN auction_days ON auction_days.id = auction_day_id
         WHERE auction_house_id = ? AND day = ? ORDER BY item_id",
    )
    .bind(house_row(db, region, id).await)
    .bind(day)
    .fetch_all(db)
    .await
}

pub async fn item_counts(db: &sqlx::SqlitePool) -> laravel::Result<ItemCounts> {
    app_of(db).scope(Item::counts).await
}

pub async fn item_name(db: &sqlx::SqlitePool, id: u32) -> laravel::Result<Option<String>> {
    let item = app_of(db).scope(async || Item::find(id).await).await?;
    Ok(item.and_then(|i| i.name))
}

/// A region's stored ranking, as in the database.
#[derive(Clone, Debug, PartialEq, Eq, sqlx::FromRow)]
pub struct StoredRanking {
    pub version: i64,
    pub source: String,
    /// JSON.
    pub ranked: String,
}

pub async fn ranking(
    db: &sqlx::SqlitePool,
    region: Region,
) -> laravel::Result<Option<StoredRanking>> {
    let ranking =
        sqlx::query_as("SELECT version, source, ranked FROM auction_rankings WHERE region = ?")
            .bind(region.as_str())
            .fetch_optional(db)
            .await?;
    Ok(ranking)
}

pub async fn store_ranking(
    db: &sqlx::SqlitePool,
    region: Region,
    ranking: &StoredRanking,
) -> laravel::Result<()> {
    sqlx::query("UPDATE auction_rankings SET version = ?, source = ?, ranked = ? WHERE region = ?")
        .bind(ranking.version)
        .bind(&ranking.source)
        .bind(&ranking.ranked)
        .bind(region.as_str())
        .execute(db)
        .await?;
    Ok(())
}

/// Ranks `region`'s overview again if its data changed; whether it did.
pub async fn refresh_ranking(db: &sqlx::SqlitePool, region: Region) -> laravel::Result<bool> {
    app_of(db)
        .scope(async || rankings::refresh(region).await)
        .await
}
