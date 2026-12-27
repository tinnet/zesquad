use crate::support::*;

#[laravel::test(app = with_armory)]
async fn a_guild_page_looks_the_guild_up_and_lists_its_members(app: Application) {
    let services = Services::fake();
    let path = format!("/g/eu/{GUILD}");
    let first = app.page(&path).await;
    if !first.contains("Brannoc") {
        assert!(first.contains("Looking up the guild"), "{first}");
        assert!(first.contains("hx-trigger=\"every 3s\""), "{first}");
        // Until the Armory says, the name is a guess from the link, and says so.
        assert!(
            first.contains("<h1 class=\"squad-name\">Order of the Lantern</h1>\n  <p class=\"hint\">Named from the link until the Armory says · Europe</p>"),
            "{first}"
        );
    }
    let page = app.page_after_work(&path, "Brannoc").await;
    assert!(
        page.contains("<h1 class=\"squad-name\">Order of the Lantern</h1>"),
        "{page}"
    );
    // The count once: in the summary over the roster, not under the heading too (the
    // preview's description still has it).
    assert!(
        page.contains("<meta name=\"description\" content=\"61 members · Alliance"),
        "{page}"
    );
    assert!(page.contains("<p class=\"hint\">Alliance · "), "{page}");
    assert!(
        page.contains(&format!(
            "<p class=\"summary grow\">61 members · <a href=\"{path}?level=60\">1 at level 60</a> · <a href=\"{path}?level=levelling\">60 levelling</a></p>"
        )),
        "{page}"
    );
    assert!(
        page.contains("<title>Order of the Lantern · zesquad</title>"),
        "{page}"
    );
    assert!(!page.contains("every 3s"), "stops polling: {page}");
    // Guild master first, with the roster's class and race names; 61 fit on a page.
    assert_eq!(roster_rows(&page), 61);
    assert!(!page.contains("aria-label=\"Pages\""), "{page}");
    let first_row = page.split("<tbody>").nth(1).unwrap();
    let first_row = first_row.split("</tr>").next().unwrap();
    assert!(first_row.contains("Aldric"), "{first_row}");
    assert!(first_row.contains("Guild Master"), "{first_row}");
    assert!(
        first_row.contains("Rogue") && first_row.contains("Night Elf"),
        "{first_row}"
    );
    // A phone folds the race and class under the name; the wide columns are marked to hide.
    assert!(
        first_row.contains(&format!(
            "<span class=\"sub col-phone\">Night Elf <span class=\"class\"><a href=\"{path}?class=rogue\" class=\"word\">Rogue</a></span></span></th>"
        )),
        "{first_row}"
    );
    assert!(
        page.contains("<th scope=\"col\" class=\"col-wide\">Class</th><th scope=\"col\" class=\"col-wide\">Race</th>"),
        "{page}"
    );
    // Opening it again reads what's stored: the guild and roster were asked for once.
    app.get(&path).await;
    assert_eq!(services.guild_lookups(), 2);
}

