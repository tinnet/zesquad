//! What several tests read or set up the same way.

use super::*;

/// The id of the n-th member on a page, from its `id="member-<id>"`.
/// The link to the `n`th character's page on a roster page.
pub fn character_page(page: &str, n: usize) -> String {
    page.split("<h2 class=\"name\"><a href=\"")
        .nth(n + 1)
        .and_then(|s| s.split('"').next())
        .unwrap()
        .to_owned()
}

pub fn member_id(page: &str, n: usize) -> String {
    page.split("id=\"member-")
        .nth(n + 1)
        .and_then(|s| s.split('"').next())
        .unwrap()
        .to_owned()
}

/// The `zesquad_recent` cookie a response sets, as `name=value`.
pub fn recent_cookie(r: &reqwest::Response) -> String {
    r.headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find(|v| v.starts_with("zesquad_recent="))
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned()
}

pub const WEBHOOK_ID: &str = "123456789012345678";

pub const WEBHOOK_TOKEN: &str = "fake-Token_abc";

/// The members' names on a page, in order.
pub fn member_names(page: &str) -> Vec<&str> {
    page.split("<h2 class=\"name\">")
        .skip(1)
        .filter_map(|s| s.split('>').nth(1)?.split(' ').next())
        .collect()
}

/// The members part of a page, below the tag filter and colours.
pub fn members(page: &str) -> &str {
    page.split_once("<ul class=\"members\">")
        .map_or("", |(_, m)| m)
}

/// The chip for a tag on the first character that has it, from its opening tag to the end of
/// its link.
pub fn chip<'a>(page: &'a str, label: &str) -> Option<&'a str> {
    let page = members(page);
    let end = page.find(&format!(">{label}</a>"))?;
    let start = page[..end].rfind("class=\"chip tag")?;
    Some(&page[start..end])
}

/// The filter's part for the Armory's tags, folded away under the squad's own.
pub fn armory_filters(page: &str) -> &str {
    page.split_once("<details class=\"more-filters\"")
        .and_then(|(_, rest)| rest.split_once("</details>"))
        .map_or("", |(filters, _)| filters)
}

/// The tag colours part of a squad's settings page.
pub fn colours(page: &str) -> &str {
    page.split_once("<div id=\"tag-colours\"")
        .and_then(|(_, rest)| {
            rest.split_once("<h2>Invite link</h2>")
                .map(|(c, _)| c)
                .or(Some(rest))
        })
        .unwrap_or("")
}

pub const PASSWORD: &str = "correct horse";

/// Logs in and returns the session cookie (`name=value`).
pub async fn log_in(app: &App, password: &str, next: &str) -> reqwest::Response {
    app.post("/login", &[("password", password), ("next", next)])
        .await
}

pub fn session(r: &reqwest::Response) -> String {
    set_cookie(r, "zesquad_session").unwrap()
}

/// The whole `Set-Cookie` for the session, attributes included.
pub fn set_session(r: &reqwest::Response) -> String {
    r.headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap().to_owned())
        .find(|v| v.starts_with("zesquad_session="))
        .unwrap()
}

/// The cookie named `name` that a response sets, as `name=value`.
pub fn set_cookie(r: &reqwest::Response, name: &str) -> Option<String> {
    r.headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find(|v| v.starts_with(&format!("{name}=")))
        .map(|v| v.split(';').next().unwrap().to_owned())
}

/// A started login: the login cookie and the `state` sent to Battle.net.
pub async fn start_login(app: &App, next: &str) -> (String, String) {
    let r = app
        .get_with(&format!("/auth/login?next={}", urlencode(next)), "")
        .await;
    assert_eq!(r.status(), StatusCode::FOUND);
    let to = reqwest::Url::parse(r.headers()[header::LOCATION].to_str().unwrap()).unwrap();
    let query: std::collections::HashMap<_, _> = to.query_pairs().into_owned().collect();
    assert!(to.path().ends_with("/authorize"), "{to}");
    assert_eq!(query["response_type"], "code");
    assert_eq!(query["client_id"], CLIENT_ID);
    // Nothing but who you are.
    assert_eq!(query["scope"], "openid");
    assert_eq!(query["redirect_uri"], format!("{PUBLIC_URL}/auth/callback"));
    let set = set_session(&r);
    assert!(
        set.contains("HttpOnly") && set.contains("SameSite=Lax") && set.contains("; Secure"),
        "{set}"
    );
    (
        set_cookie(&r, "zesquad_session").unwrap(),
        query["state"].clone(),
    )
}

