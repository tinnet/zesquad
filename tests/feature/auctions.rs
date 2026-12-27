use crate::support::*;

#[tokio::test]
async fn auction_prices_are_followed_in_eu_and_us() {
    use zesquad_core::auctions::ItemPrices;

    let app = app_with_auctions(true, None, true).await;
    let db = db::open(&app.dir.path().join("zesquad.db")).await;
    let followed = [110, 111, 113, 114];
    let mut checked = false;
    for _ in 0..100 {
        let mut all = true;
        for region in [Region::Eu, Region::Us] {
            for house in followed {
                all &= db::auctions_checked_at(&db, region, house)
                    .await
                    .unwrap()
                    .is_some();
            }
        }
        if all {
            checked = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(checked, "every followed house gets checked");

    // Items and commodities make one snapshot of the house.
    for region in [Region::Eu, Region::Us] {
        let (_, prices) = db::latest_auctions(&db, region, 110)
            .await
            .unwrap()
            .unwrap();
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
    assert_eq!(
        db::latest_auctions(&db, Region::Eu, 114).await.unwrap(),
        None
    );
    assert_eq!(
        db::latest_auctions(&db, Region::Us, 111).await.unwrap(),
        None
    );

    let mut requests = app.fake.auction_requests.lock().unwrap().clone();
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
    let (status, page) = app.get("/auctions").await;
    assert_eq!(status, StatusCode::OK);
    for shown in ["house 110", "503 Service Unavailable"] {
        assert!(page.contains(shown), "missing {shown:?} in {page}");
    }
    let page = app.wait_for("/auctions?q=light", "Light Leather").await;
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

#[tokio::test]
async fn items_seen_at_auction_get_their_details() {
    let app = app_with_auctions(true, None, true).await;
    let summary = "Item details: 5 of 6 known (4 from Forever's item data, 1 from Classic's), 1 in neither, 5 with icons.";
    app.wait_for("/auctions", summary).await;

    let db = app.db().await;
    assert_eq!(
        db::item_name(&db, 2318).await.unwrap().as_deref(),
        Some("Light Leather")
    );
    assert_eq!(
        db::item_name(&db, 2589).await.unwrap().as_deref(),
        Some("Made-up Item 2589"),
        "from Classic's item data"
    );
    assert_eq!(db::item_name(&db, 19019).await.unwrap(), None);

    // Classic's is only asked when Forever's doesn't have it, and each item only once.
    let mut requests = app.fake.item_requests.lock().unwrap().clone();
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

#[tokio::test]
async fn items_can_be_searched_by_name_on_the_auction_page() {
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    // The rows' item headers, and each one's name: the text after the icon.
    let rows = |page: &str| -> Vec<String> {
        page.split(r#"<th scope="row""#)
            .skip(1)
            .map(|r| r[..r.find("</th>").unwrap()].to_owned())
            .collect()
    };
    let row_names = |page: &str| -> Vec<String> {
        rows(page)
            .iter()
            .map(|cell| {
                // The name links to the item's page; small print follows it.
                let name = &cell[cell.find(r#"class="item-text">"#).unwrap() + 18..];
                text(&name[..name.find(r#"<span class="sub""#).unwrap_or(name.len())])
            })
            .collect()
    };

    // Without a search the overview shows; the box is there to search with.
    let (_, page) = app.get("/auctions").await;
    assert!(page.contains("<h2>Market overview</h2>"));
    assert!(page.contains(r#"name="q" value="""#));

    // Any case, anywhere in the name; names starting with it first, then shorter ones. Each
    // region has a table.
    let (status, page) = app.get("/auctions?q=%20%20ITEM%20").await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("Items matching “ITEM”"), "{page}");
    assert!(page.contains(r#"name="q" value="ITEM""#));
    let found = [
        "Made-up Item 2589",
        "Made-up Item 2592",
        "Made-up Item 4306",
        "Made-up Item 11208",
    ];
    assert_eq!(row_names(&page), [found, found].concat());
    // Under each name what a vendor pays: the tooltip's price (4g 20s 88c, though the top-level
    // price is 0), and nothing for an item that can't be sold.
    let vendor: Vec<String> = rows(&page)[..4]
        .iter()
        .map(|cell| {
            cell.find("vendor ")
                .map_or_else(String::new, |i| text(&cell[i..]))
        })
        .collect();
    assert_eq!(
        vendor,
        ["vendor 3c", "vendor 4g 20s 88c", "", "vendor 2g 3c"]
    );
    // Each with its icon, or the game's question mark when it has none.
    for icon in [134_400, 1001, 1002, 1003] {
        let url = format!("forever-eu/icons/36/{icon}.jpg");
        assert!(page.contains(&url), "{url}");
    }

    // Prices and quality show like the leathers'.
    let (_, page) = app.get("/auctions?q=light").await;
    assert_eq!(row_names(&page), ["Light Leather", "Light Leather"]);
    assert!(page.contains(
        r#"<th scope="row" class="q-common"><span class="item"><img class="item-icon" src="https://render.worldofwarcraft.com/forever-eu/icons/36/134252.jpg" width="18" height="18" alt="" loading="lazy"><span class="item-text"><a href="/auctions/items/2318?region=eu">Light Leather</a><span class="sub">vendor <span class="money"><span class="coin copper">15<span class="visually-hidden">c</span></span></span></span></span></span></th>"#
    ));
    assert!(page.contains(r#"<span class="coin copper">45<span"#));

    // htmx gets the page and swaps in the prices.
    let page = app
        .http
        .get(format!("{}/auctions?q=light", app.base))
        .header("HX-Request", "true")
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(page.contains(r#"<section id="prices">"#));

    // Nothing found, wildcards taken literally, and an empty search is no search.
    for q in ["zzz", "%25", "_"] {
        let (_, page) = app.get(&format!("/auctions?q={q}")).await;
        assert!(page.contains("No item seen at the auction houses"), "{q}");
        assert!(row_names(&page).is_empty(), "{q}");
    }
    let (_, page) = app.get("/auctions?q=%20").await;
    assert!(page.contains("<h2>Market overview</h2>"));
}

#[tokio::test]
async fn a_search_that_finds_nothing_offers_a_way_on() {
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    // Nothing found offers a part of the name that finds something, and the way back to the
    // overview as it was filtered, which a search from it carries along.
    let (_, page) = app.get("/auctions?region=eu&faction=horde").await;
    assert!(
        page.contains(
            r#"<input type="hidden" form="auction-search" name="faction" value="horde">"#
        )
    );
    assert!(page.contains(r#"<form id="auction-search" method="get" action="/auctions""#));
    let (_, page) = app
        .get("/auctions?q=Light+Lether&region=eu&faction=horde")
        .await;
    assert!(
        page.contains("No item seen at the auction houses has “Light Lether” in its name."),
        "{page}"
    );
    assert!(
        page.contains(
            r#"such as <a href="/auctions?q=Light&amp;region=eu&amp;faction=horde">“Light”</a>"#
        ),
        "{page}"
    );
    assert!(page.contains(
        r#"<p class="back"><a href="/auctions?region=eu&amp;faction=horde">← Market overview</a></p>"#
    ));
    // Searched again from there, the filters still ride along.
    assert!(
        page.contains(
            r#"<input type="hidden" form="auction-search" name="faction" value="horde">"#
        )
    );
    let (_, page) = app.get("/auctions?q=zzz").await;
    assert!(!page.contains("such as"), "nothing shorter finds anything");
    assert!(page.contains(r#"<a href="/auctions?region=eu">← Market overview</a>"#));
}

#[tokio::test]
async fn a_search_leads_with_the_houses_filtered_or_looked_at() {
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;

    // Unfiltered, every house as followed, none marked, the overview's region first.
    let (_, page) = app.get("/auctions?q=light").await;
    let all = ["Alliance PvP", "Alliance PvE", "Horde PvP", "Horde PvE"];
    assert_eq!(search_houses(&page), [all, all]);
    assert!(!page.contains(" first, as"));
    assert!(page.contains(r#"<h3 class="region">Europe</h3>"#));
    let (_, page) = app.get("/auctions?q=light&region=us").await;
    assert!(
        page.find(r#"<h3 class="region">Americas</h3>"#).unwrap()
            < page.find(r#"<h3 class="region">Europe</h3>"#).unwrap()
    );

    // Filtered, the overview's houses lead its region's table, marked, and the hint says why;
    // the way back keeps the filter.
    let (_, page) = app.get("/auctions?q=light&region=eu&faction=horde").await;
    assert_eq!(
        search_houses(&page)[0],
        ["Horde PvP*", "Horde PvE*", "Alliance PvP", "Alliance PvE"]
    );
    assert_eq!(search_houses(&page)[1], all, "the other region as it was");
    assert!(page.contains("Both Horde houses first, as the overview is filtered."));
    assert!(page.contains(
        r#"<p class="back"><a href="/auctions?region=eu&amp;faction=horde">← Market overview</a></p>"#
    ));

    // From an item's page, the house it was on.
    let (_, page) = app
        .get("/auctions/items/2318?region=us&house=114&q=light")
        .await;
    assert_eq!(
        search_houses(&page)[0],
        ["Horde PvE*", "Alliance PvP", "Alliance PvE", "Horde PvP"]
    );
    assert!(page.contains("The Horde PvE house first, as you were looking at it."));
    assert!(
        page.find(r#"<h2 class="region">Americas</h2>"#).unwrap()
            < page.find(r#"<h2 class="region">Europe</h2>"#).unwrap()
    );

    // "/" jumps to the box: a script of its own, which the pages load and the box names.
    for path in ["/auctions", "/auctions/items/2318?region=us"] {
        let (_, page) = app.get(path).await;
        assert!(page.contains(r#"aria-keyshortcuts="/""#), "{path}");
        let script = page
            .split(r#"<script src=""#)
            .find_map(|s| {
                s.split('"')
                    .next()
                    .filter(|h| h.contains("/search-key.js?v="))
            })
            .unwrap_or_else(|| panic!("no search-key.js: {path}"));
        let (status, js) = app.get(script).await;
        assert_eq!(status, StatusCode::OK);
        assert!(js.contains(r#"event.key === "/""#));
    }
}

#[tokio::test]
async fn the_overview_says_how_fresh_it_is_and_shows_more_when_asked() {
    use zesquad_core::auctions::{DAY, ItemPrices, Snapshot, day_label};
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    let db = app.db().await;
    seed_overview(&db).await;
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
    db::store_auctions(&db, Region::Eu, 110, now + 120, &snapshot)
        .await
        .unwrap();

    // Under the heading: when the latest snapshot of its houses was taken, and the days
    // rising and falling compare.
    let (_, page) = app.get("/auctions").await;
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
    let (_, page) = app.get("/auctions?region=eu&more=biggest").await;
    let (rows, toggle) = biggest(&page);
    assert_eq!(rows, 14);
    assert!(toggle.contains(">Show the top 8</a>"), "{toggle}");
    assert!(
        toggle.contains(r#"href="/auctions?region=eu#list-biggest""#),
        "{toggle}"
    );
    // Only the list asked for; a short list has no link.
    assert!(!page.contains(r#"id="toggle-rising""#));
    let (_, page) = app
        .get("/auctions?region=eu&faction=alliance&more=biggest")
        .await;
    let (rows, toggle) = biggest(&page);
    assert!(rows > 8);
    assert!(toggle.contains(r#"href="/auctions?region=eu&amp;faction=alliance#list-biggest""#));

    // Narrowed to houses without any snapshot, there's no freshness to tell.
    for house in [111, 113] {
        sqlx::query("DELETE FROM auction_snapshots WHERE auction_house_id = ?")
            .bind(db::house_row(&db, Region::Eu, house).await)
            .execute(&db)
            .await
            .unwrap();
    }
    let (_, page) = app
        .get("/auctions?region=eu&ruleset=pve&faction=alliance")
        .await;
    assert!(!page.contains(r#"<p class="hint fresh">"#), "{page}");
}

#[tokio::test]
async fn items_can_be_searched_from_an_item_page() {
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions/items/2318?region=eu", "Light Leather")
        .await;
    let item = "/auctions/items/2318?region=us&house=114&res=day";

    // The item's page has the box, searching from the page, with its choices along (outside
    // the form, in the part a search swaps, so they follow the house picked).
    let (_, page) = app.get(item).await;
    assert!(page.contains(r#"<form id="item-search" method="get" action="/auctions/items/2318""#));
    assert!(page.contains(r#"name="q" value="""#));
    for (name, value) in [("region", "us"), ("house", "114"), ("res", "day")] {
        let field =
            format!(r#"<input type="hidden" form="item-search" name="{name}" value="{value}">"#);
        assert!(page.contains(&field), "{field}");
    }
    assert!(page.contains("Typical price"));
    // The box comes first, then the item, its head in the part a search swaps.
    let view = &page[page.find(r#"<div id="item-view">"#).unwrap()..];
    assert!(
        page.find(r#"id="item-search""#).unwrap() < page.find(r#"<div id="item-view">"#).unwrap()
    );
    assert!(view.contains(r#"<section class="item-head">"#));

    // The crumbs say it's the item, and a search swaps them along with the view.
    assert!(page.contains(r#"<p class="crumbs" id="item-crumbs">"#));
    assert!(page.contains("› Light Leather</p>"));
    assert!(page.contains(r##"hx-select-oob="#item-crumbs""##));

    // A search shows what it found in place of the item, its head too, right under the box,
    // headed by what was searched for (the page's one h1), with the way back to the item;
    // the crumbs say it's a search from it. Still on its house, and the auction page's results.
    let (status, page) = app.get(&format!("{item}&q=ITEM")).await;
    assert_eq!(status, StatusCode::OK);
    let view = &page[page.find(r#"<div id="item-view">"#).unwrap()..];
    let back = "/auctions/items/2318?region=us&amp;house=114&amp;res=day";
    let crumbs = format!(
        r#"<a href="/auctions?region=us">Auction house</a> › <a href="{back}">Light Leather</a> › Search</p>"#
    );
    assert!(page.contains(&crumbs), "{page}");
    assert_eq!(page.matches("<h1").count(), 1, "{page}");
    assert!(view.contains("<h1>Items matching “ITEM”</h1>"), "{view}");
    // Each region's results a level under it, as on the overview they're under its h2.
    assert!(view.contains(r#"<h2 class="region">"#), "{view}");
    assert!(!view.contains("<h3"), "{view}");
    assert!(view.contains(&format!(r#"<a href="{back}">← Back to Light Leather</a>"#)));
    assert!(page.find(r#"id="item-search""#).unwrap() < page.find("Items matching").unwrap());
    assert!(page.contains(r#"name="q" value="ITEM""#));
    assert!(view.contains("Made-up Item 2589"));
    assert!(!view.contains("<dt>Typical price</dt>"));
    assert!(view.contains(r#"name="house" value="114""#));

    // Emptying it brings the item back.
    let (_, page) = app.get(&format!("{item}&q=")).await;
    assert!(page.contains("Typical price"));
    assert!(!page.contains("Items matching"));

    // Nothing found offers a part of the name, searched from the item as it was.
    let (_, page) = app.get(&format!("{item}&q=Lether+Light")).await;
    assert!(
        page.contains(
            r#"such as <a href="/auctions/items/2318?region=us&amp;house=114&amp;res=day&amp;q=Light">“Light”</a>"#
        ),
        "{page}"
    );
    assert!(page.contains(r#"<a href="/auctions?region=us">← Market overview</a>"#));
}

#[tokio::test]
async fn the_auction_overview_shows_moves_gaps_bargains_and_big_markets() {
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    seed_overview(&app.db().await).await;

    let (status, page) = app.get("/auctions").await;
    assert_eq!(status, StatusCode::OK);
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
    let (_, page) = app.get("/auctions?faction=alliance").await;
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
    let (_, page) = app
        .get("/auctions/items/2589?region=eu&faction=alliance")
        .await;
    assert_eq!(picked(&page)[1], "Alliance PvE");
    assert!(
        page.contains(r#"<a href="/auctions?region=eu&amp;faction=alliance">Auction house</a>"#),
        "{page}"
    );
    let (_, page) = app.get("/auctions/items/2589?region=eu").await;
    assert_eq!(picked(&page)[1], "Horde PvE", "the most on sale of all");
    assert!(page.contains(r#"<a href="/auctions?region=eu">Auction house</a>"#));

    // Americas has no whole days yet, but has bargains of its own.
    let (_, page) = app.get("/auctions?region=us").await;
    assert_eq!(picked(&page), ["Americas", "Both", "All"]);
    let us = overview_lists(&page);
    assert!(page.contains("Nothing yet: this needs two whole days of prices."));
    assert!(page.contains(r#"<p class="hint fresh">Latest snapshot "#));
    assert!(!page.contains("Rising and falling compare"), "no day named");
    assert!(us[0].1.is_empty() && us[1].1.is_empty());
    assert!(squash(&us[3].1).starts_with("Made-up Item 2592Alliance PvP"));

    // An unknown region is the default one.
    let (status, page) = app.get("/auctions?region=kr").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(picked(&page)[0], "Europe");
}

#[tokio::test]
async fn an_item_has_a_page_with_its_price_as_candles() {
    use zesquad_core::auctions::DAY;
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    let db = app.db().await;
    seed_overview(&db).await;
    // Only these sales in Horde PvP: an hour into yesterday, 7 of 2589.
    let house = db::house_row(&db, Region::Eu, 113).await;
    for delete in [
        "DELETE FROM auction_sales WHERE auction_snapshot_id IN
         (SELECT id FROM auction_snapshots WHERE auction_house_id = ?)",
        "DELETE FROM auction_day_sales WHERE auction_day_id IN
         (SELECT id FROM auction_days WHERE auction_house_id = ?)",
    ] {
        sqlx::query(delete).bind(house).execute(&db).await.unwrap();
    }
    let yesterday = db::now().div_euclid(DAY) * DAY - DAY;
    db::sale(&db, 113, yesterday + 3_600, 2589, (7, 3_150, 0)).await;
    let candles = |page: &str| -> Vec<String> {
        page.split("<g class=\"bar ")
            .skip(1)
            .map(|g| {
                let t = &g[g.find("<title>").unwrap() + 7..];
                t[..t.find("</title>").unwrap()].to_owned()
            })
            .collect()
    };

    // The overview and a search link to it, in their region.
    let (_, page) = app.get("/auctions").await;
    assert!(page.contains(r#"<a href="/auctions/items/2589?region=eu">Made-up Item 2589</a>"#));
    let (_, page) = app.get("/auctions?q=light").await;
    assert!(page.contains(r#"<a href="/auctions/items/2318?region=us">Light Leather</a>"#));

    // Hourly by default: a candle per snapshot over the week, each opening at the close before.
    let (status, page) = app.get("/auctions/items/2589?region=eu&house=113").await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        page.contains(r#"<h1 class="q-common">Made-up Item 2589</h1>"#),
        "{page}"
    );
    assert_eq!(picked(&page), ["Europe", "Horde PvP", "Hourly", "CET"]);
    // Two half days can't be measured against the 24 hours around them, and nothing was
    // compared.
    assert!(page.contains("Not enough snapshots of this item in this house yet"));
    let hourly = candles(&page);
    // Units on sale have a pane of their own, up to the most at one candle.
    assert!(page.contains(">30 on sale</text>"), "{page}");
    // The first time along the bottom starts at the chart's edge rather than sticking out.
    let chart = &page[page.find(r#"<svg class="candle-chart""#).unwrap()..];
    let first_time = &chart[chart.find(r#"dy="16" text-anchor=""#).unwrap()..];
    assert!(
        first_time.starts_with(r#"dy="16" text-anchor="start""#),
        "{chart}"
    );
    assert_eq!(hourly.len(), 24);
    assert!(
        hourly[12].contains("open 1s · high 4s 50c · low 1s · close 4s 50c"),
        "{}",
        hourly[12]
    );
    assert!(hourly[13].contains("7 sold"), "{}", hourly[13]);
    // 4s 50c now, against 1s a day before.
    let squash = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        squash(&text(&page)).contains("24 hours+350%"),
        "{}",
        text(&page)
    );

    // Daily, the first day comes from its condensed prices once its snapshots are gone.
    sqlx::query("DELETE FROM auction_snapshots WHERE auction_house_id = ? AND taken_at < ?")
        .bind(house)
        .bind(db::time(yesterday))
        .execute(&db)
        .await
        .unwrap();
    // Its median went as low as 80c and as high as 1s 30c in between.
    sqlx::query(
        "UPDATE auction_day_prices SET low_price = 80, max_price = 130
         WHERE item_id = 2589 AND auction_day_id =
         (SELECT id FROM auction_days WHERE auction_house_id = ? AND day = ?)",
    )
    .bind(house)
    .bind(yesterday.div_euclid(DAY) - 1)
    .execute(&db)
    .await
    .unwrap();
    let (_, page) = app
        .get("/auctions/items/2589?region=eu&house=113&res=day")
        .await;
    assert_eq!(picked(&page), ["Europe", "Horde PvP", "Daily", "CET"]);
    let daily = candles(&page);
    assert_eq!(daily.len(), 2, "{daily:?}");
    assert!(
        daily[0].contains("open 1s · high 1s 30c · low 80c · close 1s"),
        "{}",
        daily[0]
    );
    assert!(
        daily[1].contains("open 1s · high 4s 50c · low 1s · close 4s 50c"),
        "{}",
        daily[1]
    );
    assert!(daily[1].contains("7 sold"), "{}", daily[1]);

    // Without a house, the region's with the most on sale; every house is listed with its
    // price now and links to its chart.
    let (_, page) = app.get("/auctions/items/2589?res=week").await;
    assert_eq!(picked(&page)[2], "Weekly");
    assert!(page.contains(r#"href="/auctions/items/2589?region=us&amp;house=110&amp;res=week""#));

    // An item never seen isn't there.
    let (status, _) = app.get("/auctions/items/999999").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn an_items_page_draws_its_charts_again_for_a_phone() {
    use zesquad_core::auctions::DAY;
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    let db = app.db().await;
    let today = db::now().div_euclid(DAY) * DAY;
    seed_hours(&db, today).await;
    let (_, page) = app.get("/auctions/items/2589?region=eu&house=113").await;

    // Each chart twice: the wide one with its hover figures, then a narrower plot for a
    // phone, whose labels come out larger once it's scaled to the screen.
    let svg = |class: &str| {
        let at = page.find(&format!(r#"<svg class="{class}""#)).unwrap();
        let svg = &page[at..];
        svg[..svg.find("</svg>").unwrap()].to_owned()
    };
    for chart in ["candle-chart", "hours-chart", "heatmap"] {
        let (wide, narrow) = (svg(chart), svg(&format!("{chart} narrow")));
        assert!(wide.contains("<title>"), "{wide}");
        // The figures are in the tables under the charts; touch can't hover them anyway.
        assert!(!narrow.contains("<title>"), "{narrow}");
        let width = |svg: &str| -> f64 {
            let v = &svg[svg.find("viewBox=\"0 0 ").unwrap() + 13..];
            v[..v.find(' ').unwrap()].parse().unwrap()
        };
        assert!(width(&narrow) < width(&wide) * 0.6, "{chart}");
    }
    // The panes' tops, short and the same in both: at most 30 on sale, 3 sold an hour and
    // the whole house 100.
    for (chart, label) in [
        ("candle-chart", ">30 on sale</text>"),
        ("hours-chart", ">3 sold/h</text>"),
        ("hours-chart", ">house 100/h</text>"),
    ] {
        assert!(svg(chart).contains(label), "{chart} {label}");
        assert!(
            svg(&format!("{chart} narrow")).contains(label),
            "{chart} {label}"
        );
    }
    // Each heatmap cell's strength as a property too, which the dark theme lifts along a curve.
    assert!(svg("heatmap").contains(r#"fill-opacity="1" style="--s: 1""#));
    assert!(svg("heatmap narrow").contains(r#"fill-opacity="1" style="--s: 1""#));
    // Fewer times along a phone's candles, so they don't run into each other.
    let times = |svg: &str| svg.matches("text-anchor=").count();
    assert!(times(&svg("candle-chart narrow")) < times(&svg("candle-chart")));
}

#[tokio::test]
async fn an_items_page_shows_its_hours_of_the_day() {
    use zesquad_core::auctions::DAY;
    use zesquad_core::time_of_day::Zone;
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    let db = app.db().await;
    let today = db::now().div_euclid(DAY) * DAY;
    seed_hours(&db, today).await;

    // In realm time by default: 04:00 reads 20% under the 24 hours around it every day, the
    // other hours at it; the sales show in the hour before the snapshot that found them.
    let (status, page) = app.get("/auctions/items/2589?region=eu&house=113").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(picked(&page), ["Europe", "Horde PvP", "Hourly", "CET"]);
    assert!(page.contains("Each hour of the day in Central European time"));
    // A guess: the page's script reloads it once it has told the browser's clock.
    assert!(page.contains("data-tz-guessed"));
    let hours = titles(&page, r#"<g class="hour">"#);
    assert_eq!(hours.len(), 24);
    // CET, or CEST in summer.
    let cet = Zone::get("cet").unwrap().abbrev(db::now());
    assert!(
        hours[4].starts_with(&format!(
            "04:00–04:59 {cet}\nlowest listing −20% (middle half −20% to −20%,"
        )),
        "{}",
        hours[4]
    );
    assert!(hours[4].contains("median −20%"), "{}", hours[4]);
    assert!(
        hours[4].contains("30 on sale · 3.0 sold an hour · house 100 an hour"),
        "{}",
        hours[4]
    );
    assert!(hours[10].contains("lowest listing 0% ("), "{}", hours[10]);
    assert!(
        hours[10].contains("1.0 sold an hour · house 40 an hour"),
        "{}",
        hours[10]
    );
    // The heatmap: a cell per hour measured, the 04:00s cheaper.
    let cells = titles(&page, r#"<g class="cell "#);
    let fours: Vec<&String> = cells.iter().filter(|c| c.contains(" 04:00 CE")).collect();
    assert!(fours.len() >= 4, "{cells:?}");
    assert!(
        fours
            .iter()
            .all(|c| c.contains("lowest listing 80c, −20% against the 24 hours around it")),
        "{fours:?}"
    );
    assert!(page.contains(r#"<g class="cell cheap">"#));
    // Nine in ten cells are at 0%, so the scale is the least it goes, 10%: a copper either
    // way doesn't read as a pattern.
    assert!(page.contains("full colour at ±10% or more"));
    // Each chart says how to read it, and folds how it's worked out with the doc on it.
    let folds = method_folds(&page);
    let docs: Vec<&str> = folds.iter().map(|(_, doc)| doc.as_str()).collect();
    assert_eq!(
        docs,
        [
            "architecture.md#an-items-page",
            "time-of-day.md",
            "time-of-day.md"
        ],
        "candles, time of day, heatmap"
    );
    assert!(
        folds[0]
            .0
            .contains("Each candle opens where the one before closed")
    );
    assert!(
        folds[1]
            .0
            .contains("measured against the median of the 24 hours around it")
    );
    assert!(
        folds[2]
            .0
            .contains("within nine hours of the first or last snapshot kept")
    );

    // Read in US Eastern time, Light Leather's dip is at 22:00, and the links keep the clock.
    let (_, page) = app
        .get("/auctions/items/2318?region=eu&house=113&tz=et")
        .await;
    assert_eq!(picked(&page)[3], "ET");
    let hours = titles(&page, r#"<g class="hour">"#);
    assert!(hours[22].contains("lowest listing −20%"), "{}", hours[22]);
    assert!(hours[4].contains("lowest listing 0%"), "{}", hours[4]);
    let (_, page) = app
        .get("/auctions/items/2589?region=eu&house=113&tz=et")
        .await;
    assert!(
        page.contains(
            r#"href="/auctions/items/2589?region=eu&amp;house=113&amp;res=day&amp;tz=et""#
        )
    );
    // Picking realm time again drops it from the link.
    assert!(page.contains(r#"href="/auctions/items/2589?region=eu&amp;house=113&amp;res=hour""#));
}

#[tokio::test]
async fn an_items_chart_figures_are_tables_too() {
    use zesquad_core::auctions::DAY;
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    let today = db::now().div_euclid(DAY) * DAY;
    seed_hours(&app.db().await, today).await;
    let (_, page) = app.get("/auctions/items/2589?region=eu&house=113").await;

    // What the tooltips say, in a table under each chart, for keyboards, touch and screen
    // readers; the hints say how to get them, and the candles' that they're on UTC.
    assert!(page.contains("a candle an hour, times in UTC:"));
    assert!(page.contains("Hover a candle for its figures, or show them as a table"));
    assert!(page.contains("Hover an hour for its figures, or show them as a table"));
    let tables = figure_tables(&page);
    assert_eq!(tables.len(), 3, "candles, hours, heatmap");

    // The candles: the last day's, newest first, as the tooltips have them.
    let (caption, rows) = &tables[0];
    assert!(caption.starts_with("The last 24 of "), "{caption}");
    assert!(caption.ends_with(" candles, newest first"), "{caption}");
    assert_eq!(rows.len(), 24);
    let candles = titles(&page, "<g class=\"bar ");
    let newest = candles.last().unwrap();
    assert!(newest.starts_with(&rows[0][0]), "{newest} {:?}", rows[0]);
    assert_eq!(rows[0].len(), 8);
    assert!(page.contains("<th>Candle (UTC)</th>"));

    // The hours on the page's clock, and the heatmap a row a day.
    let (caption, hours) = &tables[1];
    assert!(caption.starts_with("Each hour of the day in Central European time"));
    assert_eq!(hours.len(), 24);
    assert_eq!(hours[4][0], "04:00");
    assert!(
        hours[4][1].starts_with("−20%−20% to −20%"),
        "{:?}",
        hours[4]
    );
    assert_eq!(hours[4][3..], ["30", "3.0", "100"]);
    let (_, days) = &tables[2];
    assert_eq!(days[0].len(), 25, "a day and its 24 hours");
    let fours: Vec<&str> = days.iter().map(|d| d[5].as_str()).collect();
    assert!(
        fours.iter().filter(|p| **p == "−20%").count() >= 4,
        "{fours:?}"
    );
    assert!(
        days.iter().all(|d| d[11].is_empty() || d[11] == "0%"),
        "{days:?}"
    );
}

#[tokio::test]
async fn a_thin_market_is_drawn_without_confidence() {
    use zesquad_core::auctions::DAY;
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    let db = app.db().await;
    let today = db::now().div_euclid(DAY) * DAY;
    seed_hours(&db, today).await;
    let tiles = |page: &str| {
        let stats = &page[page.find(r#"<dl class="stats">"#).unwrap()..];
        stats[..stats.find("</dl>").unwrap()].to_owned()
    };

    // A deep enough market: its moves coloured, its hours drawn.
    let (_, page) = app.get("/auctions/items/2589?region=eu&house=113").await;
    assert!(!tiles(&page).contains("thin market"), "{}", tiles(&page));
    assert!(page.contains(r#"<svg class="heatmap""#));

    // Only the 3 sold in the hour to 05:00 CET a day: too few buyers for its hours or its
    // moves to mean much. The moves are muted and say so; the hours aren't drawn.
    sqlx::query("DELETE FROM auction_sales WHERE item_id = 2589 AND sold = 1")
        .execute(&db)
        .await
        .unwrap();
    let (_, page) = app.get("/auctions/items/2589?region=eu&house=113").await;
    let stats = tiles(&page);
    assert!(
        stats.contains(r#"<dt>24 hours</dt><dd class="thin">"#),
        "{stats}"
    );
    assert!(
        stats.contains(r#"<dd class="note"><span>thin market</span></dd>"#),
        "{stats}"
    );
    assert!(!stats.contains(r#"class="up""#) && !stats.contains(r#"class="down""#));
    assert!(page.contains("Not enough trade in this item in this house to read the time of day"));
    assert!(!page.contains(r#"<svg class="heatmap""#));
    assert!(!page.contains(r#"<svg class="hours-chart""#));
    // Nor is a thin move put in the link preview.
    let description = &page[page.find(r#"<meta name="description" content=""#).unwrap()..];
    let description = &description[..description.find('>').unwrap()];
    assert!(!description.contains("in 24 hours"), "{description}");
}

#[tokio::test]
async fn an_items_hours_are_read_on_the_visitors_clock() {
    use zesquad_core::auctions::DAY;
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    let today = db::now().div_euclid(DAY) * DAY;
    seed_hours(&app.db().await, today).await;

    // With the browser's clock known (Toronto keeps US Eastern time), that's the default and
    // the first choice, and the page isn't a guess.
    let browser = "zesquad_tz=America/Toronto";
    let page = app
        .get_with("/auctions/items/2318?region=eu&house=113", browser)
        .await
        .text()
        .await
        .unwrap();
    assert_eq!(picked(&page)[3], "Toronto (yours)");
    assert!(page.contains("Each hour of the day in Toronto time"));
    assert!(!page.contains("data-tz-guessed"));
    let hours = titles(&page, r#"<g class="hour">"#);
    assert!(hours[22].contains("lowest listing −20%"), "{}", hours[22]);
    // Realm time is now a pick like the others, kept in the links.
    assert!(page.contains(
        r#"href="/auctions/items/2318?region=eu&amp;house=113&amp;res=hour&amp;tz=cet""#
    ));
    // A picked clock beats the browser's; a zone that isn't one is ignored.
    let page = app
        .get_with("/auctions/items/2318?region=eu&house=113&tz=cet", browser)
        .await
        .text()
        .await
        .unwrap();
    assert_eq!(picked(&page)[3], "CET");
    let page = app
        .get_with(
            "/auctions/items/2318?region=eu&house=113",
            "zesquad_tz=Mars/Base",
        )
        .await
        .text()
        .await
        .unwrap();
    assert_eq!(picked(&page)[3], "CET");
    // Any zone can be shared in a link: it's offered beside the presets.
    let (_, page) = app
        .get("/auctions/items/2318?region=eu&house=113&tz=Asia%2FKolkata")
        .await;
    assert_eq!(picked(&page)[3], "Kolkata");
    assert!(page.contains("Each hour of the day in Kolkata time"));
    assert!(page.contains("&amp;res=day&amp;tz=Asia%2FKolkata"));
}

#[tokio::test]
async fn the_auction_overview_narrows_to_a_faction_and_a_ruleset() {
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    seed_overview(&app.db().await).await;
    let squash = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let lists = |page: &str| -> Vec<String> {
        overview_lists(page)
            .iter()
            .map(|(_, rows)| squash(rows))
            .collect()
    };

    // Horde PvP alone: its moves, no Alliance bargains, its own markets.
    let (_, page) = app
        .get("/auctions?region=eu&faction=horde&ruleset=pvp")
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
    let (_, page) = app.get("/auctions?ruleset=pve").await;
    assert_eq!(picked(&page), ["Europe", "Both", "PvE"]);
    let rows = lists(&page);
    assert_eq!((rows[0].as_str(), rows[3].as_str()), ("", ""));
    assert_eq!(
        rows[2],
        "Made-up Item 2589PvE houses 10c 50c Alliance by 80%"
    );
    assert!(page.contains("on sale now in both PvE houses,"));

    // Alliance: the bargains, and gaps still.
    let (_, page) = app.get("/auctions?faction=alliance").await;
    let rows = lists(&page);
    assert!(rows[3].starts_with("Made-up Item 2592Alliance PvP"));
    assert!(rows[2].contains("PvE houses"));
    assert!(page.contains("on sale now in both Alliance houses,"));

    // Unknown choices are all.
    let (status, page) = app.get("/auctions?faction=goblin&ruleset=rp").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(picked(&page), ["Europe", "Both", "All"]);
}

#[tokio::test]
async fn the_auction_overview_says_what_cooldown_crafts_make() {
    let app = app_with_auctions(false, None, false).await;
    let db = app.db().await;
    // Mooncloth (14342) from two Felcloth (14256): 85s profit on Horde PvP after the 5% cut,
    // 45c on Alliance PvP. Legionite (251290 from 251291 and 248819) loses 50s. Arcanite's crystal isn't on
    // sale, so it isn't shown.
    for (house, items) in [
        (113, vec![(14256, 10_000), (14342, 30_000)]),
        (
            110,
            vec![
                (14256, 10_000),
                (14342, 21_100),
                (251_291, 10_000),
                (248_819, 14_000),
                (251_290, 20_000),
                (12359, 5_000),
                (12360, 400_000),
            ],
        ),
    ] {
        seed_house(&db, house, &items).await;
    }

    let crafts = |page: String| {
        let lists = overview_lists(&page);
        let (_, rows) = lists.iter().find(|(t, _)| t == "Cooldown crafts").unwrap();
        rows.split_whitespace().collect::<Vec<_>>().join(" ")
    };

    // Nothing picked yet: the first house, Alliance PvP, and a way to pick on the cooldowns page.
    let (_, page) = app.get("/auctions").await;
    assert!(page.contains(r#"<meta property="og:title" content="Auction house">"#));
    assert!(
        page.contains("in Alliance PvP: the first of these houses until you pick one"),
        "{page}"
    );
    assert!(page.contains(
        r#"<a href="/auctions/cooldowns?region=eu&amp;faction=alliance&amp;ruleset=pvp">"#
    ));
    assert_eq!(
        crafts(page),
        "Item 14342from 2 × Item 14256 2g 2g 11s 45c \
         Item 251290from Item 251291, Item 248819 2g 40s 2g −50s"
    );

    // The house picked last on an auction page: Horde PvP, where Legionite isn't on sale.
    let app = &app;
    let with_house = |path: &'static str| async move {
        let r = app.get_with(path, "zesquad_house=eu-113").await;
        r.text().await.unwrap()
    };
    let page = with_house("/auctions").await;
    assert!(page.contains("in Horde PvP: the house you picked last."));
    assert_eq!(crafts(page), "Item 14342from 2 × Item 14256 2g 3g 85s");

    // Unless the overview is filtered to other houses: then the first of those.
    let page = with_house("/auctions?faction=alliance").await;
    assert!(crafts(page).starts_with("Item 14342from 2 × Item 14256 2g 2g 11s 45c"));
}

#[tokio::test]
async fn the_waylaid_page_prices_a_favor_from_each_crate() {
    let app = app_with_auctions(false, None, false).await;
    let db = app.db().await;
    // Horde PvP: an empty Apprentice Herbs crate at 10s, and 10 Earthroot at 2s each fill it
    // (Peacebloom is cheaper, but 10 aren't the 20 it takes). 10 Bronze Bars at 3s fill an
    // Apprentice Ingots crate, which isn't on sale.
    seed_house(
        &db,
        113,
        &[(248_682, 1_000), (2449, 200), (2447, 100), (2841, 300)],
    )
    .await;

    let (status, page) = app
        .get("/auctions/waylaid?region=eu&faction=horde&ruleset=pvp")
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(picked_pages(&page), ["Waylaid crates"]);
    let rows: Vec<String> = page
        .split("<tbody>")
        .nth(1)
        .unwrap()
        .split("<tr>")
        .skip(1)
        .map(|r| text_of(r).split_whitespace().collect::<Vec<_>>().join(" "))
        .collect();
    assert_eq!(rows.len(), 30);
    // Buying the crate too: 30s for 5 Favor is 6s each, less the 50c each pays back.
    assert_eq!(
        rows[0],
        "Waylaid Crate: Apprentice Herbs Level 10 · fill with 20 Peacebloom or 20 Silverleaf \
         or 10 Earthroot or 10 Mageroyal or 10 Briarthorn 5 10 s 20 s 10 Earthroot 3 s 50 c \
         5 s 50 c"
    );
    // No crate on sale: after those that have one.
    assert!(
        rows[1].ends_with("10 not on sale 30 s 10 Bronze Bar 2 s 50 c —"),
        "{}",
        rows[1]
    );
    assert!(
        rows[29].contains("not on sale not on sale — —"),
        "{}",
        rows[29]
    );
    assert!(
        page.contains(r#"<meta property="og:title" content="Waylaid crates: Horde PvP, Europe">"#)
    );
    // Sorted by a header: the bundle alone puts Herbs (20s) before Ingots (30s); a Favor in a
    // crate found puts Ingots (2s 50c) before Herbs (3s 50c); the crate, Apprentice first and
    // by name. The house links keep the sort.
    let names = |page: &str| -> Vec<String> {
        page.split("<tbody>")
            .nth(1)
            .unwrap()
            .split("<tr>")
            .skip(1)
            .map(|r| {
                let r = &r[r.find("Waylaid Crate: ").unwrap() + 15..];
                r[..r.find('<').unwrap()].to_owned()
            })
            .collect()
    };
    let sorted = |by: &'static str| {
        let app = &app;
        async move {
            let (_, page) = app
                .get(&format!(
                    "/auctions/waylaid?region=eu&faction=horde&ruleset=pvp&sort={by}"
                ))
                .await;
            page
        }
    };
    let page = sorted("bundle").await;
    assert_eq!(names(&page)[..2], ["Apprentice Herbs", "Apprentice Ingots"]);
    assert!(page.contains(r#"<th class="num" aria-sort="ascending"><a href="/auctions/waylaid?region=eu&amp;faction=horde&amp;ruleset=pvp&amp;sort=bundle">"#));
    assert!(page.contains(
        r#"href="/auctions/waylaid?region=eu&amp;faction=alliance&amp;ruleset=pvp&amp;sort=bundle""#
    ));
    let page = sorted("found").await;
    assert_eq!(names(&page)[..2], ["Apprentice Ingots", "Apprentice Herbs"]);
    let page = sorted("crate").await;
    assert_eq!(
        names(&page)[..3],
        [
            "Apprentice Curiosities",
            "Apprentice Fabrics",
            "Apprentice Herbs"
        ]
    );
    assert_eq!(names(&page)[29], "Flowering Artisan Herbs");
}

#[tokio::test]
async fn a_favor_paying_back_more_than_it_costs_shows_the_silver_left_over() {
    let app = app_with_auctions(false, None, false).await;
    let db = app.db().await;
    // Horde PvP: 2 Large Glimmering Shards at 1c fill an Apprentice Curiosities crate for 1c a
    // Favor, 49c less than each pays back; 10 Earthroot at 2s fill an Apprentice Herbs crate
    // for 3s 50c a Favor.
    seed_house(&db, 113, &[(11084, 1), (2449, 200)]).await;

    for sort in ["", "&sort=found", "&sort=bundle"] {
        let (status, page) = app
            .get(&format!(
                "/auctions/waylaid?region=eu&faction=horde&ruleset=pvp{sort}"
            ))
            .await;
        assert_eq!(status, StatusCode::OK);
        let rows: Vec<String> = page
            .split("<tbody>")
            .nth(1)
            .unwrap()
            .split("<tr>")
            .skip(1)
            .map(|r| text_of(r).split_whitespace().collect::<Vec<_>>().join(" "))
            .collect();
        // The gain sorts before any cost.
        assert!(
            rows[0].ends_with("5 not on sale 2 c 2 Large Glimmering Shard + 49 c back —"),
            "{sort}: {}",
            rows[0]
        );
        assert!(rows[1].contains("Apprentice Herbs"), "{sort}: {}", rows[1]);
        assert!(page.contains(r#"<td class="num up">+<span class="money">"#));
    }
}

#[tokio::test]
async fn the_potions_page_prices_each_brew_in_its_section() {
    let app = app_with_auctions(false, None, false).await;
    let db = app.db().await;
    seed_items(
        &db,
        &[
            (13463, "Dreamfoil", None, serde_json::json!({})),
            (13467, "Icecap", None, serde_json::json!({})),
            (
                8925,
                "Crystal Vial",
                None,
                serde_json::json!({"purchase_price": 400}),
            ),
            (
                3371,
                "Empty Vial",
                None,
                serde_json::json!({"purchase_price": 4}),
            ),
        ],
    )
    .await;
    // Horde PvP: a Major Mana Potion from 3 Dreamfoil at 20s, 2 Icecap at 30s and a vendor's
    // 4s Crystal Vial sells at 2g. A Minor Mana Potion's Mageroyal and Peacebloom are on sale
    // but not the potion. A Flask of the Titans is, but not 30 Gromsblood or a Black Lotus.
    seed_house(
        &db,
        113,
        &[
            (13463, 2_000),
            (13467, 3_000),
            (13444, 20_000),
            (785, 100),
            (2447, 50),
            (13510, 500_000),
            (8846, 100),
        ],
    )
    .await;

    let (status, page) = app
        .get("/auctions/potions?region=eu&faction=horde&ruleset=pvp")
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(picked_pages(&page), ["Potions"]);
    assert!(page.contains(r#"<meta property="og:title" content="Potions: Horde PvP, Europe">"#));
    // The Major Mana Potion costs 1g 24s and sells for 1g 90s after the cut: 66s buying the
    // herbs, 72s over selling them (each would have left 95% of its price). The Minor Mana
    // Potion and Minor Rejuvenation Potion can be made but not sold here: after, cheapest
    // first.
    let recovery = section_text(&page, r#"<section class="overview-list" id="recovery">"#);
    assert!(
        recovery.contains(
            "Bought Major Mana Potion from 3 × Dreamfoil, 2 × Icecap, Crystal Vial (vendor) · \
             Alchemy 1 g 24 s 2 g 72 s 66 s Minor Mana Potion"
        ),
        "{recovery}"
    );
    assert!(
        recovery.contains(
            "Minor Mana Potion from Item 785, Item 2447, Empty Vial (vendor) · \
             Alchemy 1 s 54 c not on sale — — Minor Rejuvenation Potion"
        ),
        "{recovery}"
    );
    assert!(
        recovery.ends_with("8 more have neither their reagents nor their result on sale here."),
        "{recovery}"
    );
    // A flask on sale whose reagents aren't: its price, but no cost.
    let flasks = section_text(&page, r#"<section class="overview-list" id="flasks">"#);
    assert!(
        flasks.contains(
            "Flask of the Titans from 30 × Item 8846, 10 × Item 13423, Item 13468, \
             Crystal Vial (vendor) · Alchemy not on sale 50 g — —"
        ),
        "{flasks}"
    );
    assert!(page.contains(r##"<a class="segment" href="#flasks">Flasks</a>"##));
}

#[tokio::test]
async fn the_cooldowns_page_prices_each_craft_in_the_house_picked() {
    let app = app_with_auctions(false, None, false).await;
    let db = app.db().await;
    seed_items(
        &db,
        &[
            (14342, "Mooncloth", None, serde_json::json!({})),
            (14256, "Felcloth", None, serde_json::json!({})),
        ],
    )
    .await;
    // Mooncloth from two Felcloth at 1g: 3g on Horde PvP. Arcanite's bar and crystal are on
    // sale there too, but not the bar it makes.
    seed_house(
        &db,
        113,
        &[
            (14256, 10_000),
            (14342, 30_000),
            (12359, 5_000),
            (12363, 600_000),
        ],
    )
    .await;
    // Horde PvE's last snapshot is eight days old: not a price now.
    let old = db::now() - 8 * 24 * 3_600;
    seed_house_at(&db, 114, old, &[(14256, 10_000), (14342, 30_000)]).await;

    // Nothing picked yet: the region's first house, Alliance PvP, never collected here, and
    // the page asks for the visitor's house.
    let (status, page) = app.get("/auctions/cooldowns").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(picked_pages(&page), ["Cooldowns"]);
    assert_eq!(picked(&page), ["Europe", "Alliance PvP"]);
    assert!(page.contains("Pick the house you trade in"));
    assert!(page.contains("No prices from the Alliance PvP house in the last 7 days"));
    // A link to it previews as the page and its house, not as the site.
    assert!(
        page.contains(r#"<meta property="og:title" content="Cooldowns: Alliance PvP, Europe">"#)
    );
    assert!(page.contains(
        "<meta property=\"og:description\" content=\"What each cooldown craft makes in \
         Alliance PvP, Europe, buying"
    ));

    // Horde PvP, picked in the link: remembered.
    let response = app
        .http
        .get(format!(
            "{}/auctions/cooldowns?region=eu&faction=horde&ruleset=pvp",
            app.base
        ))
        .send()
        .await
        .unwrap();
    let cookie = response.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .to_owned();
    assert!(cookie.starts_with("zesquad_house=eu-113;"), "{cookie}");
    let page = response.text().await.unwrap();
    assert_eq!(picked(&page), ["Europe", "Horde PvP"]);
    assert!(!page.contains("Pick the house you trade in"));
    let table = {
        let at = page.find(r#"<table class="data market decide">"#).unwrap();
        let table = &page[at..at + page[at..].find("</table>").unwrap()];
        text_of(table)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    // Mooncloth first, as it pays: 3g less the 5% cut is 2g 85s. Your own Felcloth would
    // have left 95s each: 95s, 24s a day over 95 hours. Bought at 1g each: 85s, 21s 47c.
    // Arcanite's bar isn't on sale, so it can't be priced and goes last.
    assert!(
        table.starts_with(
            "Craft Reagents Sells for Profit over selling your reagents Vs selling Profit, buying them Bought \
             Mooncloth Tailoring 250 · from 2 × Felcloth, every 95 hours 2 g 3 g \
             95 s 24 s a day 85 s 21 s 47 c a day"
        ),
        "{table}"
    );
    assert!(
        table.contains("every 47 hours, shared with Transmute: Legionite"),
        "{table}"
    );
    let arcanite = table.find("Transmute: Arcanite").unwrap();
    assert!(
        table[arcanite..].contains("60 g 50 s not on sale — —"),
        "{table}"
    );
    // An item opens on the house shown.
    assert!(page.contains(r#"href="/auctions/items/14342?region=eu&amp;house=113""#));
    // The links to the other pages keep it.
    assert!(
        page.contains(r#"href="/auctions/processing?region=eu&amp;faction=horde&amp;ruleset=pvp""#)
    );

    // Remembered from the cookie.
    let page = app
        .get_with("/auctions/cooldowns", "zesquad_house=eu-113")
        .await
        .text()
        .await
        .unwrap();
    assert_eq!(picked(&page), ["Europe", "Horde PvP"]);
    // An old snapshot isn't now.
    let (_, page) = app
        .get("/auctions/cooldowns?region=eu&faction=horde&ruleset=pve")
        .await;
    assert!(page.contains("No prices from the Horde PvE house in the last 7 days"));
    // From the overview.
    let (_, page) = app.get("/auctions").await;
    assert_eq!(picked_pages(&page), ["Overview"]);
    assert!(page.contains(r#"href="/auctions/cooldowns?region=eu""#));
}

#[tokio::test]
async fn a_craft_costs_the_same_on_its_item_page_and_the_cooldowns_page() {
    let app = app_with_auctions(false, None, false).await;
    let db = app.db().await;
    // Arcane Crystals: 37 at 15g and ten at 25g, so the median says 25g, but a transmute
    // needs only one and can have it for 15g. A Thorium Bar at 1g, the Arcanite Bar at 32g.
    let now = db::now();
    seed_house(
        &db,
        111,
        &[(12359, 10_000), (12363, 250_000), (12360, 320_000)],
    )
    .await;
    seed_listings(&db, 111, now, &[(12363, 150_000, 37)]).await;

    // 32g less the 5% cut is 30g 40s, 14g 40s more than the 16g of reagents.
    let profit = "14 g 40 s";
    let (_, page) = app
        .get("/auctions/cooldowns?region=eu&faction=alliance&ruleset=pve")
        .await;
    let row = {
        let at = page.find("Transmute: Arcanite</a>").expect("arcanite");
        let row = &page[at..at + page[at..].find("</tr>").unwrap()];
        text_of(row)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    assert!(row.contains("16 g 32 g"), "{row}");
    assert!(row.contains(profit), "{row}");
    let page = app.get("/auctions/items/12360?region=eu&house=111").await.1;
    let panel = &page[page.find(r#"<section class="panel crafting">"#).unwrap()..];
    let panel = text_of(&panel[..panel.find("</section>").unwrap()])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        panel.contains(&format!("Profit buying the reagents {profit}")),
        "{panel}"
    );
}

#[tokio::test]
async fn the_processing_page_says_whether_processing_pays() {
    let app = app_with_auctions(false, None, false).await;
    let db = app.db().await;
    seed_items(
        &db,
        &[
            (2589, "Linen Cloth", Some(5), serde_json::json!({})),
            (2996, "Bolt of Linen Cloth", Some(5), serde_json::json!({})),
            (783, "Light Hide", Some(6), serde_json::json!({})),
            (4231, "Cured Light Hide", Some(6), serde_json::json!({})),
            (
                4289,
                "Salt",
                None,
                serde_json::json!({"purchase_price": 50}),
            ),
        ],
    )
    .await;
    seed_house(
        &db,
        110,
        &[(2589, 100), (2996, 300), (783, 1_000), (4231, 500)],
    )
    .await;

    let (status, page) = app.get("/auctions/processing").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(picked_pages(&page), ["Processing"]);
    // A bolt sells for 3s, 2s 85c after the cut; two Linen Cloth would have left 1s 90c:
    // 95c more, or 85c buying them at 2s.
    let cloth = section_text(&page, r#"id="cloth""#);
    assert!(
        cloth.contains("Bolt of Linen Cloth from 2 × Linen Cloth · Tailoring 3 s 2 s 95 c 85 c"),
        "{cloth}"
    );
    // Curing a hide loses both ways (4s 75c after the cut against 9s 50c for the hide and
    // 50c of salt), so it's folded away.
    let leather = section_text(&page, r#"id="leather""#);
    assert!(
        leather
            .contains("Nothing here pays in this house right now. 1 that loses either way Makes"),
        "{leather}"
    );
    assert!(
        leather.contains(
            "Cured Light Hide from Light Hide, Salt (vendor) · Leatherworking 5 s 10 s 50 c \
             − 5 s 25 c − 5 s 75 c"
        ),
        "{leather}"
    );
    assert!(page.contains(r##"<a class="segment" href="#cloth">Bolts of cloth</a>"##));
    // Leaded Vials were never seen, so nothing knows their price yet: they're queued to be
    // looked up with the items seen at houses.
    let queued: Option<(i64,)> = sqlx::query_as("SELECT id FROM items WHERE id = 3372")
        .fetch_optional(&db)
        .await
        .unwrap();
    assert_eq!(queued, Some((3372,)));
    // Only what can be priced here: no essences are on sale.
    assert!(!page.contains("Medium Leather") && !page.contains("Item 2319"));
    assert!(!page.contains("<h3>Enchanting essences</h3>"));
}

#[tokio::test]
async fn a_materials_page_shows_that_kind_on_sale() {
    let app = app_with_auctions(false, None, false).await;
    let db = app.db().await;
    seed_items(
        &db,
        &[
            (14256, "Felcloth", Some(5), serde_json::json!({"level": 50})),
            (
                2589,
                "Linen Cloth",
                Some(5),
                serde_json::json!({"level": 5}),
            ),
            (
                14047,
                "Runecloth",
                Some(5),
                serde_json::json!({"level": 50}),
            ),
            (
                2770,
                "Copper Ore",
                Some(7),
                serde_json::json!({"level": 10}),
            ),
            (
                2320,
                "Coarse Thread",
                Some(5),
                serde_json::json!({"level": 5}),
            ),
            (
                2996,
                "Bolt of Linen Cloth",
                Some(5),
                serde_json::json!({"level": 10}),
            ),
        ],
    )
    .await;
    seed_house(
        &db,
        110,
        &[
            (14256, 30_000),
            (2589, 60),
            (2770, 25),
            (2320, 10),
            (2996, 200),
        ],
    )
    .await;

    let (status, page) = app.get("/auctions/materials/cloth").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(picked_pages(&page), ["Cloth"]);
    assert!(
        page.contains("<h2>Cloth <span class=\"house-name\">· Alliance PvP, Europe</span></h2>")
    );
    // Lowest level first; Runecloth isn't on sale, the ore isn't cloth.
    let linen = page.find(">Linen Cloth</a>").expect("linen");
    let felcloth = page.find(">Felcloth</a>").expect("felcloth");
    assert!(linen < felcloth);
    assert!(!page.contains("Runecloth") && !page.contains("Copper Ore"));
    // By where it comes from: cloth, then bolts made from it, then thread from vendors.
    let at = |text: &str| page.find(text).unwrap_or_else(|| panic!("no {text}"));
    assert!(at("<h3>From humanoids</h3>") < linen && felcloth < at("<h3>Made from them</h3>"));
    assert!(at("<h3>Made from them</h3>") < at(">Bolt of Linen Cloth</a>"));
    assert!(at("<h3>From vendors</h3>") < at(">Coarse Thread</a>"));
    assert!(!page.contains("<h3>Not sorted yet</h3>"));
    assert_eq!(picked(&page), ["Europe", "Alliance PvP", "Level"]);

    // Dearest first, and the house links keep it.
    let (_, page) = app.get("/auctions/materials/cloth?sort=price").await;
    assert_eq!(picked(&page), ["Europe", "Alliance PvP", "Price"]);
    assert!(page.find(">Felcloth</a>").unwrap() < page.find(">Linen Cloth</a>").unwrap());
    assert!(page.contains(
        r#"href="/auctions/materials/cloth?region=eu&amp;faction=horde&amp;ruleset=pvp&amp;sort=price""#
    ));
    // One house, so no region heading over its table.
    assert!(!page.contains(r#"<h3 class="region">"#));
    // An item's page opens on the house shown.
    assert!(page.contains(r#"href="/auctions/items/2589?region=eu&amp;house=110""#));

    // Another house has none.
    let (_, page) = app
        .get("/auctions/materials/cloth?region=eu&faction=horde&ruleset=pvp")
        .await;
    assert!(page.contains("No prices from the Horde PvP house"));

    let (_, page) = app.get("/auctions/materials/ore").await;
    assert_eq!(picked_pages(&page), ["Metal &amp; stone"]);
    assert!(page.contains(">Copper Ore</a>"));
    let (status, _) = app.get("/auctions/materials/silk").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_auction_overview_is_ranked_once_until_its_data_changes() {
    use zesquad::services::rankings;
    use zesquad_core::auctions::{ItemPrices, Snapshot};

    let app = app_with_auctions(false, None, false).await;
    let db = app.db().await;
    seed_overview(&db).await;
    let stored = async || db::ranking(&db, Region::Eu).await.unwrap();
    assert_eq!(stored().await, None);

    // The first visit ranks and stores it; the sync then finds nothing to do.
    let (_, page) = app.get("/auctions").await;
    let first = stored().await.expect("stored by the visit");
    assert_eq!(first.version, rankings::VERSION);
    let gaps = |page: &str| {
        let rows = overview_lists(page)[2].1.clone();
        rows.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    assert!(gaps(&page).contains("PvE houses 10c 50c"));
    let now = db::now();
    assert!(!db::refresh_ranking(&db, Region::Eu).await.unwrap());

    // What's stored is what's shown: a ranking that only changed in the database shows as is.
    let changed = first.ranked.replace("\"horde\":50", "\"horde\":70");
    assert_ne!(changed, first.ranked);
    let edited = db::StoredRanking {
        ranked: changed,
        ..first.clone()
    };
    db::store_ranking(&db, Region::Eu, &edited).await.unwrap();
    let (_, page) = app.get("/auctions").await;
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
    db::store_auctions(&db, Region::Eu, 114, now + 120, &snapshot)
        .await
        .unwrap();
    assert!(db::refresh_ranking(&db, Region::Eu).await.unwrap());
    assert_ne!(stored().await.unwrap().source, first.source);
    let (_, page) = app.get("/auctions").await;
    assert!(gaps(&page).contains("PvE houses 10c 90c"));

    // So does a new version of the rules, or a ranking that can't be read.
    for broken in [
        db::StoredRanking {
            version: rankings::VERSION - 1,
            ..stored().await.unwrap()
        },
        db::StoredRanking {
            ranked: "{}".into(),
            ..stored().await.unwrap()
        },
    ] {
        db::store_ranking(&db, Region::Eu, &broken).await.unwrap();
        assert!(db::refresh_ranking(&db, Region::Eu).await.unwrap());
    }
}

#[tokio::test]
async fn rising_and_falling_share_one_hint() {
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    seed_overview(&app.db().await).await;
    let (_, page) = app.get("/auctions").await;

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

#[tokio::test]
async fn the_overview_folds_how_its_lists_are_worked_out() {
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    seed_overview(&app.db().await).await;
    let (_, page) = app.get("/auctions").await;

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

#[tokio::test]
async fn the_auction_pages_get_a_wider_column() {
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions/items/2318?region=eu", "Light Leather")
        .await;
    // The auction pages are tables and charts, so they get the room; the rest keep theirs.
    for path in [
        "/auctions",
        "/auctions/items/2318?region=eu",
        "/auctions/items/2318?region=eu&q=ITEM",
    ] {
        let (_, page) = app.get(path).await;
        assert!(page.contains(r#"<body class="wide">"#), "{path}");
    }
    let (_, squads) = app.get("/squads").await;
    assert!(squads.contains("<body>"));
}

#[tokio::test]
async fn battle_net_is_left_alone_for_as_long_as_a_429_asks() {
    use zesquad_core::auctions::followed;

    let Idle { fake, dir, laravel } = idle_app().await;
    let db = db::open(&dir.path().join("zesquad.db")).await;
    let sync = AuctionSync(laravel);
    let eu = |id| {
        followed()
            .find(|h| h.region == Region::Eu && h.id == id)
            .unwrap()
    };
    sync.update(eu(110), 1_000).await.unwrap();
    let item_requests = || fake.item_requests.lock().unwrap().len();
    let dump_requests = || fake.auction_requests.lock().unwrap().len();
    let media_requests = || fake.media_requests.load(Ordering::SeqCst);

    // A 429 ends the round after one request, and the item isn't marked as failed.
    fake.items_limited.store(true, Ordering::SeqCst);
    sync.learn_items().await.unwrap();
    sync.learn_icons().await.unwrap();
    assert_eq!(item_requests(), 1);
    assert_eq!(media_requests(), 0, "icons wait too");
    assert_eq!(db::item_counts(&db).await.unwrap().failed, 0);

    // Until the Retry-After has passed nothing at all is sent, dumps included.
    fake.items_limited.store(false, Ordering::SeqCst);
    sync.learn_items().await.unwrap();
    sync.learn_icons().await.unwrap();
    assert_eq!(item_requests(), 1, "no item lookups while paused");
    assert_eq!(media_requests(), 0, "no icon lookups while paused");
    let dumps = dump_requests();
    sync.update(eu(113), 2_000).await.unwrap();
    assert_eq!(dump_requests(), dumps, "no dumps while paused");
    let status = db::house_status(&db, Region::Eu, 113).await.unwrap();
    assert!(status.error.unwrap().contains("429"));
    assert_eq!(db::item_counts(&db).await.unwrap().forever, 0);

    // Then lookups carry on where they stopped.
    tokio::time::sleep(Duration::from_millis(1_100)).await;
    sync.learn_items().await.unwrap();
    sync.learn_icons().await.unwrap();
    let counts = db::item_counts(&db).await.unwrap();
    assert_eq!((counts.forever, counts.classic, counts.missing), (4, 1, 1));
    assert_eq!(media_requests(), 6, "each item's icon, once");
    assert_eq!(counts.icons, 5);
}

#[tokio::test]
async fn followed_auction_dumps_are_archived() {
    let app = app_with_auctions(true, None, true).await;
    // Every dump fetched is uploaded after the round; US 111 is down.
    let mut archived = Vec::new();
    for _ in 0..100 {
        archived = app.fake.archived.lock().unwrap().keys().cloned().collect();
        if archived.len() >= 14 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(archived.len(), 14, "{archived:?}");
    assert!(
        archived.contains(&"zesquad/us/110/2026-11-20/20261120T202348Z-items.json.zst".to_owned()),
        "{archived:?}"
    );
    assert!(!archived.iter().any(|k| k.starts_with("zesquad/us/111/")));
}

#[cfg(feature = "s3")]
#[tokio::test]
async fn new_auction_dumps_are_archived_until_uploaded() {
    use zesquad_core::auctions::followed;

    let Idle { fake, dir, laravel } = idle_app().await;
    let spool = dir.path().join("archive");
    let sync = AuctionSync(laravel);
    let eu = |id| {
        followed()
            .find(|h| h.region == Region::Eu && h.id == id)
            .unwrap()
    };
    let waiting = |key: &str| spool.join(key);

    // Each new dump is kept as sent, named by its Last-Modified, until it's uploaded.
    fake.archive_down.store(true, Ordering::SeqCst);
    sync.update(eu(110), 1_000).await.unwrap();
    let items = "eu/110/2026-11-20/20261120T202348Z-items.json.zst";
    let commodities = "eu/110/2026-11-20/20261120T202348Z-commodities.json.zst";
    assert_eq!(
        unzstd(&std::fs::read(waiting(items)).unwrap()),
        fixture("auctions")
    );
    assert_eq!(
        unzstd(&std::fs::read(waiting(commodities)).unwrap()),
        fixture("commodities")
    );

    // While the bucket is down, they wait.
    assert!(sync.upload().await.is_err());
    assert!(waiting(items).exists());
    assert!(fake.archived.lock().unwrap().is_empty());

    // Then they're uploaded and removed, day folder and all.
    fake.archive_down.store(false, Ordering::SeqCst);
    assert_eq!(sync.upload().await.unwrap(), 2);
    assert!(!waiting(items).exists() && !waiting(commodities).exists());
    assert!(!spool.join("eu/110/2026-11-20").exists());
    {
        let archived = fake.archived.lock().unwrap();
        assert_eq!(
            unzstd(&archived[&format!("zesquad/{items}")]),
            fixture("auctions")
        );
        assert_eq!(archived.len(), 2);
    }

    // A dump that hasn't changed isn't kept again.
    sync.update(eu(110), 2_000).await.unwrap();
    assert_eq!(sync.upload().await.unwrap(), 0);

    // Nor one only fetched again to complete a snapshot: when only EU 113's commodities
    // changed, only they are new.
    sync.update(eu(113), 1_000).await.unwrap();
    assert_eq!(sync.upload().await.unwrap(), 2);
    sync.update(eu(113), 2_000).await.unwrap();
    assert!(waiting("eu/113/2026-11-20/20261120T212348Z-commodities.json.zst").exists());
    assert!(!waiting("eu/113/2026-11-20/20261120T202348Z-items.json.zst").exists());
    assert_eq!(sync.upload().await.unwrap(), 1);
    let archived: Vec<String> = fake.archived.lock().unwrap().keys().cloned().collect();
    assert_eq!(
        archived,
        [
            "zesquad/eu/110/2026-11-20/20261120T202348Z-commodities.json.zst",
            "zesquad/eu/110/2026-11-20/20261120T202348Z-items.json.zst",
            "zesquad/eu/113/2026-11-20/20261120T202348Z-items.json.zst",
            "zesquad/eu/113/2026-11-20/20261120T212348Z-commodities.json.zst",
        ]
    );
    assert_eq!(sync.upload().await.unwrap(), 0, "nothing left");
}

#[tokio::test]
async fn unchanged_auction_dumps_are_not_downloaded_again() {
    use zesquad_core::auctions::followed;

    let Idle { fake, dir, laravel } = idle_app().await;
    let db = db::open(&dir.path().join("zesquad.db")).await;
    let sync = AuctionSync(laravel);
    let eu = |id| {
        followed()
            .find(|h| h.region == Region::Eu && h.id == id)
            .unwrap()
    };
    let requests = || std::mem::take(&mut *fake.auction_requests.lock().unwrap());

    // The first time, both dumps are fetched plainly and their Last-Modified kept.
    sync.update(eu(110), 1_000).await.unwrap();
    assert_eq!(requests(), ["eu/110", "eu/110/commodities"]);
    assert_eq!(
        db::auctions_modified(&db, Region::Eu, 110).await.unwrap(),
        db::DumpsModified {
            items: Some(DUMPS_MODIFIED.into()),
            commodities: Some(DUMPS_MODIFIED.into()),
        }
    );

    // Then Battle.net is asked whether they changed; they haven't, so nothing new is stored.
    sync.update(eu(110), 2_000).await.unwrap();
    assert_eq!(
        requests(),
        [
            "eu/110 if-modified-since",
            "eu/110/commodities if-modified-since"
        ]
    );
    let status = db::house_status(&db, Region::Eu, 110).await.unwrap();
    assert_eq!((status.snapshots, status.checked_at), (1, Some(2_000)));
    assert_eq!(status.error, None);

    // When only one dump changed, the other is fetched again to make a whole snapshot.
    sync.update(eu(113), 1_000).await.unwrap();
    requests();
    sync.update(eu(113), 2_000).await.unwrap();
    assert_eq!(
        requests(),
        [
            "eu/113 if-modified-since",
            "eu/113/commodities if-modified-since",
            "eu/113"
        ]
    );
    assert_eq!(
        db::house_status(&db, Region::Eu, 113)
            .await
            .unwrap()
            .checked_at,
        Some(2_000)
    );
}

#[tokio::test]
async fn sales_are_estimated_from_auctions_gone_by_the_next_dump() {
    use zesquad_core::auctions::followed;
    use zesquad_core::sales::ItemSales;

    let app = app_with_auctions(true, None, true).await;
    let page = app
        .wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    assert!(page.contains("Nothing yet: this needs a few hours of hourly dumps to compare."));
    let db = app.db().await;
    let sync = AuctionSync(app.laravel.clone());
    let eu110 = followed()
        .find(|h| h.region == Region::Eu && h.id == 110)
        .unwrap();

    // The first dumps were stored with nothing to compare them with.
    let week = db::now() - 7 * 86_400;
    let sales = db::sales_since(&db, Region::Eu, 110, None, week)
        .await
        .unwrap();
    assert_eq!((sales.seconds, sales.items.len()), (0, 0));

    // An hour on (by Last-Modified), what's gone with hours left, or shrank, sold; 1002 had
    // under half an hour left and may have expired, so it doesn't count. 2004 (3 of 2592 at
    // 60c) is gone too, but 2005 (at 40c) stayed untouched: commodities sell cheapest first,
    // so 2004 was cancelled.
    app.fake.next_dumps.store(true, Ordering::SeqCst);
    sync.update(eu110, db::now() + 1).await.unwrap();
    let sales = db::sales_since(&db, Region::Eu, 110, None, week)
        .await
        .unwrap();
    let sold = |item, sold, value| ItemSales {
        item,
        sold,
        value,
        high: 0,
    };
    assert_eq!(sales.seconds, 3_600);
    assert_eq!(sales.items, [sold(2589, 8, 80), sold(11208, 1, 1_600)]);

    // An hour compared is too little to show a rate; five more hours without sales make six.
    let (_, page) = app.get("/auctions?q=made-up").await;
    assert!(!page.contains("sold a day"), "{page}");
    for hour in 1..=5 {
        db::compared(&db, 110, db::now() - hour * 3_600, None).await;
    }

    // A search says about how many sell a day: 8 in 6 hours is 32.
    let (_, page) = app.get("/auctions?q=made-up%20item%202589").await;
    assert!(
        page.contains(r#"<span class="sub sold">≈32 sold a day</span>"#),
        "{page}"
    );
    assert!(page.contains("2 snapshots, about 32 sold a day"), "{page}");

    // The overview ranks what sold for the most a day, at the typical price now rather than
    // what the gone auctions asked (a cancelled one may have asked anything): 4 of 11208,
    // sold at 16s but 15s now, is 60s.
    let (_, page) = app.get("/auctions").await;
    let lists = overview_lists(&page);
    let (_, rows) = lists.iter().find(|(t, _)| t == "Most sold").unwrap();
    let squash = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    assert_eq!(
        squash(rows),
        "Made-up Item 11208 4 60s Made-up Item 2589 32 3s 20c"
    );

    // What to list 2589 at: 12 at 10c, 5 at 11c (new), 5 at 12c and 1 at 50c are up; buyers
    // took 8 in six hours and went no dearer than 10c, so only matching that is offered.
    let (_, page) = app.get("/auctions/items/2589?region=eu&house=110").await;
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
    let (_, page) = app.get("/auctions/items/11208?region=eu&house=113").await;
    assert!(page.contains("Not on sale in this house now"));
}

#[tokio::test]
async fn the_selling_ladder_skips_to_picks_far_up_it() {
    use zesquad_core::sales::{Listing, TimeLeft};
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    let db = app.db().await;
    let item = 424_242;
    // One unit at each of 40 prices, 1s to 1s 39c; two sold an hour, none dearer than 1s 35c.
    let listings: Vec<Listing> = (0..40)
        .map(|i| Listing {
            id: i + 1,
            item,
            quantity: 1,
            unit_price: Some(100 + i),
            time_left: TimeLeft::Long,
            commodity: true,
        })
        .collect();
    list_for_selling(&db, item, "Made-up Ladder Item", &listings, 135).await;

    // Fast waits behind up to 2 units, typical 16, patient 48 but no dearer than 1s 35c: the
    // first ten steps, then a gap to typical's, another to patient's, and the rest after.
    let (_, page) = app
        .get(&format!("/auctions/items/{item}?region=eu&house=110"))
        .await;
    let table = &page[page.find(r#"<table class="data ladder">"#).unwrap()..];
    let table = &table[..table.find("</table>").unwrap()];
    let squash = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let text = squash(&text_of(table));
    assert!(
        text.contains("1 s 9 c 1 9 about 4 hours of buying … 6 more, 1 s 10 c to 1 s 15 c 1 s 16 c 1 16 about 8 hours of buying ← Typical ← Typical"),
        "{text}"
    );
    assert!(
        text.contains("… 18 more, 1 s 17 c to 1 s 34 c 1 s 35 c 1 35 about 18 hours of buying ← Patient ← Patient and 4 more, dearer"),
        "{text}"
    );
    assert_eq!(table.matches("<tr").count(), 1 + 10 + 4 + 1, "{table}");
    // How to read the ladder, then how the waits are worked out, folded, with the doc.
    let selling = &page[page.find(r#"<section class="panel selling">"#).unwrap()..];
    let selling = &selling[..selling.find("</section>").unwrap()];
    assert!(selling.contains("match a price rather than undercut it. The waits are a best case."));
    let folds = method_folds(selling);
    assert_eq!(folds.len(), 1);
    assert_eq!(folds[0].1, "selling.md");
    assert!(
        folds[0]
            .0
            .contains("A listing sells once the units under it are bought"),
        "{}",
        folds[0].0
    );

    // What to list it at comes first, under the figures; then the charts it's read from,
    // then the other houses.
    let at = |heading: &str| page.find(heading).unwrap_or_else(|| panic!("{heading}"));
    let order = [
        r#"<dl class="stats">"#,
        "<h2>Listing it</h2>",
        "<h2>Typical price, units on sale and units sold</h2>",
        "<h2>Time of day</h2>",
        "In every house</h2>",
    ]
    .map(at);
    assert!(order.is_sorted(), "{order:?}");
}

#[tokio::test]
async fn nothing_is_suggested_when_everything_on_sale_is_dearer_than_buyers_pay() {
    use zesquad_core::sales::{Listing, TimeLeft};
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    let db = app.db().await;
    let item = 424_243;
    // On sale from 3g; buyers went no dearer than 1g.
    let listings: Vec<Listing> = (0..3)
        .map(|i| Listing {
            id: i + 1,
            item,
            quantity: 1,
            unit_price: Some(30_000 + i),
            time_left: TimeLeft::Long,
            commodity: true,
        })
        .collect();
    list_for_selling(&db, item, "Made-up Overpriced Item", &listings, 10_000).await;

    let (_, page) = app
        .get(&format!("/auctions/items/{item}?region=eu&house=110"))
        .await;
    let panel = selling_panel(&page);
    assert!(
        panel.contains("Everything on sale is dearer than buyers have paid in most hours, so there's no price to suggest."),
        "{panel}"
    );
    assert!(!page.contains(r#"class="pick""#), "{page}");
    // The ladder still shows what's on sale.
    assert!(panel.contains("3 g 1 0 first in line"), "{panel}");
}

/// Gold is grouped in thousands wherever an amount is shown, so a dear listing reads at a
/// glance: the fixture's 15,000g auction on the item page, and a listing dearer still.
#[tokio::test]
async fn gold_is_grouped_in_thousands() {
    use zesquad_core::sales::{Listing, TimeLeft};
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    let gold = |n: &str| {
        format!(r#"<span class="coin gold">{n}<span class="visually-hidden">g</span></span>"#)
    };

    let (_, page) = app.get("/auctions/items/19019?region=eu&house=110").await;
    assert!(page.contains(&gold("15,000")), "{page}");

    let db = app.db().await;
    let item = 424_244;
    let listings: Vec<Listing> = (0..3)
        .map(|i| Listing {
            id: i + 1,
            item,
            quantity: 1,
            unit_price: Some(12_345_670_000 + i),
            time_left: TimeLeft::Long,
            commodity: true,
        })
        .collect();
    list_for_selling(&db, item, "Made-up Dear Item", &listings, 10_000).await;
    let (_, page) = app
        .get(&format!("/auctions/items/{item}?region=eu&house=110"))
        .await;
    assert!(page.contains(&gold("1,234,567")), "{page}");
    assert!(!page.contains(&gold("1234567")), "{page}");
}

/// The typical price tile says what it is, and a change tile with no price that long before
/// says so. The 7 days change is there on the hourly chart too, though its snapshot from a
/// week before the last is older than the chart's first candle.
#[tokio::test]
async fn an_items_tiles_say_what_they_are_and_why_one_is_missing() {
    use zesquad_core::auctions::{DAY, ItemPrices, Snapshot};
    let app = app_with_auctions(true, None, false).await;
    let db = app.db().await;
    let prices = |item, median| ItemPrices {
        item,
        min_price: median / 2,
        median_price: median,
        quantity: 30,
        auctions: 6,
    };
    // The last snapshot ten minutes before the hour: a week before it is before the hour
    // the chart starts at.
    let hour = db::now().div_euclid(3_600) * 3_600;
    let last = hour - 600;
    // 424 250 on sale all week, 424 251 only for the last day.
    for (at, items) in [
        (last - 7 * DAY, vec![prices(424_250, 100)]),
        (last - DAY, vec![prices(424_250, 120), prices(424_251, 200)]),
        (last, vec![prices(424_250, 150), prices(424_251, 100)]),
    ] {
        let snapshot = Snapshot {
            items,
            fingerprint: u64::try_from(at).unwrap(),
        };
        db::store_auctions(&db, Region::Eu, 113, at, &snapshot)
            .await
            .unwrap();
    }
    let tiles = |page: &str| {
        let stats = &page[page.find(r#"<dl class="stats">"#).unwrap()..];
        let stats = &stats[..stats.find("</dl>").unwrap()];
        text_of(stats)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };

    let (_, page) = app
        .get("/auctions/items/424250?region=eu&house=113&res=hour")
        .await;
    let stats = tiles(&page);
    assert!(
        stats.starts_with("Typical price 1 s 50 c half on sale cost less"),
        "{stats}"
    );
    assert!(stats.contains("24 hours +25% 7 days +50%"), "{stats}");

    let (_, page) = app
        .get("/auctions/items/424251?region=eu&house=113&res=hour")
        .await;
    let stats = tiles(&page);
    assert!(
        stats.contains("24 hours −50% 7 days – no price from 7 days before"),
        "{stats}"
    );
}

#[tokio::test]
async fn a_price_left_out_of_listing_it_says_why() {
    use zesquad_core::sales::{Listing, TimeLeft};
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    let db = app.db().await;
    let item = 424_245;
    // 5 at 1s, 200 at 1s 10c, 3 at 5g; two sold an hour, none dearer than 1s 10c. Patient
    // would wait at 1s 10c too, as nobody pays 5g.
    let listing = |id, quantity, price| Listing {
        id,
        item,
        quantity,
        unit_price: Some(price),
        time_left: TimeLeft::Long,
        commodity: true,
    };
    let listings = [
        listing(1, 5, 100),
        listing(2, 200, 110),
        listing(3, 3, 50_000),
    ];
    list_for_selling(&db, item, "Made-up Steady Item", &listings, 110).await;

    let (_, page) = app
        .get(&format!("/auctions/items/{item}?region=eu&house=110"))
        .await;
    let panel = selling_panel(&page);
    assert_eq!(page.matches(r#"<div class="pick">"#).count(), 2, "{panel}");
    assert!(
        panel.contains(
            "No patient price: it would be the same as the typical one, as the next listing \
             up, at 5g, is dearer than buyers have paid in most hours."
        ),
        "{panel}"
    );
}

#[tokio::test]
async fn gear_says_why_it_has_no_price_to_list_at() {
    use zesquad_core::sales::{Listing, TimeLeft};
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    let db = app.db().await;
    let item = 424_244;
    // Seven of it in the items dump, one bid-only: buyers pick those by their stats, not
    // cheapest first. Six hours had one gone, at 50s.
    let listings: Vec<Listing> = (0..7)
        .map(|i| Listing {
            id: i + 1,
            item,
            quantity: 1,
            unit_price: (i < 6).then_some(5_000 + i * 100),
            time_left: TimeLeft::Long,
            commodity: false,
        })
        .collect();
    list_for_selling(&db, item, "Made-up Gear Item", &listings, 5_000).await;

    let (status, page) = app
        .get(&format!("/auctions/items/{item}?region=eu&house=110"))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("<h2>Time of day</h2>"), "{page}");
    let panel = selling_panel(&page);
    assert!(
        panel.contains("No price to suggest for gear: buyers pick each piece for its stats"),
        "{panel}"
    );
    // The five cheapest buyouts, then the rest, the bid-only one included.
    assert!(
        panel.contains("50 s , 51 s , 52 s , 53 s , 54 s , and 2 more."),
        "{panel}"
    );
    assert!(
        panel.contains(
            "Auctions gone over the last two weeks asked mostly 50 s . Some may have been"
        ),
        "{panel}"
    );
    assert!(!page.contains(r#"class="pick""#), "{page}");
    assert!(!page.contains(r#"class="data ladder""#), "{page}");
}

#[tokio::test]
async fn a_crafted_items_page_prices_its_reagents() {
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    let db = app.db().await;
    // Cerulean Dye (2 Frilled Lichen and an Empty Vial) and Mooncloth (2 Felcloth), with the
    // dye and lichen on sale in EU house 110 and the vial's vendor price in its item data.
    for (id, name, json) in [
        (249_409, "Cerulean Dye", serde_json::json!({})),
        (249_399, "Frilled Lichen", serde_json::json!({})),
        (
            3371,
            "Empty Vial",
            serde_json::json!({"purchase_price": 20, "purchase_quantity": 5}),
        ),
        (14342, "Mooncloth", serde_json::json!({})),
    ] {
        sqlx::query(
            "INSERT INTO items (id, fetched_at, source, name, quality, document)
             VALUES (?, ?, 'forever', ?, 'COMMON', ?)",
        )
        .bind(id)
        .bind(db::time(db::now()))
        .bind(name)
        .bind(json.to_string())
        .execute(&db)
        .await
        .unwrap();
    }
    let at = db::latest_snapshot_at(&db, Region::Eu, 110)
        .await
        .unwrap()
        .unwrap();
    seed_listings(
        &db,
        110,
        at,
        &[
            (249_409, 9_378, 10),
            (249_399, 4_200, 10),
            (14342, 100_000, 10),
        ],
    )
    .await;
    let squash = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let panel = |page: &str| {
        let start = page.find(r#"<section class="panel crafting">"#)?;
        let panel = &page[start..];
        Some(squash(&text_of(
            &panel[..panel.find("</section>").unwrap()],
        )))
    };

    // The lichen at 42s, two of them; the vial 4c (20c for 5). 84s 4c in all, against 93s 78c
    // for the dye: 89s 10c after the 5% cut, 5s 6c more. From your own lichen, which would
    // have fetched 39s 90c each after the cut, it's 9s 26c more than selling them.
    let (_, page) = app.get("/auctions/items/249409?region=eu&house=110").await;
    let text = panel(&page).expect("a crafting panel");
    assert!(text.starts_with("Crafting it Alchemy 40 "), "{text}");
    assert!(
        text.contains("Frilled Lichen cheapest on sale 2 42 s 84 s Empty Vial vendor 1 4 c 4 c"),
        "{text}"
    );
    assert!(text.contains("Reagents 84 s 4 c"), "{text}");
    assert!(
        text.contains("Sells for (cheapest listing) 93 s 78 c"),
        "{text}"
    );
    assert!(
        text.contains("Profit buying the reagents 5 s 6 c"),
        "{text}"
    );
    assert!(
        text.contains("Gain over selling your own reagents 9 s 26 c"),
        "{text}"
    );
    assert!(
        page.contains(r#"href="/auctions/items/249399?region=eu&amp;house=110&amp;res=hour""#),
        "{page}"
    );
    assert!(
        text.contains(
            "How it's worked out Reagents cost what buying them takes from the cheapest listing up;"
        ),
        "{text}"
    );
    let crafting = &page[page.find(r#"<section class="panel crafting">"#).unwrap()..];
    let folds = method_folds(&crafting[..crafting.find("</section>").unwrap()]);
    assert_eq!(folds.len(), 1);
    assert_eq!(folds[0].1, "crafting.md");

    // Felcloth isn't on sale: no profit to work out.
    let (_, page) = app.get("/auctions/items/14342?region=eu&house=110").await;
    let text = panel(&page).expect("a crafting panel");
    assert!(text.contains("Tailoring 250"), "{text}");
    assert!(
        text.contains("Item 14256 cheapest on sale 2 not on sale"),
        "{text}"
    );
    assert!(
        text.contains("Profit buying the reagents unknown"),
        "{text}"
    );

    // An item without a recipe priced has no panel.
    let (_, page) = app.get("/auctions/items/2589?region=eu&house=110").await;
    assert_eq!(panel(&page), None);
}

#[tokio::test]
async fn the_auction_page_is_linked_and_says_when_collecting_is_off() {
    let app = app(false).await;
    let (_, home) = app.get("/").await;
    assert!(home.contains("href=\"/auctions\""));
    let (status, page) = app.get("/auctions").await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("Price collection is off"), "{page}");
    assert!(page.contains("never"), "nothing checked yet: {page}");
}

#[tokio::test]
async fn auction_prices_are_off_unless_asked_for() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "aldric-thornwood", "").await;
    app.wait_for(&squad, "Night Elf").await;
    assert_eq!(
        *app.fake.auction_requests.lock().unwrap(),
        Vec::<String>::new()
    );
}
