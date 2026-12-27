//! How the houses' snapshots are kept, condensed and pruned.

use zesquad::models::PricePoint;
use zesquad_core::auctions::{DAY, ItemPrices, Snapshot};
use zesquad_core::sales::{ItemSales, Sales};

use crate::support::*;

/// Sales without a dearest unit, as summed.
fn sold(item: u32, sold: u64, value: u64) -> ItemSales {
    ItemSales {
        item,
        sold,
        value,
        high: 0,
    }
}

fn snapshot(fingerprint: u64, median: u64) -> Snapshot {
    Snapshot {
        items: vec![ItemPrices {
            item: 2589,
            min_price: median / 2,
            median_price: median,
            quantity: 10,
            auctions: 2,
        }],
        fingerprint,
    }
}

#[laravel::test]
async fn unchanged_dumps_are_not_stored_twice(_app: Application) {
    assert!(db::store_snapshot(Region::Eu, 110, 100, &snapshot(1, 10)).await);
    assert!(!db::store_snapshot(Region::Eu, 110, 200, &snapshot(1, 10)).await);
    assert_eq!(
        db::house_status(Region::Eu, 110).await.checked_at,
        Some(200)
    );
    let (at, _) = db::latest_snapshot(Region::Eu, 110).await.unwrap();
    assert_eq!(at, 100, "the repeat isn't a new snapshot");
    assert!(db::store_snapshot(Region::Eu, 110, 300, &snapshot(2, 10)).await);
    // Same auctions in another house or region are that house's own.
    assert!(db::store_snapshot(Region::Us, 110, 300, &snapshot(2, 10)).await);
    assert_eq!(db::latest_snapshot(Region::Eu, 111).await, None);
}

#[laravel::test]
async fn failures_keep_the_snapshots(_app: Application) {
    db::store_snapshot(Region::Eu, 110, 100, &snapshot(1, 10)).await;
    db::check_failed(Region::Eu, 110, 200, "503").await;
    assert_eq!(
        db::house_status(Region::Eu, 110).await.checked_at,
        Some(200)
    );
    assert!(db::latest_snapshot(Region::Eu, 110).await.is_some());
    // The fingerprint survives a failure, so the same dump afterwards isn't stored again.
    assert!(!db::store_snapshot(Region::Eu, 110, 300, &snapshot(1, 10)).await);
}

#[laravel::test]
async fn finished_days_are_condensed_and_old_snapshots_pruned(_app: Application) {
    let first_day = 20_000 * DAY;
    // Day 0: three snapshots; day 1: one.
    for (i, (at, median)) in [
        (first_day, 100),
        (first_day + 3600, 140),
        (first_day + 7200, 120),
        (first_day + DAY, 90),
    ]
    .into_iter()
    .enumerate()
    {
        db::store_snapshot(Region::Eu, 110, at, &snapshot(i as u64, median)).await;
    }

    // During day 1, only day 0 is finished.
    db::condense(Region::Eu, 110, first_day + DAY + 60, 7).await;
    let days = db::days(Region::Eu, 110, 20_000).await;
    assert_eq!(days.len(), 1);
    assert_eq!(
        (
            days[0].min_price,
            days[0].median_price,
            days[0].max_price,
            days[0].snapshots,
            days[0].auctions
        ),
        (50, 120, 140, 3, Some(2))
    );
    assert_eq!(db::days(Region::Eu, 110, 20_001).await, []);

    // A week on, day 0's snapshots go; day 1 is condensed on the way, and its snapshots
    // stay while they're within the week.
    db::condense(Region::Eu, 110, first_day + 8 * DAY, 7).await;
    assert_eq!(db::days(Region::Eu, 110, 20_001).await.len(), 1);
    assert_eq!(
        db::snapshots_left().await,
        (1, 1),
        "snapshot times are pruned with the snapshots"
    );
    assert_eq!(db::days(Region::Eu, 110, 20_000).await.len(), 1);
}

