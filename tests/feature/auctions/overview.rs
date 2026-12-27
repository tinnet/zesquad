use zesquad::models::AuctionRanking;
use zesquad_core::auctions::DAY;

use crate::support::*;

#[laravel::test(app = with_auctions)]
async fn the_overview_says_how_fresh_it_is_and_shows_more_when_asked(app: Application) {
    use zesquad_core::auctions::{ItemPrices, Snapshot, day_label};
    let _services = Services::fake();
    auctions::follow(&app).await;
    app.page_after_work("/auctions", "1 in neither, 5 with icons.")
        .await;
    auctions::seed_overview().await;
    // A dozen more deep markets in EU Alliance PvP's latest snapshot, for a long list.
    let now = db::now();
    let snapshot = Snapshot {
        items: (0..12)
            .map(|i| ItemPrices {
                item: 800_000 + i,
                min_price: 100,
                median_price: 100 + u64::from(i),
                quantity: 50,
                auctions: 6,
            })
            .collect(),
        fingerprint: 7,
    };
    db::store_snapshot(Region::Eu, 110, now + 120, &snapshot).await;

    // Under the heading: when the latest snapshot of its houses was taken, and the days
    // rising and falling compare.
    let page = app.page("/auctions").await;
    let fresh = &page[page
        .find(r#"<p class="hint fresh">"#)
        .expect("a freshness line")..];
    let fresh = text(&fresh[..fresh.find("</p>").unwrap()]);
    let day = now.div_euclid(DAY) - 1;
    assert!(fresh.starts_with("Latest snapshot "), "{fresh}");
    assert!(fresh.contains(" UTC)."), "{fresh}");
    assert!(
        fresh.ends_with(&format!(
            "Rising and falling compare {} with {}, UTC days.",
            day_label(day),
            day_label(day - 1)
        )),
        "{fresh}"
    );
    // The vendor list says its listings are the latest snapshot's.
    assert!(page.contains("Listings in the latest snapshot that cost less than a vendor pays"));

    // A list shows 8 and links to the rest, reloading at the list without script and
    // swapping just the list with htmx; filters ride along.
    let biggest = |page: &str| -> (usize, String) {
        let s = &page[page
            .find(r#"<section class="overview-list" id="list-biggest">"#)
            .unwrap()..];
        let s = &s[..s.find("</section>").unwrap()];
        let rows = s.matches(r#"<th scope="row""#).count();
        let toggle = s
            .find(r#"<p class="toggle">"#)
            .map_or_else(String::new, |i| s[i..].to_owned());
        (rows, toggle)
    };
    let (rows, toggle) = biggest(&page);
    assert_eq!(rows, 8);
    assert!(
        toggle.contains(r#"href="/auctions?region=eu&amp;more=biggest#list-biggest""#),
        "{toggle}"
    );
    assert!(toggle.contains(r#"hx-get="/auctions?region=eu&amp;more=biggest""#));
    assert!(toggle.contains(r##"hx-select="#list-biggest""##));
    assert!(toggle.contains(">Show all 14</a>"), "{toggle}");
    let page = app.page("/auctions?region=eu&more=biggest").await;
    let (rows, toggle) = biggest(&page);
    assert_eq!(rows, 14);
    assert!(toggle.contains(">Show the top 8</a>"), "{toggle}");
    assert!(
        toggle.contains(r#"href="/auctions?region=eu#list-biggest""#),
        "{toggle}"
    );
    // Only the list asked for; a short list has no link.
    assert!(!page.contains(r#"id="toggle-rising""#));
    let page = app
        .page("/auctions?region=eu&faction=alliance&more=biggest")
        .await;
    let (rows, toggle) = biggest(&page);
    assert!(rows > 8);
    assert!(toggle.contains(r#"href="/auctions?region=eu&amp;faction=alliance#list-biggest""#));

    // Narrowed to houses without any snapshot, there's no freshness to tell.
    for house in [111, 113] {
        db::forget_snapshots_before(house, db::now() + DAY).await;
    }
    let page = app
        .page("/auctions?region=eu&ruleset=pve&faction=alliance")
        .await;
    assert!(!page.contains(r#"<p class="hint fresh">"#), "{page}");
}

#[laravel::test(app = with_auctions)]
async fn the_auction_overview_shows_moves_gaps_bargains_and_big_markets(app: Application) {
    let _services = Services::fake();
    auctions::follow(&app).await;
    app.page_after_work("/auctions", "1 in neither, 5 with icons.")
        .await;
    auctions::seed_overview().await;

    let page = app.page("/auctions").await;
    assert!(page.contains("<h2>Market overview</h2>"));
    assert_eq!(
        picked(&page),
        ["Europe", "Both", "All"],
        "all of Europe by default"
    );
    let eu = overview_lists(&page);
    let titles: Vec<&str> = eu.iter().map(|(t, _)| t.as_str()).collect();
    assert_eq!(
        titles,
        [
            "Rising",
            "Falling",
            "Faction gaps",
            "Under the vendor price",
            "Biggest markets",
            "Most sold",
            "Cooldown crafts"
        ]
    );
    let squash = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let rows: Vec<String> = eu.iter().map(|(_, rows)| squash(rows)).collect();
    // Each change also says what it was from, under it, for phones that leave out the
    // column of the day before.
    assert_eq!(
        rows[0], "Made-up Item 2589Horde PvP 1s 4s 50c +350% from 1s",
        "rising"
    );
    assert_eq!(
        rows[1], "Light LeatherHorde PvP 50c 25c −50% from 50c",
        "falling"
    );
    assert!(page.contains(r#"<span class="sub was">from "#));
    assert_eq!(
        rows[2], "Made-up Item 2589PvE houses 10c 50c Alliance by 80%",
        "faction gaps"
    );
    // 2592 is listed at 40c and a vendor pays 4g 20s 88c for it (its tooltip's price); 11208
    // at 14s 1c, and a vendor pays 2g 3c.
    assert_eq!(
        rows[3],
        "Made-up Item 2592Alliance PvP 40c 4g 20s 88c 4g 20s 48c \
         Made-up Item 11208Alliance PvP 14s 1c 2g 3c 1g 86s 2c",
        "under the vendor price"
    );
    // 19019 has the most worth on sale, 2 at 400g, but in too few auctions to be a market.
    assert!(
        rows[4].starts_with("Made-up Item 2589 176"),
        "biggest: {}",
        rows[4]
    );
    assert!(!rows[4].contains("19019"), "biggest: {}", rows[4]);
    // Names link to the item's page, opening on what the row is about: the house it names,
    // a gap's ruleset, or for the biggest markets every house (the one with most on sale).
    let links = overview_links(&page);
    assert_eq!(links[0], ["/auctions/items/2589?region=eu&house=113"]);
    assert_eq!(links[2], ["/auctions/items/2589?region=eu&ruleset=pve"]);
    assert_eq!(links[3][0], "/auctions/items/2592?region=eu&house=110");
    assert_eq!(links[4][0], "/auctions/items/2589?region=eu");

    // Filtered, the rows not about one house carry the filters along.
    let page = app.page("/auctions?faction=alliance").await;
    let links = overview_links(&page);
    assert_eq!(
        links[2],
        ["/auctions/items/2589?region=eu&faction=alliance&ruleset=pve"]
    );
    assert!(
        links[4].contains(&"/auctions/items/2589?region=eu&faction=alliance".to_owned()),
        "{links:?}"
    );
    // The item page then opens on that faction's house with the most on sale, and its crumbs
    // lead back to the overview as it was.
    let page = app
        .page("/auctions/items/2589?region=eu&faction=alliance")
        .await;
    assert_eq!(picked(&page)[1], "Alliance PvE");
    assert!(
        page.contains(r#"<a href="/auctions?region=eu&amp;faction=alliance">Auction house</a>"#),
        "{page}"
    );
    let page = app.page("/auctions/items/2589?region=eu").await;
    assert_eq!(picked(&page)[1], "Horde PvE", "the most on sale of all");
    assert!(page.contains(r#"<a href="/auctions?region=eu">Auction house</a>"#));

    // Americas has no whole days yet, but has bargains of its own.
    let page = app.page("/auctions?region=us").await;
    assert_eq!(picked(&page), ["Americas", "Both", "All"]);
    let us = overview_lists(&page);
    assert!(page.contains("Nothing yet: this needs two whole days of prices."));
    assert!(page.contains(r#"<p class="hint fresh">Latest snapshot "#));
    assert!(!page.contains("Rising and falling compare"), "no day named");
    assert!(us[0].1.is_empty() && us[1].1.is_empty());
    assert!(squash(&us[3].1).starts_with("Made-up Item 2592Alliance PvP"));

    // An unknown region is the default one.
    let page = app.page("/auctions?region=kr").await;
    assert_eq!(picked(&page)[0], "Europe");
}

#[laravel::test(app = with_auctions)]
async fn the_auction_overview_narrows_to_a_faction_and_a_ruleset(app: Application) {
    let _services = Services::fake();
    auctions::follow(&app).await;
    app.page_after_work("/auctions", "1 in neither, 5 with icons.")
        .await;
    auctions::seed_overview().await;
    let squash = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let lists = |page: &str| -> Vec<String> {
        overview_lists(page)
            .iter()
            .map(|(_, rows)| squash(rows))
            .collect()
    };

    // Horde PvP alone: its moves, no Alliance bargains, its own markets.
    let page = app
        .page("/auctions?region=eu&faction=horde&ruleset=pvp")
        .await;
    assert_eq!(picked(&page), ["Europe", "Horde", "PvP"]);
    let rows = lists(&page);
    assert_eq!(
        rows[0], "Made-up Item 2589Horde PvP 1s 4s 50c +350% from 1s",
        "rising"
    );
    assert_eq!(rows[3], "", "the bargains are on Alliance PvP");
    assert!(page.contains("on sale now in the Horde PvP house,"));
    // Faction gaps compare both factions, so only the ruleset narrows them: PvE's gap is out.
    assert!(!rows[2].contains("PvE houses"), "{}", rows[2]);

    // Each choice keeps the other filters.
    for link in [
        "/auctions?region=us&amp;faction=horde&amp;ruleset=pvp",
        "/auctions?region=eu&amp;ruleset=pvp",
        "/auctions?region=eu&amp;faction=horde",
        "/auctions?region=eu&amp;faction=alliance&amp;ruleset=pvp",
    ] {
        assert!(
            page.contains(&format!(r#"href="{link}""#)),
            "missing {link}"
        );
    }

    // PvE: its gap, but not PvP's moves or bargains.
    let page = app.page("/auctions?ruleset=pve").await;
    assert_eq!(picked(&page), ["Europe", "Both", "PvE"]);
    let rows = lists(&page);
    assert_eq!((rows[0].as_str(), rows[3].as_str()), ("", ""));
    assert_eq!(
        rows[2],
        "Made-up Item 2589PvE houses 10c 50c Alliance by 80%"
    );
    assert!(page.contains("on sale now in both PvE houses,"));

    // Alliance: the bargains, and gaps still.
    let page = app.page("/auctions?faction=alliance").await;
    let rows = lists(&page);
    assert!(rows[3].starts_with("Made-up Item 2592Alliance PvP"));
    assert!(rows[2].contains("PvE houses"));
    assert!(page.contains("on sale now in both Alliance houses,"));

    // Unknown choices are all.
    let page = app.page("/auctions?faction=goblin&ruleset=rp").await;
    assert_eq!(picked(&page), ["Europe", "Both", "All"]);
}

#[laravel::test]
async fn the_auction_overview_is_ranked_once_until_its_data_changes(app: Application) {
    use zesquad::services::rankings;
    use zesquad_core::auctions::{ItemPrices, Snapshot};

    auctions::seed_overview().await;
    let stored = async || db::ranking(Region::Eu).await;
    assert!(stored().await.is_none());

    // The first visit ranks and stores it; the sync then finds nothing to do.
    let page = app.page("/auctions").await;
    let first = stored().await.expect("stored by the visit");
    assert_eq!(first.version, rankings::VERSION);
    let gaps = |page: &str| {
        let rows = overview_lists(page)[2].1.clone();
        rows.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    assert!(gaps(&page).contains("PvE houses 10c 50c"));
    let now = db::now();
    assert!(!db::refresh_ranking(Region::Eu).await);

    // What's stored is what's shown: a ranking that only changed in the database shows as is.
    let changed = first.ranked.to_string();
    let changed = changed.replace("\"horde\":50", "\"horde\":70");
    let changed: serde_json::Value = changed.parse().unwrap();
    assert_ne!(changed, first.ranked);
    let edited = AuctionRanking {
        ranked: changed,
        ..first.clone()
    };
    db::store_ranking(&edited).await;
    let page = app.page("/auctions").await;
    assert!(
        gaps(&page).contains("PvE houses 10c 70c"),
        "read, not ranked"
    );

    // A new snapshot makes it stale: the sync ranks it again.
    let snapshot = Snapshot {
        items: vec![ItemPrices {
            item: 2589,
            min_price: 90,
            median_price: 90,
            quantity: 60,
            auctions: 6,
        }],
        fingerprint: 1,
    };
    db::store_snapshot(Region::Eu, 114, now + 120, &snapshot).await;
    assert!(db::refresh_ranking(Region::Eu).await);
    assert_ne!(stored().await.unwrap().source, first.source);
    let page = app.page("/auctions").await;
    assert!(gaps(&page).contains("PvE houses 10c 90c"));

    // So does a new version of the rules, or a ranking that can't be read.
    for broken in [
        AuctionRanking {
            version: rankings::VERSION - 1,
            ..stored().await.unwrap()
        },
        AuctionRanking {
            ranked: json!({}),
            ..stored().await.unwrap()
        },
    ] {
        db::store_ranking(&broken).await;
        assert!(db::refresh_ranking(Region::Eu).await);
    }
}

#[laravel::test(app = with_auctions)]
async fn rising_and_falling_share_one_hint(app: Application) {
    let _services = Services::fake();
    auctions::follow(&app).await;
    app.page_after_work("/auctions", "1 in neither, 5 with icons.")
        .await;
    auctions::seed_overview().await;
    let page = app.page("/auctions").await;

    // Rising and falling are read the same way: one hint, above both, said once.
    let pair = &page[page.find(r#"<div class="overview-pair">"#).unwrap()..];
    assert!(
        pair.starts_with(
            r#"<div class="overview-pair">
  <p class="hint shared">The typical price over a whole day"#
        ),
        "{pair}"
    );
    assert_eq!(
        page.matches("The typical price over a whole day").count(),
        1
    );
}

#[laravel::test(app = with_auctions)]
async fn the_overview_folds_how_its_lists_are_worked_out(app: Application) {
    let _services = Services::fake();
    auctions::follow(&app).await;
    app.page_after_work("/auctions", "1 in neither, 5 with icons.")
        .await;
    auctions::seed_overview().await;
    let page = app.page("/auctions").await;

    // Each long hint says how to read its list; the thresholds wait in a fold, with the doc
    // that explains them in full. Short ones stay as they are.
    let overview = &page[page.find(r#"<div class="overview-grid">"#).unwrap()..];
    let folds =
        method_folds(&overview[..overview.find(r#"<details class="collecting">"#).unwrap()]);
    let docs: Vec<&str> = folds.iter().map(|(_, doc)| doc.as_str()).collect();
    assert_eq!(
        docs,
        [
            "architecture.md#auction-prices",
            "architecture.md#auction-prices",
            "architecture.md#sales",
            "crafting.md",
        ]
    );
    assert!(
        folds[0]
            .0
            .contains("Only items with 20 units in 5 auctions up and 10 sold on both days"),
        "{}",
        folds[0].0
    );
    assert!(
        folds[1]
            .0
            .contains("Only items with 5 auctions up and 10 sold a day on each side"),
        "{}",
        folds[1].0
    );
    assert!(
        folds[2].0.contains("ones bought within the hour"),
        "{}",
        folds[2].0
    );
    assert!(folds[3].0.contains("5% cut"), "{}", folds[3].0);

    // How prices are collected links its docs too.
    let collecting = &page[page.find(r#"<details class="collecting">"#).unwrap()..];
    for doc in [
        "architecture.md#auction-prices",
        "architecture.md#sales",
        "battlenet-api.md#auction-houses",
    ] {
        assert!(
            collecting.contains(&format!(
                r#"href="https://github.com/tinnet/zesquad/blob/main/docs/{doc}""#
            )),
            "{doc}"
        );
    }
}

#[laravel::test(app = with_auctions)]
async fn the_auction_pages_get_a_wider_column(app: Application) {
    let _services = Services::fake();
    auctions::follow(&app).await;
    app.page_after_work("/auctions/items/2318?region=eu", "Light Leather")
        .await;
    // The auction pages are tables and charts, so they get the room; the rest keep theirs.
    for path in [
        "/auctions",
        "/auctions/items/2318?region=eu",
        "/auctions/items/2318?region=eu&q=ITEM",
    ] {
        let page = app.page(path).await;
        assert!(page.contains(r#"<body class="wide">"#), "{path}");
    }
    let squads = app.page("/squads").await;
    assert!(squads.contains("<body>"));
}
