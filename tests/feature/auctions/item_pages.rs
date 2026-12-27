use crate::support::*;

#[laravel::test(app = with_auctions)]
async fn an_item_has_a_page_with_its_price_as_candles(app: Application) {
    use zesquad_core::auctions::DAY;
    let _services = Services::fake();
    auctions::follow(&app).await;
    app.page_after_work("/auctions", "1 in neither, 5 with icons.")
        .await;
    auctions::seed_overview().await;
    // Only these sales in Horde PvP: an hour into yesterday, 7 of 2589.
    db::forget_house_sales(113).await;
    let yesterday = db::now().div_euclid(DAY) * DAY - DAY;
    db::sold(113, yesterday + 3_600, 2589, 7, 3_150).await;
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
    let page = app.page("/auctions").await;
    assert!(page.contains(r#"<a href="/auctions/items/2589?region=eu">Made-up Item 2589</a>"#));
    let page = app.page("/auctions?q=light").await;
    assert!(page.contains(r#"<a href="/auctions/items/2318?region=us">Light Leather</a>"#));

    // Hourly by default: a candle per snapshot over the week, each opening at the close before.
    let page = app.page("/auctions/items/2589?region=eu&house=113").await;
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
    db::forget_snapshots_before(113, yesterday).await;
    // Its median went as low as 80c and as high as 1s 30c in between.
    db::median_ranged(113, yesterday.div_euclid(DAY) - 1, 2589, 80, 130).await;
    let page = app
        .page("/auctions/items/2589?region=eu&house=113&res=day")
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
    let page = app.page("/auctions/items/2589?res=week").await;
    assert_eq!(picked(&page)[2], "Weekly");
    assert!(page.contains(r#"href="/auctions/items/2589?region=us&amp;house=110&amp;res=week""#));

    // An item never seen isn't there.
    app.get("/auctions/items/999999").await.assert_not_found();
}

#[laravel::test(app = with_auctions)]
async fn an_items_page_draws_its_charts_again_for_a_phone(app: Application) {
    use zesquad_core::auctions::DAY;
    let _services = Services::fake();
    auctions::follow(&app).await;
    app.page_after_work("/auctions", "1 in neither, 5 with icons.")
        .await;
    let today = db::now().div_euclid(DAY) * DAY;
    auctions::seed_hours(today).await;
    let page = app.page("/auctions/items/2589?region=eu&house=113").await;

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

#[laravel::test(app = with_auctions)]
async fn an_items_page_shows_its_hours_of_the_day(app: Application) {
    use zesquad_core::auctions::DAY;
    use zesquad_core::time_of_day::Zone;
    let _services = Services::fake();
    auctions::follow(&app).await;
    app.page_after_work("/auctions", "1 in neither, 5 with icons.")
        .await;
    let today = db::now().div_euclid(DAY) * DAY;
    auctions::seed_hours(today).await;

    // In realm time by default: 04:00 reads 20% under the 24 hours around it every day, the
    // other hours at it; the sales show in the hour before the snapshot that found them.
    let page = app.page("/auctions/items/2589?region=eu&house=113").await;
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
    let page = app
        .page("/auctions/items/2318?region=eu&house=113&tz=et")
        .await;
    assert_eq!(picked(&page)[3], "ET");
    let hours = titles(&page, r#"<g class="hour">"#);
    assert!(hours[22].contains("lowest listing −20%"), "{}", hours[22]);
    assert!(hours[4].contains("lowest listing 0%"), "{}", hours[4]);
    let page = app
        .page("/auctions/items/2589?region=eu&house=113&tz=et")
        .await;
    assert!(
        page.contains(
            r#"href="/auctions/items/2589?region=eu&amp;house=113&amp;res=day&amp;tz=et""#
        )
    );
    // Picking realm time again drops it from the link.
    assert!(page.contains(r#"href="/auctions/items/2589?region=eu&amp;house=113&amp;res=hour""#));
}

#[laravel::test(app = with_auctions)]
async fn an_items_chart_figures_are_tables_too(app: Application) {
    use zesquad_core::auctions::DAY;
    let _services = Services::fake();
    auctions::follow(&app).await;
    app.page_after_work("/auctions", "1 in neither, 5 with icons.")
        .await;
    let today = db::now().div_euclid(DAY) * DAY;
    auctions::seed_hours(today).await;
    let page = app.page("/auctions/items/2589?region=eu&house=113").await;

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

#[laravel::test(app = with_auctions)]
async fn a_thin_market_is_drawn_without_confidence(app: Application) {
    use zesquad_core::auctions::DAY;
    let _services = Services::fake();
    auctions::follow(&app).await;
    app.page_after_work("/auctions", "1 in neither, 5 with icons.")
        .await;
    let today = db::now().div_euclid(DAY) * DAY;
    auctions::seed_hours(today).await;
    let tiles = |page: &str| {
        let stats = &page[page.find(r#"<dl class="stats">"#).unwrap()..];
        stats[..stats.find("</dl>").unwrap()].to_owned()
    };

    // A deep enough market: its moves coloured, its hours drawn.
    let page = app.page("/auctions/items/2589?region=eu&house=113").await;
    assert!(!tiles(&page).contains("thin market"), "{}", tiles(&page));
    assert!(page.contains(r#"<svg class="heatmap""#));

    // Only the 3 sold in the hour to 05:00 CET a day: too few buyers for its hours or its
    // moves to mean much. The moves are muted and say so; the hours aren't drawn.
    db::forget_sales_of(2589, 1).await;
    let page = app.page("/auctions/items/2589?region=eu&house=113").await;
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

#[laravel::test(app = with_auctions)]
async fn an_items_hours_are_read_on_the_visitors_clock(app: Application) {
    use zesquad_core::auctions::DAY;
    let _services = Services::fake();
    auctions::follow(&app).await;
    app.page_after_work("/auctions", "1 in neither, 5 with icons.")
        .await;
    let today = db::now().div_euclid(DAY) * DAY;
    auctions::seed_hours(today).await;

    // With the browser's clock known (Toronto keeps US Eastern time), that's the default and
    // the first choice, and the page isn't a guess.
    let browser = "zesquad_tz=America/Toronto";
    let page = app
        .get("/auctions/items/2318?region=eu&house=113")
        .header("cookie", browser)
        .await
        .text();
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
        .get("/auctions/items/2318?region=eu&house=113&tz=cet")
        .header("cookie", browser)
        .await
        .text();
    assert_eq!(picked(&page)[3], "CET");
    let page = app
        .get("/auctions/items/2318?region=eu&house=113")
        .header("cookie", "zesquad_tz=Mars/Base")
        .await
        .text();
    assert_eq!(picked(&page)[3], "CET");
    // Any zone can be shared in a link: it's offered beside the presets.
    let page = app
        .page("/auctions/items/2318?region=eu&house=113&tz=Asia%2FKolkata")
        .await;
    assert_eq!(picked(&page)[3], "Kolkata");
    assert!(page.contains("Each hour of the day in Kolkata time"));
    assert!(page.contains("&amp;res=day&amp;tz=Asia%2FKolkata"));
}

#[laravel::test(app = with_auctions)]
async fn gold_is_grouped_in_thousands(app: Application) {
    use zesquad_core::sales::{Listing, TimeLeft};
    let _services = Services::fake();
    auctions::follow(&app).await;
    app.page_after_work("/auctions", "1 in neither, 5 with icons.")
        .await;
    let gold = |n: &str| {
        format!(r#"<span class="coin gold">{n}<span class="visually-hidden">g</span></span>"#)
    };

    let page = app.page("/auctions/items/19019?region=eu&house=110").await;
    assert!(page.contains(&gold("15,000")), "{page}");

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
    auctions::list_for_selling(item, "Made-up Dear Item", &listings, 10_000).await;
    let page = app
        .page(&format!("/auctions/items/{item}?region=eu&house=110"))
        .await;
    assert!(page.contains(&gold("1,234,567")), "{page}");
    assert!(!page.contains(&gold("1234567")), "{page}");
}

/// The typical price tile says what it is, and a change tile with no price that long before
/// says so. The 7 days change is there on the hourly chart too, though its snapshot from a
/// week before the last is older than the chart's first candle.

#[laravel::test(app = with_armory)]
async fn an_items_tiles_say_what_they_are_and_why_one_is_missing(app: Application) {
    use zesquad_core::auctions::{DAY, ItemPrices, Snapshot};
    let _services = Services::fake();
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
        db::store_snapshot(Region::Eu, 113, at, &snapshot).await;
    }
    let tiles = |page: &str| {
        let stats = &page[page.find(r#"<dl class="stats">"#).unwrap()..];
        let stats = &stats[..stats.find("</dl>").unwrap()];
        text_of(stats)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };

    let page = app
        .page("/auctions/items/424250?region=eu&house=113&res=hour")
        .await;
    let stats = tiles(&page);
    assert!(
        stats.starts_with("Typical price 1 s 50 c half on sale cost less"),
        "{stats}"
    );
    assert!(stats.contains("24 hours +25% 7 days +50%"), "{stats}");

    let page = app
        .page("/auctions/items/424251?region=eu&house=113&res=hour")
        .await;
    let stats = tiles(&page);
    assert!(
        stats.contains("24 hours −50% 7 days – no price from 7 days before"),
        "{stats}"
    );
}
