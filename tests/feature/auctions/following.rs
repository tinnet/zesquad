use laravel::storage::FakeDisk;
use laravel::stream::TryStreamExt;

use crate::support::*;

#[laravel::test(app = with_auctions)]
async fn auction_prices_are_followed_in_eu_and_us(app: Application) {
    use zesquad_core::auctions::ItemPrices;

    let services = Services::fake();
    auctions::follow(&app).await;
    let followed = [110, 111, 113, 114];
    for region in [Region::Eu, Region::Us] {
        for house in followed {
            let checked = db::house_status(region, house).await.checked_at;
            assert!(checked.is_some(), "{region} {house} gets checked");
        }
    }

    // Items and commodities make one snapshot of the house.
    for region in [Region::Eu, Region::Us] {
        let (_, prices) = db::latest_snapshot(region, 110).await.unwrap();
        let ids: Vec<u32> = prices.iter().map(|p| p.item).collect();
        assert_eq!(ids, [2318, 2589, 2592, 4306, 11208, 19019], "{region}");
        assert_eq!(
            prices[1],
            ItemPrices {
                item: 2589,
                min_price: 10,
                median_price: 10,
                quantity: 26,
                auctions: 3
            }
        );
    }
    // Empty houses have nothing to show; a house that's down doesn't stop the others.
    assert_eq!(db::latest_snapshot(Region::Eu, 114).await, None);
    assert_eq!(db::latest_snapshot(Region::Us, 111).await, None);

    let mut requests = services.dump_requests();
    requests.sort();
    assert!(requests.contains(&"us/114/commodities".to_owned()));
    assert!(
        !requests.contains(&"us/111/commodities".to_owned()),
        "stops at the failure"
    );
    assert!(
        requests.iter().all(|r| !r.starts_with("tw/")),
        "Taiwan isn't followed"
    );
    assert!(
        requests
            .iter()
            .all(|r| ["110", "111", "113", "114"].contains(&&r[3..6])),
        "only the followed houses: {requests:?}"
    );
    assert_eq!(
        requests.len(),
        15,
        "both dumps of each house, once: {requests:?}"
    );

    // The page shows the collecting, and a search the prices.
    let page = app.page("/auctions").await;
    for shown in ["house 110", "503 Service Unavailable"] {
        assert!(page.contains(shown), "missing {shown:?} in {page}");
    }
    let page = app
        .page_after_work("/auctions?q=light", "Light Leather")
        .await;
    for shown in [
        "Europe",
        "Americas",
        "Alliance PvP",
        "Horde PvE",
        // 45 copper, shown with a coin.
        "<span class=\"coin copper\">45<span class=\"visually-hidden\">c</span></span>",
        "7 days: average 45c, lowest 45c, highest 45c, 1 snapshots",
        "no data",
    ] {
        assert!(page.contains(shown), "missing {shown:?} in {page}");
    }
    assert!(!page.contains("collection is off"));
    // One snapshot so far: no line to draw, no range to give.
    assert!(!page.contains("<svg class=\"spark\""));
    assert!(!page.contains(r#"class="sub range""#));

    // How collecting goes is folded away, but says when a house is failing (US 111 is down).
    assert!(
        page.contains(r#"<details class="collecting">"#),
        "closed by default"
    );
    assert!(page.contains(r#"<span class="error">· 1 house failing</span></summary>"#));
}

#[laravel::test(app = with_auctions)]
async fn items_seen_at_auction_get_their_details(app: Application) {
    let services = Services::fake();
    auctions::follow(&app).await;
    let summary = "Item details: 5 of 6 known (4 from Forever's item data, 1 from Classic's), 1 in neither, 5 with icons.";
    app.page_after_work("/auctions", summary).await;

    assert_eq!(db::item_name(2318).await.as_deref(), Some("Light Leather"));
    assert_eq!(
        db::item_name(2589).await.as_deref(),
        Some("Made-up Item 2589"),
        "from Classic's item data"
    );
    assert_eq!(db::item_name(19019).await, None);

    // What queries need has columns; the document is kept beside them.
    let leather = db::item(2318).await;
    assert_eq!((leather.level, leather.buy_price()), (Some(10), Some(60)));
    let document = leather.document.as_ref().unwrap();
    assert_eq!(document.body["required_level"], 0);
    assert!(db::item(19019).await.document.is_none());

    // Classic's is only asked when Forever's doesn't have it, and each item only once.
    let mut requests = services.item_lookups();
    requests.sort();
    assert_eq!(
        requests,
        [
            "static-classic1x-eu/19019",
            "static-classic1x-eu/2589",
            "static-forever-eu/11208",
            "static-forever-eu/19019",
            "static-forever-eu/2318",
            "static-forever-eu/2589",
            "static-forever-eu/2592",
            "static-forever-eu/4306",
        ]
    );
}

#[laravel::test(app = with_auctions)]
async fn battle_net_is_left_alone_for_as_long_as_a_429_asks(app: Application) {
    let services = Services::fake();
    let eu = |id| auctions::house(Region::Eu, id);
    auctions::update(&app, eu(110), 1_000).await;
    let item_requests = || services.item_lookups().len();
    let dump_requests = || services.dump_requests().len();
    let media_requests = || services.media_lookups();

    // A 429 ends the round after one request, and the item isn't marked as failed.
    services.world().items_limited = true;
    auctions::learn_items(&app).await;
    assert_eq!(item_requests(), 1);
    assert_eq!(media_requests(), 0, "icons wait too");
    assert_eq!(db::item_counts().await.failed, 0);

    // Until the Retry-After has passed nothing at all is sent, dumps included.
    services.world().items_limited = false;
    auctions::learn_items(&app).await;
    assert_eq!(item_requests(), 1, "no item lookups while paused");
    assert_eq!(media_requests(), 0, "no icon lookups while paused");
    let dumps = dump_requests();
    auctions::update(&app, eu(113), 2_000).await;
    assert_eq!(dump_requests(), dumps, "no dumps while paused");
    let status = db::house_status(Region::Eu, 113).await;
    assert!(status.error.unwrap().contains("429"));
    assert_eq!(db::item_counts().await.forever, 0);

    // Then lookups carry on where they stopped.
    app.travel(2.seconds());
    auctions::learn_items(&app).await;
    let counts = db::item_counts().await;
    assert_eq!((counts.forever, counts.classic, counts.missing), (4, 1, 1));
    assert_eq!(media_requests(), 6, "each item's icon, once");
    assert_eq!(counts.icons, 5);
}

#[laravel::test(app = with_auctions)]
async fn followed_auction_dumps_are_archived(app: Application) {
    let services = Services::fake();
    auctions::follow(&app).await;
    // Every dump fetched is uploaded after the round; US 111 is down.
    background_work().await;
    let archived = files(&services.bucket).await;
    assert_eq!(archived.len(), 14, "{archived:?}");
    assert!(
        archived.contains(&"us/110/2026-11-20/20261120T202348Z-items.json.zst".to_owned()),
        "{archived:?}"
    );
    assert!(!archived.iter().any(|k| k.starts_with("us/111/")));
}

#[laravel::test(app = with_auctions)]
async fn new_auction_dumps_are_archived_until_uploaded(app: Application) {
    let services = Services::fake();
    let (waiting, bucket) = (&services.waiting, &services.bucket);
    let eu = |id| auctions::house(Region::Eu, id);

    // Each new dump is kept as sent, named by its Last-Modified, until it's uploaded.
    auctions::update(&app, eu(110), 1_000).await;
    let items = "eu/110/2026-11-20/20261120T202348Z-items.json.zst";
    let commodities = "eu/110/2026-11-20/20261120T202348Z-commodities.json.zst";
    assert_eq!(
        unzstd(&waiting.get(items).await.unwrap()),
        fixture("auctions")
    );
    assert_eq!(
        unzstd(&waiting.get(commodities).await.unwrap()),
        fixture("commodities")
    );

    // While the bucket is down, they wait. A file where their folder goes makes it fail.
    bucket.put("eu", "in the way").await.unwrap();
    assert!(auctions::upload(&app).await.is_err());
    waiting.assert_exists(items).await;
    assert_eq!(files(bucket).await, ["eu"]);

    // Then they're uploaded and removed, day folder and all.
    bucket.delete("eu").await.unwrap();
    assert_eq!(auctions::upload(&app).await.unwrap(), 2);
    waiting.assert_missing(items).await;
    waiting.assert_missing(commodities).await;
    assert!(!waiting.exists("eu/110/2026-11-20").await.unwrap());
    assert_eq!(
        unzstd(&bucket.get(items).await.unwrap()),
        fixture("auctions")
    );
    assert_eq!(files(bucket).await.len(), 2);

    // A dump that hasn't changed isn't kept again.
    auctions::update(&app, eu(110), 2_000).await;
    assert_eq!(auctions::upload(&app).await.unwrap(), 0);

    // Nor one only fetched again to complete a snapshot: when only EU 113's commodities
    // changed, only they are new.
    auctions::update(&app, eu(113), 1_000).await;
    assert_eq!(auctions::upload(&app).await.unwrap(), 2);
    auctions::update(&app, eu(113), 2_000).await;
    let changed = "eu/113/2026-11-20/20261120T212348Z-commodities.json.zst";
    waiting.assert_exists(changed).await;
    let unchanged = "eu/113/2026-11-20/20261120T202348Z-items.json.zst";
    waiting.assert_missing(unchanged).await;
    assert_eq!(auctions::upload(&app).await.unwrap(), 1);
    assert_eq!(
        files(bucket).await,
        [
            "eu/110/2026-11-20/20261120T202348Z-commodities.json.zst",
            "eu/110/2026-11-20/20261120T202348Z-items.json.zst",
            "eu/113/2026-11-20/20261120T202348Z-items.json.zst",
            "eu/113/2026-11-20/20261120T212348Z-commodities.json.zst",
        ]
    );
    assert_eq!(auctions::upload(&app).await.unwrap(), 0, "nothing left");
}

/// A dump as archived: zstd-compressed JSON.
fn unzstd(bytes: &[u8]) -> String {
    String::from_utf8(zstd::decode_all(bytes).unwrap()).unwrap()
}

/// Every file on `disk`, in order.
async fn files(disk: &FakeDisk) -> Vec<String> {
    let mut files: Vec<String> = disk.all_files("").try_collect().await.unwrap();
    files.sort();

    files
}

#[laravel::test(app = with_auctions)]
async fn unchanged_auction_dumps_are_not_downloaded_again(app: Application) {
    let services = Services::fake();
    let eu = |id| auctions::house(Region::Eu, id);
    let mut seen = 0;
    let mut requests = || {
        let new = services.dump_requests().split_off(seen);
        seen += new.len();
        new
    };

    // The first time, both dumps are fetched plainly and their Last-Modified kept.
    auctions::update(&app, eu(110), 1_000).await;
    assert_eq!(requests(), ["eu/110", "eu/110/commodities"]);
    assert_eq!(
        db::house_status(Region::Eu, 110).await.modified,
        [Some(DUMPS_MODIFIED.into()), Some(DUMPS_MODIFIED.into())]
    );

    // Then Battle.net is asked whether they changed; they haven't, so nothing new is stored.
    auctions::update(&app, eu(110), 2_000).await;
    assert_eq!(
        requests(),
        [
            "eu/110 if-modified-since",
            "eu/110/commodities if-modified-since"
        ]
    );
    let status = db::house_status(Region::Eu, 110).await;
    assert_eq!((status.snapshots, status.checked_at), (1, Some(2_000)));
    assert_eq!(status.error, None);

    // When only one dump changed, the other is fetched again to make a whole snapshot.
    auctions::update(&app, eu(113), 1_000).await;
    requests();
    auctions::update(&app, eu(113), 2_000).await;
    assert_eq!(
        requests(),
        [
            "eu/113 if-modified-since",
            "eu/113/commodities if-modified-since",
            "eu/113"
        ]
    );
    assert_eq!(
        db::house_status(Region::Eu, 113).await.checked_at,
        Some(2_000)
    );
}

#[laravel::test(app = with_auctions)]
async fn sales_are_estimated_from_auctions_gone_by_the_next_dump(app: Application) {
    use zesquad_core::sales::ItemSales;

    let services = Services::fake();
    auctions::follow(&app).await;
    let page = app
        .page_after_work("/auctions", "1 in neither, 5 with icons.")
        .await;
    assert!(page.contains("Nothing yet: this needs a few hours of hourly dumps to compare."));
    let eu110 = auctions::house(Region::Eu, 110);

    // The first dumps were stored with nothing to compare them with.
    let week = db::now() - 7 * 86_400;
    let sales = db::sales_since(Region::Eu, 110, None, week).await;
    assert_eq!((sales.seconds, sales.items.len()), (0, 0));

    // An hour on (by Last-Modified), what's gone with hours left, or shrank, sold; 1002 had
    // under half an hour left and may have expired, so it doesn't count. 2004 (3 of 2592 at
    // 60c) is gone too, but 2005 (at 40c) stayed untouched: commodities sell cheapest first,
    // so 2004 was cancelled.
    services.world().next_dumps = true;
    auctions::update(&app, eu110, db::now() + 1).await;
    let sales = db::sales_since(Region::Eu, 110, None, week).await;
    let sold = |item, sold, value| ItemSales {
        item,
        sold,
        value,
        high: 0,
    };
    assert_eq!(sales.seconds, 3_600);
    assert_eq!(sales.items, [sold(2589, 8, 80), sold(11208, 1, 1_600)]);

    // An hour compared is too little to show a rate; five more hours without sales make six.
    let page = app.page("/auctions?q=made-up").await;
    assert!(!page.contains("sold a day"), "{page}");
    for hour in 1..=5 {
        db::compared(110, db::now() - hour * 3_600, None).await;
    }

    // A search says about how many sell a day: 8 in 6 hours is 32.
    let page = app.page("/auctions?q=made-up%20item%202589").await;
    assert!(
        page.contains(r#"<span class="sub sold">≈32 sold a day</span>"#),
        "{page}"
    );
    assert!(page.contains("2 snapshots, about 32 sold a day"), "{page}");

    // The overview ranks what sold for the most a day, at the typical price now rather than
    // what the gone auctions asked (a cancelled one may have asked anything): 4 of 11208,
    // sold at 16s but 15s now, is 60s.
    let page = app.page("/auctions").await;
    let lists = overview_lists(&page);
    let (_, rows) = lists.iter().find(|(t, _)| t == "Most sold").unwrap();
    let squash = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    assert_eq!(
        squash(rows),
        "Made-up Item 11208 4 60s Made-up Item 2589 32 3s 20c"
    );

    // What to list 2589 at: 12 at 10c, 5 at 11c (new), 5 at 12c and 1 at 50c are up; buyers
    // took 8 in six hours and went no dearer than 10c, so only matching that is offered.
    let page = app.page("/auctions/items/2589?region=eu&house=110").await;
    // The latest price says when its snapshot was taken, on the page's clock (realm time
    // here), and each house's row how long ago its was.
    assert_item_tiles(&page);
    // A phone folds that column under the house, so the table fits without scrolling.
    assert!(
        page.contains(r#"<th class="col-wide">Snapshot</th>"#),
        "{page}"
    );
    let houses = &page[page.find(r#"<table class="data houses-now">"#).unwrap()..];
    assert!(
        houses.contains(r#"</a><span class="sub col-phone">"#),
        "{houses}"
    );
    let panel = &page[page.find(r#"<section class="panel selling">"#).unwrap()..];
    let panel = squash(&text_of(&panel[..panel.find("</section>").unwrap()]));
    assert!(
        panel.contains("Fast 10 c Matches the cheapest listing, 10c: first in line."),
        "{panel}"
    );
    assert!(!panel.contains("Typical"), "{panel}");
    assert!(panel.contains("about 32 a day here"), "{panel}");
    assert!(
        panel.contains(
            "10 c 12 0 first in line ← Fast ← Fast 11 c 5 12 about 9 hours of buying 12 c 5 17 about 13 hours of buying 50 c 1 22 about 16 hours of buying"
        ),
        "{panel}"
    );
    // Not on sale: nothing to price against.
    let page = app.page("/auctions/items/11208?region=eu&house=113").await;
    assert!(page.contains("Not on sale in this house now"));
}

#[laravel::test]
async fn the_auction_page_is_linked_and_says_when_collecting_is_off(app: Application) {
    let home = app.page("/").await;
    assert!(home.contains("href=\"/auctions\""));
    let page = app.page("/auctions").await;
    assert!(page.contains("Price collection is off"), "{page}");
    assert!(page.contains("never"), "nothing checked yet: {page}");
}

#[laravel::test(app = with_armory)]
async fn auction_prices_are_off_unless_asked_for(app: Application) {
    let services = Services::fake();
    let squad = app.squad("Raiders").await;
    app.add(&squad, "aldric-thornwood", "").await;
    app.page_after_work(&squad, "Night Elf").await;
    assert_eq!(services.dump_requests(), Vec::<String>::new());
}
