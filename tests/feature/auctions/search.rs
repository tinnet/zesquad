use crate::support::*;

#[laravel::test(app = with_auctions)]
async fn items_can_be_searched_by_name_on_the_auction_page(app: Application) {
    let _services = Services::fake();
    auctions::follow(&app).await;
    app.page_after_work("/auctions", "1 in neither, 5 with icons.")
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
    let page = app.page("/auctions").await;
    assert!(page.contains("<h2>Market overview</h2>"));
    assert!(page.contains(r#"name="q" value="""#));

    // Any case, anywhere in the name; names starting with it first, then shorter ones. Each
    // region has a table.
    let page = app.page("/auctions?q=%20%20ITEM%20").await;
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
    let page = app.page("/auctions?q=light").await;
    assert_eq!(row_names(&page), ["Light Leather", "Light Leather"]);
    assert!(page.contains(
        r#"<th scope="row" class="q-common"><span class="item"><img class="item-icon" src="https://render.worldofwarcraft.com/forever-eu/icons/36/134252.jpg" width="18" height="18" alt="" loading="lazy"><span class="item-text"><a href="/auctions/items/2318?region=eu">Light Leather</a><span class="sub">vendor <span class="money"><span class="coin copper">15<span class="visually-hidden">c</span></span></span></span></span></span></th>"#
    ));
    assert!(page.contains(r#"<span class="coin copper">45<span"#));

    // htmx gets the page and swaps in the prices.
    let page = app
        .get("/auctions?q=light")
        .header("HX-Request", "true")
        .await
        .text();
    assert!(page.contains(r#"<section id="prices">"#));

    // Nothing found, wildcards taken literally, and an empty search is no search.
    for q in ["zzz", "%25", "_"] {
        let page = app.page(&format!("/auctions?q={q}")).await;
        assert!(page.contains("No item seen at the auction houses"), "{q}");
        assert!(row_names(&page).is_empty(), "{q}");
    }
    let page = app.page("/auctions?q=%20").await;
    assert!(page.contains("<h2>Market overview</h2>"));
}

#[laravel::test(app = with_auctions)]
async fn a_search_that_finds_nothing_offers_a_way_on(app: Application) {
    let _services = Services::fake();
    auctions::follow(&app).await;
    app.page_after_work("/auctions", "1 in neither, 5 with icons.")
        .await;
    // Nothing found offers a part of the name that finds something, and the way back to the
    // overview as it was filtered, which a search from it carries along.
    let page = app.page("/auctions?region=eu&faction=horde").await;
    assert!(
        page.contains(
            r#"<input type="hidden" form="auction-search" name="faction" value="horde">"#
        )
    );
    assert!(page.contains(r#"<form id="auction-search" method="get" action="/auctions""#));
    let page = app
        .page("/auctions?q=Light+Lether&region=eu&faction=horde")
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
    let page = app.page("/auctions?q=zzz").await;
    assert!(!page.contains("such as"), "nothing shorter finds anything");
    assert!(page.contains(r#"<a href="/auctions?region=eu">← Market overview</a>"#));
}

#[laravel::test(app = with_auctions)]
async fn a_search_leads_with_the_houses_filtered_or_looked_at(app: Application) {
    let _services = Services::fake();
    auctions::follow(&app).await;
    app.page_after_work("/auctions", "1 in neither, 5 with icons.")
        .await;

    // Unfiltered, every house as followed, none marked, the overview's region first.
    let page = app.page("/auctions?q=light").await;
    let all = ["Alliance PvP", "Alliance PvE", "Horde PvP", "Horde PvE"];
    assert_eq!(search_houses(&page), [all, all]);
    assert!(!page.contains(" first, as"));
    assert!(page.contains(r#"<h3 class="region">Europe</h3>"#));
    let page = app.page("/auctions?q=light&region=us").await;
    assert!(
        page.find(r#"<h3 class="region">Americas</h3>"#).unwrap()
            < page.find(r#"<h3 class="region">Europe</h3>"#).unwrap()
    );

    // Filtered, the overview's houses lead its region's table, marked, and the hint says why;
    // the way back keeps the filter.
    let page = app.page("/auctions?q=light&region=eu&faction=horde").await;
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
    let page = app
        .page("/auctions/items/2318?region=us&house=114&q=light")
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
        let page = app.page(path).await;
        assert!(page.contains(r#"aria-keyshortcuts="/""#), "{path}");
        let script = page
            .split(r#"<script src=""#)
            .find_map(|s| {
                s.split('"')
                    .next()
                    .filter(|h| h.contains("/search-key.js?v="))
            })
            .unwrap_or_else(|| panic!("no search-key.js: {path}"));
        let js = app.page(script).await;
        assert!(js.contains(r#"event.key === "/""#));
    }
}

#[laravel::test(app = with_auctions)]
async fn items_can_be_searched_from_an_item_page(app: Application) {
    let _services = Services::fake();
    auctions::follow(&app).await;
    app.page_after_work("/auctions/items/2318?region=eu", "Light Leather")
        .await;
    let item = "/auctions/items/2318?region=us&house=114&res=day";

    // The item's page has the box, searching from the page, with its choices along (outside
    // the form, in the part a search swaps, so they follow the house picked).
    let page = app.page(item).await;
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
    let page = app.page(&format!("{item}&q=ITEM")).await;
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
    let page = app.page(&format!("{item}&q=")).await;
    assert!(page.contains("Typical price"));
    assert!(!page.contains("Items matching"));

    // Nothing found offers a part of the name, searched from the item as it was.
    let page = app.page(&format!("{item}&q=Lether+Light")).await;
    assert!(
        page.contains(
            r#"such as <a href="/auctions/items/2318?region=us&amp;house=114&amp;res=day&amp;q=Light">“Light”</a>"#
        ),
        "{page}"
    );
    assert!(page.contains(r#"<a href="/auctions?region=us">← Market overview</a>"#));
}