pub fn urlencode(s: &str) -> String {
    reqwest::Url::parse_with_params("http://x/", &[("v", s)])
        .unwrap()
        .query()
        .unwrap()
        .trim_start_matches("v=")
        .to_owned()
}

/// Logs in through the fake Battle.net and returns the session cookie.
pub async fn log_in_bnet(app: &App, next: &str) -> String {
    log_in_as(app, GOOD_CODE, next).await
}

/// Logs in as whoever `code` belongs to (`GOOD_CODE`, `FRIEND_CODE`, `STRANGER_CODE`).
pub async fn log_in_as(app: &App, code: &str, next: &str) -> String {
    let (cookie, state) = start_login(app, next).await;
    let r = app
        .get_with(
            &format!("/auth/callback?code={code}&state={state}"),
            &cookie,
        )
        .await;
    assert_eq!(r.status(), StatusCode::FOUND);
    assert_eq!(r.headers()[header::LOCATION], next);
    set_cookie(&r, "zesquad_session").unwrap()
}

/// The houses heading a search's price tables, region by region, a `*` marking those that
/// lead.
pub fn search_houses(page: &str) -> Vec<Vec<String>> {
    page.split(r#"<table class="data prices">"#)
        .skip(1)
        .map(|t| {
            let head = &t[..t.find("</thead>").unwrap()];
            head.split(r#"<th class="num faction-"#)
                .skip(1)
                .map(|th| {
                    let (class, rest) = th.split_once('"').unwrap();
                    let label = &rest[1..rest.find("</th>").unwrap()];
                    let lead = if class.ends_with(" lead") { "*" } else { "" };
                    format!("{label}{lead}")
                })
                .collect()
        })
        .collect()
}

/// The path of a page's link-preview card (`og:image`, a full URL).
pub fn og_image(page: &str) -> String {
    let tag = r#"<meta property="og:image" content=""#;
    let url = &page[page.find(tag).unwrap_or_else(|| panic!("no card: {page}")) + tag.len()..];
    let url = url[..url.find('"').unwrap()].replace("&amp;", "&");
    let path = &url[url.find("://").unwrap() + 3..];
    path[path.find('/').unwrap()..].to_owned()
}

/// Each chart's figures table on an item's page: its caption, and each row's cells' text.
pub fn figure_tables(page: &str) -> Vec<(String, Vec<Vec<String>>)> {
    page.split(r#"<details class="figures">"#)
        .skip(1)
        .map(|d| {
            let d = &d[..d.find("</details>").unwrap()];
            assert!(d.contains("<summary>Show the figures</summary>"), "{d}");
            let caption = &d[d.find("<caption>").unwrap() + 9..d.find("</caption>").unwrap()];
            let body = &d[d.find("<tbody>").unwrap()..d.find("</tbody>").unwrap()];
            let rows = body
                .split("<tr>")
                .skip(1)
                .map(|r| {
                    r.split("</t")
                        .filter_map(|c| c.rfind("<t").map(|_| c))
                        .map(|c| {
                            let c = &c[c.find("<t").unwrap()..];
                            text(&c[c.find('>').unwrap() + 1..])
                                .split_whitespace()
                                .collect::<Vec<_>>()
                                .join(" ")
                        })
                        .collect()
                })
                .collect();
            (caption.to_owned(), rows)
        })
        .collect()
}

/// The `<title>` of each SVG group starting with `group`, in order.
pub fn titles(page: &str, group: &str) -> Vec<String> {
    page.split(group)
        .skip(1)
        .map(|g| {
            let t = &g[g.find("<title>").unwrap() + 7..];
            t[..t.find("</title>").unwrap()].to_owned()
        })
        .collect()
}

/// Stores a snapshot of EU `house` now with each item's lowest and median price at `price`.
pub async fn seed_house(db: &sqlx::SqlitePool, house: u32, prices: &[(u32, u64)]) {
    seed_house_at(db, house, db::now(), prices).await;
}

/// [`seed_house`], taken at `at`.
pub async fn seed_house_at(db: &sqlx::SqlitePool, house: u32, at: i64, prices: &[(u32, u64)]) {
    use zesquad_core::auctions::{ItemPrices, Snapshot};
    let snapshot = Snapshot {
        items: prices
            .iter()
            .map(|&(item, price)| ItemPrices {
                item,
                min_price: price,
                median_price: price,
                quantity: 10,
                auctions: 3,
            })
            .collect(),
        fingerprint: u64::from(house),
    };
    db::store_auctions(db, Region::Eu, house, at, &snapshot)
        .await
        .unwrap();
    let listings: Vec<_> = prices
        .iter()
        .map(|&(item, price)| (item, price, 10))
        .collect();
    seed_listings(db, house, at, &listings).await;
}

/// Adds listings, `(item, copper each, units)`, to EU `house`'s last dumps, made at `taken`:
/// what crafts are priced from.
pub async fn seed_listings(
    db: &sqlx::SqlitePool,
    house: u32,
    taken: i64,
    offers: &[(u32, u64, u64)],
) {
    use zesquad_core::sales::{self, Listing, TimeLeft};
    let mut listings = match db::last_listings(db, Region::Eu, house).await.unwrap() {
        Some((_, packed)) => {
            sales::decode(&zstd::stream::decode_all(packed.as_slice()).unwrap()).unwrap()
        }
        None => Vec::new(),
    };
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
    let packed = zstd::bulk::compress(&sales::encode(&listings), 3).unwrap();
    sqlx::query(
        "INSERT OR REPLACE INTO auction_listings (region, house, taken, listings)
         VALUES ('eu', ?, ?, ?)",
    )
    .bind(house)
    .bind(taken)
    .bind(packed)
    .execute(db)
    .await
    .unwrap();
}

/// Stores item details: id, name, trade goods subclass (if any) and the rest of the document.
pub async fn seed_items(
    db: &sqlx::SqlitePool,
    items: &[(u32, &str, Option<u32>, serde_json::Value)],
) {
    for (id, name, subclass, json) in items {
        sqlx::query(
            "INSERT INTO items (id, fetched_at, source, name, quality, class_id, subclass_id, json)
             VALUES (?, ?, 'forever', ?, 'COMMON', ?, ?, ?)",
        )
        .bind(id)
        .bind(db::now())
        .bind(name)
        .bind(subclass.map(|_| 7))
        .bind(subclass)
        .bind(json.to_string())
        .execute(db)
        .await
        .unwrap();
    }
}

/// The text from `start` to the end of its section, words squashed.
pub fn section_text(page: &str, start: &str) -> String {
    let at = page.find(start).unwrap_or_else(|| panic!("no {start}"));
    let section = &page[at..];
    let section = &section[..section.find("</section>").unwrap()];
    text_of(section)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The overview's picked filter choices, in order, leaving out which auction page it is (see
/// [`picked_pages`]).
pub fn picked(page: &str) -> Vec<String> {
    match auction_pages(page) {
        Some(links) => all_picked(&page.replace(links, "")),
        None => all_picked(page),
    }
}

/// Which auction page is picked in the links between them.
pub fn picked_pages(page: &str) -> Vec<String> {
    auction_pages(page).map_or_else(Vec::new, all_picked)
}

/// The links between the auction pages, if the page has them.
pub fn auction_pages(page: &str) -> Option<&str> {
    let at = page.find(r#"class="overview-filters auction-pages""#)?;
    let len = page[at..].find("</div>")?;
    Some(&page[at..at + len])
}

/// Every choice picked in `page`, in order.
pub fn all_picked(page: &str) -> Vec<String> {
    page.split(r#"class="segment on""#)
        .skip(1)
        .map(|s| {
            let s = &s[s.find('>').unwrap() + 1..];
            s[..s.find("</a>").unwrap()].to_owned()
        })
        .collect()
}

/// Six days of hourly snapshots in EU Horde `PvP` up to `today`, on the hour: 2589's lowest
/// listing is 1s, but 80c at 04:00 CET; Light Leather's (2318) is 10s, but 8s at 22:00 US
/// Eastern, so each zone has a dip of its own whatever the daylight saving in the week. Each
/// hour compared with the one before: 1 of 2589 sold an hour (enough not to be a thin market),
/// 3 in the hour to 05:00 CET, and the house selling 40 an hour, 100 in that one.
pub async fn seed_hours(db: &sqlx::SqlitePool, today: i64) {
    use zesquad_core::auctions::{DAY, ItemPrices, Snapshot};
    use zesquad_core::time_of_day::Zone;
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
        let snapshot = Snapshot {
            items: vec![
                prices(2318, if et == 22 { 800 } else { 1_000 }),
                prices(2589, if cet == 4 { 80 } else { 100 }),
            ],
            fingerprint: u64::try_from(at).unwrap(),
        };
        db::store_auctions(db, Region::Eu, 113, at, &snapshot)
            .await
            .unwrap();
        let (item, house) = if cet == 5 { (3, 97) } else { (1, 39) };
        for (id, sold) in [(2589, item), (2318, house)] {
            sqlx::query(
                "INSERT INTO auction_sales (region, house, at, item, sold, value)
                 VALUES ('eu', 113, ?, ?, ?, 1)",
            )
            .bind(at)
            .bind(id)
            .bind(sold)
            .execute(db)
            .await
            .unwrap();
        }
        sqlx::query(
            "UPDATE auction_snapshot_times SET compared = 3600, sold = ?
             WHERE region = 'eu' AND house = 113 AND at = ?",
        )
        .bind(item + house)
        .bind(at)
        .execute(db)
        .await
        .unwrap();
    }
}

// For the overview: two whole days of hourly snapshots of EU Horde PvP, condensed as the sync
// does (2589 goes from 1s to 4s 50c, Light Leather halves, 4306 jumps ninetyfold but its 30
// on sale are in two auctions, one seller's whim, so it doesn't count), and EU's PvE houses now, with 2589 five times dearer on the Horde side.
pub async fn seed_overview(db: &sqlx::SqlitePool) {
    use zesquad_core::auctions::{DAY, ItemPrices, Snapshot};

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
            let snapshot = Snapshot {
                items: prices.to_vec(),
                fingerprint: u64::try_from(at).unwrap(),
            };
            db::store_auctions(db, Region::Eu, 113, at, &snapshot)
                .await
                .unwrap();
            // A sale an hour of each: a dozen a day, enough to be a market.
            for item in [2589, 2318, 4306] {
                sold(db, 113, at, item, 1).await;
            }
        }
    }
    db::condense_auctions(db, Region::Eu, 113, now, 7)
        .await
        .unwrap();
    // EU Alliance PvE is a day behind: 4306 moved a lot there, but on an older day, so it
    // mustn't show among the last day's moves.
    let behind = today.div_euclid(DAY) - 2;
    for (day, median) in [(behind - 1, 10), (behind, 9_000)] {
        sqlx::query(
            "INSERT OR REPLACE INTO auction_daily
             (region, house, day, item, min_price, median_price, max_price, quantity, snapshots)
             VALUES ('eu', 111, ?, 4306, ?, ?, ?, 50, 24)",
        )
        .bind(day)
        .bind(median)
        .bind(median)
        .bind(median)
        .execute(db)
        .await
        .unwrap();
    }
    sqlx::query(
        "UPDATE auction_houses SET condensed_through = ? WHERE region = 'eu' AND house = 111",
    )
    .bind(behind)
    .execute(db)
    .await
    .unwrap();
    for (house, median) in [(111, 10), (114, 50)] {
        let snapshot = Snapshot {
            items: vec![price(2589, median, 60, 6)],
            fingerprint: u64::from(house),
        };
        db::store_auctions(db, Region::Eu, house, now + 60, &snapshot)
            .await
            .unwrap();
        // Six hours compared before it, 2589 selling 2 an hour on both sides: 48 a day.
        for hour in 1..=6 {
            let at = now - hour * 3_600;
            sqlx::query(
                "INSERT INTO auction_snapshot_times (region, house, at, items, compared)
                 VALUES ('eu', ?, ?, 1, 3600)",
            )
            .bind(house)
            .bind(at)
            .execute(db)
            .await
            .unwrap();
            sold(db, house, at, 2589, 2).await;
        }
    }
}

/// Records `n` of `item` sold in EU `house` in the comparison ending at `at`.
pub async fn sold(db: &sqlx::SqlitePool, house: u32, at: i64, item: u32, n: u64) {
    sqlx::query(
        "INSERT INTO auction_sales (region, house, at, item, sold, value)
         VALUES ('eu', ?, ?, ?, ?, ?)",
    )
    .bind(house)
    .bind(at)
    .bind(item)
    .bind(i64::try_from(n).unwrap())
    .bind(i64::try_from(n * 10).unwrap())
    .execute(db)
    .await
    .unwrap();
}

/// An item page's tiles, in parts that a narrow tile breaks between rather than inside: the
/// latest price's time (the clock time, then how long ago), and what's on sale (the units as
/// the figure, the auctions they're in under it).
pub fn assert_item_tiles(page: &str) {
    let tile = &page[page
        .find("<dt>Typical price</dt>")
        .expect("a typical price")..];
    let note = &tile[tile.find(r#"<dd class="note">"#).expect("its time")..];
    let note = &note[r#"<dd class="note">"#.len()..note.find("</dd>").unwrap()];
    let (clock_time, ago) = note
        .strip_prefix("<span>")
        .and_then(|n| n.strip_suffix("</span>"))
        .and_then(|n| n.split_once(",</span> <span>"))
        .expect("a time and how long ago");
    let (clock, zone) = clock_time.split_once(' ').unwrap();
    assert!(
        clock.len() == 5 && clock.as_bytes()[2] == b':' && !zone.is_empty(),
        "{note}"
    );
    assert!(ago.ends_with("ago") || ago == "just now", "{note}");

    let on_sale = &page[page.find("<dt>On sale</dt>").expect("what's on sale")..];
    let on_sale = &on_sale[..on_sale.find("</div>").unwrap()];
    let (units, auctions) = on_sale["<dt>On sale</dt><dd>".len()..]
        .split_once(r#"</dd><dd class="note"><span>in "#)
        .expect("units, then the auctions under them");
    assert!(units.parse::<u64>().is_ok(), "{on_sale}");
    assert!(auctions.contains(" auction"), "{on_sale}");
}

/// Each overview list on a page, as its title and the text of its rows.
pub fn overview_lists(page: &str) -> Vec<(String, String)> {
    page.split(r#"<section class="overview-list""#)
        .skip(1)
        .map(|s| {
            let s = &s[..s.find("</section>").unwrap()];
            let title = &s[s.find("<h3>").unwrap() + 4..s.find("</h3>").unwrap()];
            let rows = s
                .find("<tbody>")
                .map_or("", |i| &s[i..i + s[i..].find("</tbody>").unwrap()]);
            (title.to_owned(), text(rows))
        })
        .collect()
}

/// The method folds in a part of a page: each one's text and the doc it links to, on GitHub.
pub fn method_folds(part: &str) -> Vec<(String, String)> {
    const DOCS: &str = "https://github.com/tinnet/zesquad/blob/main/docs/";
    part.split(r#"<details class="method"#)
        .skip(1)
        .map(|d| {
            let d = &d[..d.find("</details>").unwrap()];
            assert!(d.contains("<summary>How it's worked out</summary>"), "{d}");
            let href = d
                .split(r#"<a href=""#)
                .nth(1)
                .map_or("", |a| &a[..a.find('"').unwrap()]);
            assert!(href.starts_with(DOCS), "{d}");
            (text_of(d), href[DOCS.len()..].to_owned())
        })
        .collect()
}

/// Where each overview list's rows link, in order (not its hint's doc link).
pub fn overview_links(page: &str) -> Vec<Vec<String>> {
    page.split(r#"<section class="overview-list""#)
        .skip(1)
        .map(|s| {
            let s = &s[..s.find("</section>").unwrap()];
            let s = &s[..s.find("</tbody>").unwrap_or(s.len())];
            s[s.find("<tbody>").unwrap_or(s.len())..]
                .split(r#"<a href=""#)
                .skip(1)
                .map(|a| a[..a.find('"').unwrap()].replace("&amp;", "&"))
                .collect()
        })
        .collect()
}

/// The text of some HTML, without its tags.
pub fn text(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out
}

/// `html`'s text, each tag a space.
pub fn text_of(html: &str) -> String {
    let mut out = String::new();
    let mut tag = false;
    for c in html.chars() {
        match c {
            '<' => tag = true,
            '>' => {
                tag = false;
                out.push(' ');
            }
            c if !tag => out.push(c),
            _ => {}
        }
    }
    out
}

/// Puts `item` (named `name`) on sale in EU house 110 as `listings`, with six hours compared in
/// which buyers took two an hour, none dearer than `high`.
pub async fn list_for_selling(
    db: &sqlx::SqlitePool,
    item: u32,
    name: &str,
    listings: &[zesquad_core::sales::Listing],
    high: u64,
) {
    sqlx::query(
        "INSERT INTO items (id, fetched_at, source, name, quality, json)
         VALUES (?, ?, 'forever', ?, 'COMMON', '{}')",
    )
    .bind(item)
    .bind(db::now())
    .bind(name)
    .execute(db)
    .await
    .unwrap();
    let packed =
        zstd::stream::encode_all(zesquad_core::sales::encode(listings).as_slice(), 0).unwrap();
    sqlx::query(
        "INSERT OR REPLACE INTO auction_listings (region, house, taken, listings)
         VALUES ('eu', 110, ?, ?)",
    )
    .bind(db::now())
    .bind(packed)
    .execute(db)
    .await
    .unwrap();
    for hour in 1..=6 {
        let at = db::now() - hour * 3_600;
        sqlx::query(
            "INSERT OR IGNORE INTO auction_snapshot_times (region, house, at, items, compared, sold)
             VALUES ('eu', 110, ?, 1, 3600, 2)",
        )
        .bind(at)
        .execute(db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO auction_sales (region, house, at, item, sold, value, high)
             VALUES ('eu', 110, ?, ?, 2, ?, ?)",
        )
        .bind(at)
        .bind(item)
        .bind(i64::try_from(2 * high).unwrap())
        .bind(i64::try_from(high).unwrap())
        .execute(db)
        .await
        .unwrap();
    }
}

/// The text of an item page's selling panel, its whitespace squashed.
pub fn selling_panel(page: &str) -> String {
    let panel = &page[page.find(r#"<section class="panel selling">"#).unwrap()..];
    let panel = text_of(&panel[..panel.find("</section>").unwrap()]);
    panel.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Every form a squad page can post, below the squad's path, for character `id` tagged `raid`.
pub fn squad_posts(id: &str) -> Vec<(String, Vec<(&'static str, &'static str)>)> {
    vec![
        ("/name".into(), vec![("name", "Renamed")]),
        (
            "/discord".into(),
            vec![("webhook", "https://discord.com/api/webhooks/1/x")],
        ),
        ("/discord/delete".into(), vec![]),
        ("/characters".into(), vec![("character", "Bryn-Ashvale")]),
        (format!("/characters/{id}/tags"), vec![("tags", "tank")]),
        (format!("/characters/{id}/tags/raid/delete"), vec![]),
        ("/tags/raid/colour".into(), vec![("colour", "#ff0000")]),
        (format!("/characters/{id}/refresh"), vec![]),
        (format!("/characters/{id}/delete"), vec![]),
    ]
}

/// What a squad looks like in the database: its name and characters with their tags.
pub async fn squad_state(db: &sqlx::SqlitePool, squad: &str) -> String {
    let id = squad.strip_prefix("/s/").unwrap();
    let rows: Vec<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT s.name || ' ' || COALESCE(s.discord_webhook, ''), COALESCE(a.key, ''),
                (SELECT group_concat(t.key) FROM character_tag ct JOIN tags t ON t.id = ct.tag_id
                 WHERE ct.character_id = c.id)
         FROM squads s LEFT JOIN characters c ON c.squad_id = s.id
         LEFT JOIN armory_characters a ON a.id = c.armory_character_id
         WHERE s.id = ? ORDER BY c.id",
    )
    .bind(id)
    .fetch_all(db)
    .await
    .unwrap();
    let colours: Vec<String> = sqlx::query_scalar(
        "SELECT key || colour FROM tags WHERE squad_id = ? AND colour IS NOT NULL",
    )
    .bind(id)
    .fetch_all(db)
    .await
    .unwrap();
    format!("{rows:?} {colours:?}")
}

/// The invite link on a squad's settings page, as a path: `/join/<token>`.
pub fn invite_path(page: &str) -> String {
    let link = page
        .split("id=\"invite-link\" value=\"")
        .nth(1)
        .and_then(|s| s.split('"').next())
        .unwrap();
    format!("/join/{}", link.rsplit_once("/join/").unwrap().1)
}

/// The id of the user with this BattleTag.
pub async fn user_id(db: &sqlx::SqlitePool, battletag: &str) -> i64 {
    sqlx::query_scalar("SELECT id FROM users WHERE battletag = ?")
        .bind(battletag)
        .fetch_one(db)
        .await
        .unwrap()
}

/// Rows in the guild page's roster table.
pub fn roster_rows(page: &str) -> usize {
    page.split("<tbody>").nth(1).map_or(0, |t| {
        t.split("</tbody>").next().unwrap().matches("<tr").count()
    })
}