#[laravel::test]
async fn sales_are_kept_with_their_snapshot_then_condensed(_app: Application) {
    let first_day = 20_000 * DAY;
    // Day 0: the first snapshot (nothing to compare), then two compared an hour apart;
    // day 1: one more.
    let rounds = [
        (first_day, None),
        (first_day + 3_600, Some(vec![sold(2589, 4, 40)])),
        (
            first_day + 7_200,
            Some(vec![sold(2589, 2, 30), sold(4306, 1, 150)]),
        ),
        (first_day + DAY, Some(vec![sold(2589, 1, 10)])),
    ];
    for (i, (at, items)) in rounds.into_iter().enumerate() {
        let sales = items.map(|items| Sales {
            seconds: 3_600,
            items,
        });
        let listings = (at - 60, vec![u8::try_from(i).unwrap()]);
        let snapshot = snapshot(i as u64, 10);
        db::store_compared_snapshot(Region::Eu, 110, at, &snapshot, listings, sales.as_ref()).await;
    }
    // The last listings are kept for the next dumps.
    assert_eq!(
        db::packed_listings(Region::Eu, 110).await,
        Some((first_day + DAY - 60, vec![3]))
    );
    // A repeat of the last auctions keeps nothing new.
    let sales = Sales {
        seconds: 3_600,
        items: vec![sold(2589, 99, 990)],
    };
    let stored = db::store_compared_snapshot(
        Region::Eu,
        110,
        first_day + DAY + 3_600,
        &snapshot(3, 10),
        (first_day + DAY + 3_540, vec![9]),
        Some(&sales),
    )
    .await;
    assert!(!stored);
    assert_eq!(
        db::packed_listings(Region::Eu, 110).await,
        Some((first_day + DAY - 60, vec![3]))
    );

    // Day 0's sales, summed, over the two hours compared; other houses have none.
    let since = async |house, items: Option<&[u32]>| {
        db::sales_since(Region::Eu, house, items, first_day).await
    };
    let first = since(110, None).await;
    assert_eq!(first.seconds, 3 * 3_600);
    assert_eq!(first.items, [sold(2589, 7, 80), sold(4306, 1, 150)]);
    let only = since(110, Some(&[4306])).await;
    assert_eq!(only.items, [sold(4306, 1, 150)]);
    assert_eq!(since(111, None).await, Sales::default());

    // Condensed by day, and pruned with the snapshots a week on.
    db::condense(Region::Eu, 110, first_day + 8 * DAY, 7).await;
    assert_eq!(
        db::daily_sales().await,
        [
            (20_000, 2589, 6, 70),
            (20_000, 4306, 1, 150),
            (20_001, 2589, 1, 10)
        ]
    );
    assert_eq!(
        db::compared_days().await,
        [(20_000, 7_200), (20_001, 3_600)]
    );
    assert_eq!(
        db::hourly_sales_left().await,
        1,
        "day 1's stay within the week"
    );
}

#[laravel::test]
async fn price_series_and_status_over_the_snapshots_kept(_app: Application) {
    assert_eq!(db::house_status(Region::Eu, 110).await.snapshots, 0);
    for (i, (at, median)) in [(100, 10), (200, 30), (300, 23)].into_iter().enumerate() {
        db::store_snapshot(Region::Eu, 110, at, &snapshot(i as u64, median)).await;
    }
    let series = db::price_series(Region::Eu, 110, &[2589, 999], 200).await;
    assert_eq!(
        series,
        [
            PricePoint {
                item: 2589,
                at: 200,
                median: 30
            },
            PricePoint {
                item: 2589,
                at: 300,
                median: 23
            },
        ],
        "items not on sale are left out"
    );
    assert_eq!(db::price_series(Region::Eu, 110, &[2589], 0).await.len(), 3);
    assert_eq!(db::price_series(Region::Eu, 111, &[2589], 0).await, []);

    let status = db::house_status(Region::Eu, 110).await;
    assert_eq!(
        (
            status.snapshots,
            status.first_at,
            db::latest_snapshot_at(Region::Eu, 110).await,
            status.last_items
        ),
        (3, Some(100), Some(300), 1)
    );
    assert_eq!(status.checked_at, Some(300));
}

#[laravel::test]
async fn snapshots_are_only_pruned_once_condensed(_app: Application) {
    let first_day = 20_000 * DAY;
    db::store_snapshot(Region::Eu, 110, first_day, &snapshot(1, 10)).await;
    // Nothing condensed for this house yet and today is day 0: nothing goes.
    db::condense(Region::Eu, 110, first_day + 60, 0).await;
    assert!(db::latest_snapshot(Region::Eu, 110).await.is_some());
}