#[laravel::test(app = with_armory)]
async fn a_guild_roster_can_be_searched_filtered_and_sorted(app: Application) {
    let _services = Services::fake();
    let path = format!("/g/eu/{GUILD}");
    app.page_after_work(&path, "Brannoc").await;

    let found = app.page(&format!("{path}?q=BRANNOC")).await;
    assert_eq!(roster_rows(&found), 5, "{found}");
    assert!(found.contains("5 of 61 members"), "{found}");
    assert!(!found.contains("Elowen"), "{found}");
    assert!(
        found.contains("value=\"brannoc\""),
        "the search box keeps it: {found}"
    );
    assert!(!found.contains("aria-label=\"Pages\""), "{found}");

    let surname = app.page(&format!("{path}?q=brann%20ash")).await;
    assert_eq!(roster_rows(&surname), 1, "{surname}");

    let rogues = app.page(&format!("{path}?class=rogue")).await;
    assert!(
        rogues.contains("class=\"chip class-rogue coloured on\""),
        "{rogues}"
    );
    let rows = roster_rows(&rogues);
    assert!(rows > 0 && rows < 61, "{rows}");
    assert_eq!(
        rogues
            .matches("<td class=\"class col-wide\">Rogue</td>")
            .count(),
        rows,
        "the class chosen isn't a link: {rogues}"
    );
    // Sorting keeps the class; the search box carries both.
    assert!(
        rogues.contains("href=\"/g/eu/order-of-the-lantern?class=rogue&amp;sort=level\""),
        "{rogues}"
    );
    assert!(
        rogues.contains("name=\"class\" value=\"rogue\""),
        "{rogues}"
    );

    let by_level = app.page(&format!("{path}?sort=level")).await;
    let top = by_level.split("<tbody>").nth(1).unwrap();
    let top = top.split("</tr>").next().unwrap();
    assert!(top.contains("<td class=\"num\">60</td>"), "{top}");
    // The sort is the squad page's segmented control, with the current one marked.
    assert!(
        by_level.contains("<nav class=\"sorts segmented\" aria-label=\"Sort by\">"),
        "{by_level}"
    );
    assert!(
        by_level.contains(
            "<a href=\"/g/eu/order-of-the-lantern?sort=level\" class=\"segment on\" aria-current=\"true\">Level</a>"
        ),
        "{by_level}"
    );
    assert!(
        by_level.contains("<a href=\"/g/eu/order-of-the-lantern\" class=\"segment\">Rank</a>"),
        "{by_level}"
    );

    let nobody = app.page(&format!("{path}?q=zzz&page=4")).await;
    assert!(
        nobody.contains(&format!(
            "<p class=\"empty\">No one called “zzz”. <a href=\"{path}\">Clear search</a></p>"
        )),
        "{nobody}"
    );
    assert!(nobody.contains("0 of 61 members"), "{nobody}");
}

#[laravel::test(app = with_armory)]
async fn a_guild_search_that_finds_nobody_says_what_it_looked_for(app: Application) {
    let _services = Services::fake();
    let path = format!("/g/eu/{GUILD}");
    app.page_after_work(&path, "Brannoc").await;
    // Brannoc is a Warrior (see the fixture), so not among the Priests.
    let page = app
        .page(&format!("{path}?q=brannoc&class=priest&rank=0&sort=name"))
        .await;
    assert_eq!(roster_rows(&page), 0);
    let empty = page.split("<p class=\"empty\">").nth(1).unwrap();
    let empty = empty.split("</p>").next().unwrap();
    assert!(
        empty.starts_with("No one called “brannoc” among the Priests at rank 0."),
        "{empty}"
    );
    for (link, text) in [
        ("?q=brannoc&amp;rank=0&amp;sort=name", "Search all classes"),
        ("?class=priest&amp;rank=0&amp;sort=name", "Clear search"),
        ("?q=brannoc&amp;class=priest&amp;sort=name", "All ranks"),
        ("?sort=name", "Show everyone"),
    ] {
        assert!(
            empty.contains(&format!("<a href=\"{path}{link}\">{text}</a>")),
            "{text}: {empty}"
        );
    }
    // The class chosen keeps its colour, even with nobody in it.
    assert!(
        page.contains("class=\"chip class-priest coloured on\""),
        "{page}"
    );
    let levelling = app.page(&format!("{path}?q=zzz&level=levelling")).await;
    assert!(
        levelling.contains("No one called “zzz” still levelling."),
        "{levelling}"
    );

    // The class counts follow the search; "All classes" keeps it and says how many.
    let found = app.page(&format!("{path}?q=brannoc")).await;
    assert!(
        found.contains(&format!(
            "<a href=\"{path}?q=brannoc\" class=\"chip on\" aria-current=\"true\">All classes <span class=\"n\">5</span></a>"
        )),
        "{found}"
    );
    let chips = found
        .split("<nav class=\"filters class-filters\"")
        .nth(1)
        .unwrap()
        .split("</nav>")
        .next()
        .unwrap();
    let counts: usize = chips
        .split("</a>")
        .filter_map(|a| {
            a.strip_suffix("</span>")?
                .rsplit('>')
                .next()?
                .parse::<usize>()
                .ok()
        })
        .sum();
    assert_eq!(counts, 10, "All classes 5 and the classes' 5: {found}");
    // Quiet until chosen: each class a dot in its colour, none filled in it; a class the
    // search leaves nobody in is plainer still.
    assert!(
        chips.contains("class=\"chip class-rogue\"") && !chips.contains("coloured"),
        "{chips}"
    );
    assert!(chips.contains(" none\">"), "{chips}");
}

