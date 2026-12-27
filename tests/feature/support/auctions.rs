//! The auction houses: following them a step at a time, and prices to look at.

use laravel::time::Timestamp;
use zesquad::models::AuctionHouse;
use zesquad::services::archive::Archive;
use zesquad::services::auctions::AuctionFollower;
use zesquad_core::auctions::{DAY, House, ItemPrices, Snapshot};
use zesquad_core::sales::{Listing, TimeLeft};
use zesquad_core::time_of_day::Zone;

use super::*;

/// The followed house `id` of `region`.
pub fn house(region: Region, id: u32) -> House {
    zesquad_core::auctions::followed()
        .find(|h| h.region == region && h.id == id)
        .unwrap()
}

/// Follows every house once, as each minute's tick does.
pub async fn follow(app: &Application) {
    app.tick("follow-auctions").await.unwrap();
}

/// Fetches one house as if it were `now`.
pub async fn update(app: &Application, house: House, now: i64) {
    let follower = app.resolve::<AuctionFollower>().await;
    let mut house = AuctionHouse::of(house).await.unwrap();

    app.travel_to(Timestamp::from_second(now).unwrap());
    follower.update(&mut house).await.unwrap();
    app.travel_back();
}

/// Asks about the items seen that aren't known yet, and their icons.
pub async fn learn_items(app: &Application) {
    let follower = app.resolve::<AuctionFollower>().await;

    follower.learn_items().await.unwrap();
    follower.learn_icons().await.unwrap();
}

/// Uploads the archived dumps that wait; how many there were.
pub async fn upload(app: &Application) -> laravel::Result<usize> {
    app.resolve::<Archive>().await.upload().await
}

/// Stores a snapshot of EU `house` now with each item's lowest and median price at `price`.
pub async fn seed_house(house: u32, prices: &[(u32, u64)]) {
    seed_house_at(house, db::now(), prices).await;
}

/// [`seed_house`], taken at `at`.
pub async fn seed_house_at(id: u32, at: i64, prices: &[(u32, u64)]) {
    let items = prices
        .iter()
        .map(|&(item, price)| ItemPrices {
            item,
            min_price: price,
            median_price: price,
            quantity: 10,
            auctions: 3,
        })
        .collect();
    store_snapshot(id, at, items).await;

    let listings: Vec<_> = prices
        .iter()
        .map(|&(item, price)| (item, price, 10))
        .collect();
    seed_listings(id, at, &listings).await;
}

/// Stores a snapshot of EU house `id`, unlike any other.
async fn store_snapshot(id: u32, at: i64, items: Vec<ItemPrices>) {
    let snapshot = Snapshot {
        items,
        fingerprint: u64::try_from(at).unwrap() + u64::from(id),
    };

    db::store_snapshot(Region::Eu, id, at, &snapshot).await;
}

/// Adds listings, `(item, copper each, units)`, to EU `house`'s last dumps, made at `taken`:
/// what crafts are priced from.
pub async fn seed_listings(house: u32, taken: i64, offers: &[(u32, u64, u64)]) {
    let mut listings = db::listings(house).await;
    let next = listings.iter().map(|l| l.id).max().unwrap_or(0);
    listings.extend(
        offers
            .iter()
            .zip(1..)
            .map(|(&(item, price, quantity), n)| Listing {
                id: next + n,
                item,
                quantity,
                unit_price: Some(price),
                time_left: TimeLeft::default(),
                commodity: true,
            }),
    );

    db::keep_listings(house, taken, &listings).await;
}

