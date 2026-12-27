//! The app's database, opened next to it, and the app's own code called on it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use zesquad::models::{
    AuctionDay, AuctionHouse, AuctionListings, AuctionSales, AuctionSnapshot, Item, ItemCounts,
    KnownItem, PricePoint, Turnover,
};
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
        "INSERT INTO squads (id, name, region, visibility, created_at, updated_at)
         VALUES (?, ?, ?, ?, datetime('now'), datetime('now'))",
    )
    .bind(&id)
    .bind(name.as_str())
    .bind(region.as_str())
    .bind(visibility)
    .execute(db)
    .await?;
    if let Some(owner) = owner {
        sqlx::query(
            "INSERT INTO squad_members (squad_id, user_id, role, created_at, updated_at)
             VALUES (?, ?, 'owner', datetime('now'), datetime('now'))",
        )
        .bind(&id)
        .bind(owner)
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
        .scope(async || AuctionSnapshot::store(house(region, id), at, snapshot, turnover).await)
        .await
}

pub async fn last_listings(
    db: &sqlx::SqlitePool,
    region: Region,
    id: u32,
) -> laravel::Result<Option<(i64, Vec<u8>)>> {
    let last = app_of(db)
        .scope(async || AuctionListings::last(house(region, id)).await)
        .await?;
    Ok(last.map(|l| (l.taken, l.listings)))
}

pub async fn condense_auctions(
    db: &sqlx::SqlitePool,
    region: Region,
    id: u32,
    now: i64,
    keep_days: i64,
) -> laravel::Result<()> {
    app_of(db)
        .scope(async || AuctionDay::condense(house(region, id), now, keep_days).await)
        .await
}

pub async fn latest_snapshot_at(
    db: &sqlx::SqlitePool,
    region: Region,
    id: u32,
) -> laravel::Result<Option<i64>> {
    app_of(db)
        .scope(async || AuctionSnapshot::latest_at(house(region, id)).await)
        .await
}

pub async fn latest_auctions(
    db: &sqlx::SqlitePool,
    region: Region,
    id: u32,
) -> laravel::Result<Option<(i64, Vec<ItemPrices>)>> {
    app_of(db)
        .scope(async || AuctionSnapshot::latest(house(region, id)).await)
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
        .scope(async || match items {
            Some(items) => AuctionSales::of_items(house, items, since).await,
            None => AuctionSales::since(house, since).await,
        })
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
        .scope(async || AuctionSnapshot::series(house(region, id), items, since).await)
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
    Ok(auction_house(db, region, id).await?.checked_at)
}

pub async fn auctions_failed(
    db: &sqlx::SqlitePool,
    region: Region,
    id: u32,
    at: i64,
    error: &str,
) -> laravel::Result<()> {
    app_of(db)
        .scope(async || AuctionHouse::checked(house(region, id), at, Some(error)).await)
        .await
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
    let kept = app_of(db)
        .scope(async || AuctionHouse::snapshots_kept(house(region, id)).await)
        .await?;
    Ok(HouseStatus {
        checked_at: status.checked_at,
        error: status.error,
        snapshots: kept.snapshots,
        first_at: kept.first_at,
        last_items: kept.last_items,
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
         FROM auction_daily WHERE region = ? AND house = ? AND day = ? ORDER BY item",
    )
    .bind(region.as_str())
    .bind(id)
    .bind(day)
    .fetch_all(db)
    .await
}

pub async fn item_counts(db: &sqlx::SqlitePool) -> laravel::Result<ItemCounts> {
    app_of(db).scope(Item::counts).await
}

pub async fn item_name(db: &sqlx::SqlitePool, id: u32) -> laravel::Result<Option<String>> {
    let item = app_of(db).scope(async || KnownItem::find(id).await).await?;
    Ok(item.map(|i| i.name))
}

pub use zesquad::models::AuctionRanking as StoredRanking;

pub async fn ranking(
    db: &sqlx::SqlitePool,
    region: Region,
) -> laravel::Result<Option<StoredRanking>> {
    app_of(db)
        .scope(async || StoredRanking::of(region).await)
        .await
}

pub async fn store_ranking(
    db: &sqlx::SqlitePool,
    region: Region,
    ranking: &StoredRanking,
    at: i64,
) -> laravel::Result<()> {
    app_of(db)
        .scope(async || ranking.store(region, at).await)
        .await
}

/// Ranks `region`'s overview again if its data changed; whether it did.
pub async fn refresh_ranking(db: &sqlx::SqlitePool, region: Region) -> laravel::Result<bool> {
    app_of(db)
        .scope(async || rankings::refresh(region).await)
        .await
}