#[laravel::test(app = with_armory)]
async fn a_guild_roster_can_be_filtered_by_level_and_rank(app: Application) {
    let _services = Services::fake();
    let path = format!("/g/eu/{GUILD}");
    let page = app.page_after_work(&path, "Brannoc").await;
    // The ranks in the roster, all of them first, and what the numbers mean.
    assert!(
        page.contains("<nav class=\"segmented\" aria-label=\"Level\">"),
        "{page}"
    );
    assert!(
        page.contains(&format!(
            "<a href=\"{path}?level=levelling\" class=\"segment\">Levelling</a>"
        )),
        "{page}"
    );
    assert!(
        page.contains(&format!(
            "<a href=\"{path}?rank=0\" class=\"segment\" title=\"Guild Master\">0</a>"
        )),
        "{page}"
    );
    assert!(
        page.contains(&format!(
            "<a href=\"{path}?rank=6\" class=\"segment\">6</a>"
        )),
        "{page}"
    );
    assert!(
        !page.contains("rank=2\""),
        "no rank 2 in the roster: {page}"
    );
    assert!(page.contains("0 is the guild master"), "{page}");

    // The fixture has one member at 60 and sixty below it.
    let top = app.page(&format!("{path}?level=60")).await;
    assert_eq!(roster_rows(&top), 1, "{top}");
    assert!(top.contains("<td class=\"num\">60</td>"), "{top}");
    assert!(
        top.contains(&format!(
            "<a href=\"{path}?level=60\" class=\"segment on\" aria-current=\"true\">60</a>"
        )),
        "{top}"
    );
    let levelling = app.page(&format!("{path}?level=levelling")).await;
    assert_eq!(roster_rows(&levelling), 60, "{levelling}");
    assert!(
        !levelling.contains("<td class=\"num\">60</td>"),
        "{levelling}"
    );

    // The summary counts what's shown, and the band already chosen isn't a link.
    assert!(
        top.contains("<p class=\"summary grow\">1 of 61 members · 1 at level 60</p>"),
        "{top}"
    );
    let gm = app.page(&format!("{path}?rank=0")).await;
    assert_eq!(roster_rows(&gm), 1, "{gm}");
    assert!(gm.contains("Guild Master</td>"), "{gm}");

    // Every link keeps the others, and the search form carries them.
    let both = app
        .page(&format!(
            "{path}?q=a&class=rogue&level=levelling&rank=5&sort=name"
        ))
        .await;
    for kept in [
        "name=\"class\" value=\"rogue\"",
        "name=\"level\" value=\"levelling\"",
        "name=\"rank\" value=\"5\"",
        "name=\"sort\" value=\"name\"",
    ] {
        assert!(
            both.contains(&format!(
                "<input type=\"hidden\" form=\"guild-search\" {kept}>"
            )),
            "{kept}: {both}"
        );
    }
    assert!(
        both.contains(&format!(
            "href=\"{path}?q=a&amp;class=rogue&amp;level=levelling&amp;rank=5&amp;sort=level\""
        )),
        "sorting keeps the filters: {both}"
    );
    assert!(
        both.contains(&format!(
            "href=\"{path}?q=a&amp;class=rogue&amp;rank=5&amp;sort=name\" class=\"segment\">All</a>"
        )),
        "every level keeps the rest: {both}"
    );
    assert!(
        both.contains(&format!(
            "href=\"{path}?q=a&amp;level=levelling&amp;rank=5&amp;sort=name\""
        )),
        "every class keeps the rest: {both}"
    );
    // A member's class filters to it, keeping the rest.
    let all = app.page(&format!("{path}?level=levelling&sort=name")).await;
    assert!(
        all.contains(&format!(
            "<td class=\"class col-wide\"><a href=\"{path}?class=rogue&amp;level=levelling&amp;sort=name\" class=\"word\">Rogue</a></td>"
        )),
        "{all}"
    );

    // Odd values are ignored.
    let odd = app.page(&format!("{path}?level=70&rank=99")).await;
    assert_eq!(roster_rows(&odd), 61);
}