/// Six days of hourly snapshots in EU Horde `PvP` up to `today`, on the hour: 2589's lowest
/// listing is 1s, but 80c at 04:00 CET; Light Leather's (2318) is 10s, but 8s at 22:00 US
/// Eastern, so each zone has a dip of its own whatever the daylight saving in the week. Each
/// hour compared with the one before: 1 of 2589 sold an hour (enough not to be a thin market),
/// 3 in the hour to 05:00 CET, and the house selling 40 an hour, 100 in that one.
pub async fn seed_hours(today: i64) {
    let prices = |item, lowest| ItemPrices {
        item,
        min_price: lowest,
        median_price: 2 * lowest,
        quantity: 30,
        auctions: 6,
    };
    let (cet, et) = (Zone::get("cet").unwrap(), Zone::get("et").unwrap());
    for hour in 0..6 * 24 {
        let at = today - 6 * DAY + hour * 3_600;
        let cet = cet.day_hour(at).1;
        let et = et.day_hour(at).1;
        let items = vec![
            prices(2318, if et == 22 { 800 } else { 1_000 }),
            prices(2589, if cet == 4 { 80 } else { 100 }),
        ];
        store_snapshot(113, at, items).await;

        let (item, house) = if cet == 5 { (3, 97) } else { (1, 39) };
        for (id, sold) in [(2589, item), (2318, house)] {
            db::sold(113, at, id, sold, 1).await;
        }
        db::compared(113, at, Some(item + house)).await;
    }
}

/// For the overview: two whole days of hourly snapshots of EU Horde `PvP`, condensed as the sync
/// does (2589 goes from 1s to 4s 50c, Light Leather halves, 4306 jumps ninetyfold but its 30
/// on sale are in two auctions, one seller's whim, so it doesn't count), and EU's `PvE` houses
/// now, with 2589 five times dearer on the Horde side.
pub async fn seed_overview() {
    let price = |item, median, quantity, auctions| ItemPrices {
        item,
        min_price: median,
        median_price: median,
        quantity,
        auctions,
    };
    let now = db::now();
    let today = now.div_euclid(DAY) * DAY;
    for (day, prices) in [
        (
            today - 2 * DAY,
            [
                price(2589, 100, 30, 6),
                price(2318, 50, 40, 5),
                price(4306, 10, 30, 2),
            ],
        ),
        (
            today - DAY,
            [
                price(2589, 450, 30, 6),
                price(2318, 25, 40, 5),
                price(4306, 900, 30, 2),
            ],
        ),
    ] {
        for hour in 0..12 {
            let at = day + hour * 3_600;
            store_snapshot(113, at, prices.to_vec()).await;
            // A sale an hour of each: a dozen a day, enough to be a market.
            for item in [2589, 2318, 4306] {
                db::sold(113, at, item, 1, 10).await;
            }
        }
    }
    db::condense(Region::Eu, 113, now, 7).await;

    // EU Alliance PvE is a day behind: 4306 moved a lot there, but on an older day, so it
    // mustn't show among the last day's moves.
    let behind = today.div_euclid(DAY) - 2;
    for (day, median) in [(behind - 1, 10), (behind, 9_000)] {
        db::condensed_day(111, day, 4306, median).await;
    }
    db::condensed_through(111, behind).await;
    for (id, median) in [(111, 10), (114, 50)] {
        store_snapshot(id, now + 60, vec![price(2589, median, 60, 6)]).await;
        // Six hours compared before it, 2589 selling 2 an hour on both sides: 48 a day.
        for hour in 1..=6 {
            let at = now - hour * 3_600;
            db::compared(id, at, None).await;
            db::sold(id, at, 2589, 2, 20).await;
        }
    }
}

/// Puts `item` (named `name`) on sale in EU house 110 as `listings`, with six hours compared in
/// which buyers took two an hour, none dearer than `high`.
pub async fn list_for_selling(item: u32, name: &str, listings: &[Listing], high: u64) {
    db::know_item(item, name, None, json!({})).await;
    db::keep_listings(110, db::now(), listings).await;
    for hour in 1..=6 {
        let at = db::now() - hour * 3_600;
        db::compared(110, at, Some(2)).await;
        db::sold_up_to(110, at, item, 2, high).await;
    }
}
