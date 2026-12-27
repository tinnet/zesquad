//! Reading pages: the parts of them tests look at.

/// The link to the `n`th character's page on a roster page.
pub fn character_page(page: &str, n: usize) -> String {
    page.split("<h2 class=\"name\"><a href=\"")
        .nth(n + 1)
        .and_then(|s| s.split('"').next())
        .unwrap()
        .to_owned()
}

/// The id of the `n`th member on a page, from its `id="member-<id>"`.
pub fn member_id(page: &str, n: usize) -> String {
    page.split("id=\"member-")
        .nth(n + 1)
        .and_then(|s| s.split('"').next())
        .unwrap()
        .to_owned()
}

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

/// The text of an item page's selling panel, its whitespace squashed.
pub fn selling_panel(page: &str) -> String {
    let panel = &page[page.find(r#"<section class="panel selling">"#).unwrap()..];
    let panel = text_of(&panel[..panel.find("</section>").unwrap()]);
    panel.split_whitespace().collect::<Vec<_>>().join(" ")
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

/// Rows in the guild page's roster table.
pub fn roster_rows(page: &str) -> usize {
    page.split("<tbody>").nth(1).map_or(0, |t| {
        t.split("</tbody>").next().unwrap().matches("<tr").count()
    })
}