#[laravel::test(app = with_armory)]
async fn a_guild_roster_updates_in_place_and_dims_while_it_does(app: Application) {
    let _services = Services::fake();
    let path = format!("/g/eu/{GUILD}");
    let page = app.page_after_work(&path, "Brannoc").await;
    // The links in the roster stay plain links; htmx swaps the roster in from them, and the
    // search does the same.
    assert!(
        page.contains(
            "<section id=\"guild-roster\" hx-boost=\"true\" hx-select=\"#guild-roster\" hx-target=\"#guild-roster\""
        ),
        "{page}"
    );
    assert!(
        page.contains("id=\"guild-search\" role=\"search\"")
            && page.contains("hx-select=\"#guild-roster\" hx-target=\"#guild-roster\""),
        "{page}"
    );
    let css = page
        .split("href=\"")
        .find_map(|s| s.split('"').next().filter(|h| h.contains("/style.css?v=")))
        .unwrap();
    let css = app.page(css).await;
    assert!(
        css.contains(
            "#guild-search.htmx-request ~ #guild-roster, #guild-roster:has(a.htmx-request) { opacity: .6; }"
        ),
        "{css}"
    );
    // The dimming fades in only for those who don't mind motion.
    let calm = css
        .split("@media (prefers-reduced-motion: no-preference)")
        .any(|block| block.split('}').next().unwrap().contains("#guild-roster"));
    assert!(calm);
}

#[laravel::test(app = with_armory)]
async fn a_big_guild_shows_a_hundred_a_page_and_jumps_between_pages(app: Application) {
    let _services = Services::fake();
    let path = format!("/g/eu/{BIG_GUILD}");
    let first = app.page_after_work(&path, "Many000").await;
    assert!(first.contains("250 members · "), "{first}");
    assert_eq!(roster_rows(&first), 100);
    let pager = |page: &str| {
        page.split("aria-label=\"Pages\"")
            .nth(1)
            .unwrap()
            .split("</nav>")
            .next()
            .unwrap()
            .to_owned()
    };
    let p = pager(&first);
    assert!(!p.contains("rel=\"prev\""), "{p}");
    assert!(
        p.contains(&format!(
            "<a href=\"{path}?page=2\" rel=\"next\">Next →</a>"
        )),
        "{p}"
    );
    assert!(
        p.contains("<span class=\"page on\" aria-current=\"page\">1</span>"),
        "{p}"
    );
    assert!(
        p.contains(&format!("<a href=\"{path}?page=3\" class=\"page\">3</a>")),
        "{p}"
    );

    // Paging keeps the filters and sort; the last page has the rest.
    let last = app.page(&format!("{path}?sort=name&page=3")).await;
    assert_eq!(roster_rows(&last), 50);
    let p = pager(&last);
    assert!(
        p.contains(&format!(
            "<a href=\"{path}?sort=name&amp;page=2\" rel=\"prev\">← Previous</a>"
        )),
        "{p}"
    );
    assert!(
        p.contains(&format!(
            "<a href=\"{path}?sort=name\" class=\"page\">1</a>"
        )),
        "{p}"
    );
    assert!(!p.contains("rel=\"next\""), "{p}");

    // Every fifth member is 60: a filter that fits on one page has no pager.
    let top = app.page(&format!("{path}?level=60")).await;
    assert_eq!(roster_rows(&top), 50);
    assert!(top.contains("50 of 250 members · 50 at level 60"), "{top}");
    assert!(!top.contains("aria-label=\"Pages\""), "{top}");
    // All ten ranks.
    assert!(
        top.contains(&format!(
            "<a href=\"{path}?level=60&amp;rank=9\" class=\"segment\">9</a>"
        )),
        "{top}"
    );
}

#[laravel::test(app = with_armory)]
async fn a_guild_has_a_link_preview_card(app: Application) {
    let services = Services::fake();
    let path = format!("/g/eu/{GUILD}");
    let page = app.page_after_work(&path, "Brannoc").await;
    // Named by what it shows, said for people who can't see it.
    let card = og_image(&page);
    assert!(card.starts_with(&format!("{path}/card.png?v=")), "{card}");
    assert!(
        page.contains(
            "og:image:alt\" content=\"Order of the Lantern: 61 members · 1 at 60 · 60 levelling\""
        ),
        "{page}"
    );
    let png = app.card(&card).await;
    // A whole 1200 by 630 picture (the PNG header's width and height), with things drawn on it.
    assert_eq!(&png[16..24], &[0, 0, 4, 176, 0, 0, 2, 118]);
    assert!(png.len() > 10_000, "{} bytes", png.len());
    assert_eq!(
        app.get(format!("{path}/card.png?v=old")).await.location(),
        card
    );
    assert_eq!(app.get(format!("{path}/card.png")).await.location(), card);

    // Asking for a card doesn't look a guild up; one nobody opened, or that isn't there, has
    // none, and its page has the site's.
    let lookups = services.guild_lookups();
    app.get("/g/us/never-opened/card.png?v=x")
        .await
        .assert_not_found();
    assert_eq!(services.guild_lookups(), lookups);
    let missing = no_such_guild(&app, "/g/eu/no-such-guild").await;
    assert!(og_image(&missing).starts_with("/card.png?v="), "{missing}");
    app.get("/g/eu/no-such-guild/card.png?v=x")
        .await
        .assert_not_found();
}

/// The page of a guild that turns out not to be on the Armory once it's looked up.
async fn no_such_guild(app: &Application, path: &str) -> String {
    app.get(path).await;
    background_work().await;

    app.get(path)
        .await
        .assert_not_found()
        .assert_see("Not on the Armory")
        .text()
}

#[laravel::test(app = with_armory)]
async fn unknown_guilds_are_404(app: Application) {
    let _services = Services::fake();
    let page = no_such_guild(&app, "/g/eu/no-such-guild").await;
    // Titled with a guess from the link, said to be one, and the ways on: the other regions,
    // and back to the squads.
    assert!(
        page.contains("<h1 class=\"squad-name\">No Such Guild</h1>\n  <p class=\"hint\">Named from the link · Europe</p>"),
        "{page}"
    );
    assert!(
        page.contains("Look for it in <a href=\"/g/us/no-such-guild\">Americas</a> or <a href=\"/g/tw/no-such-guild\">Taiwan</a>,\n  or go back to <a href=\"/squads\">your squads</a>."),
        "{page}"
    );
    // The fake knows the guild in EU only.
    no_such_guild(&app, &format!("/g/us/{GUILD}")).await;
    for bad in ["/g/xx/spark", "/g/eu/a--b", "/g/eu/a.b", "/g/eu/-x"] {
        app.get(bad).await.assert_not_found();
    }
}

#[laravel::test]
async fn guild_pages_need_armory_lookups(app: Application) {
    app.get(format!("/g/eu/{GUILD}")).await.assert_not_found();
}

fn with_few_new_guilds() -> Application {
    configure_with_armory()
        .with_env("LIMIT_NEW_GUILDS_PER_HOUR", "2")
        .create()
}

#[laravel::test(app = with_few_new_guilds)]
async fn opening_many_new_guilds_is_slowed_down(app: Application) {
    let _services = Services::fake();
    let known = format!("/g/eu/{GUILD}");
    app.get(&known).await.assert_ok();
    app.get("/g/eu/second-guild").await;
    app.get("/g/eu/third-guild")
        .await
        .assert_too_many_requests();
    // Guilds already followed don't count.
    app.page_after_work(&known, "Brannoc").await;
    app.get(&known).await.assert_ok();
}

#[laravel::test(app = with_armory)]
async fn character_cards_link_to_their_guild(app: Application) {
    let _services = Services::fake();
    let squad = app.squad("Lanterns").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.page_after_work(&squad, "Order of the Lantern").await;
    assert!(
        page.contains(&format!(
            "<a href=\"/g/eu/{GUILD}\" class=\"guild\" title=\"Order of the Lantern\">&lt;Order of the Lantern&gt;</a>"
        )),
        "{page}"
    );
    // The front page's made-up characters aren't linked anywhere.
    let front = app.page("/").await;
    assert!(front.contains("&lt;Lanterns of Ashwood&gt;"), "{front}");
    assert!(
        front.contains("<span class=\"guild\" title=\"Lanterns of Ashwood\">"),
        "on the row, unlinked: {front}"
    );
    assert!(!front.contains("href=\"/g/"), "{front}");
}

#[laravel::test]
async fn without_lookups_guilds_are_not_linked(app: Application) {
    let squad = app.squad("Lanterns").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.page(&squad).await;
    assert!(!page.contains("/g/eu/"), "{page}");
}
