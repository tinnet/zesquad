use laravel::foundation::ApplicationBuilder;

use crate::support::*;
use db::Visibility;

#[laravel::test]
async fn health_version_and_static_files(app: Application) {
    app.get("/healthz").await.assert_ok();
    let body = app.page("/version").await;
    assert!(body.contains("\"version\""), "{body}");

    let page = app.page("/").await;
    let css = page
        .split("href=\"")
        .find_map(|s| s.split('"').next().filter(|h| h.contains("/style.css?v=")))
        .unwrap();
    app.get(css)
        .await
        .assert_ok()
        .assert_header("content-type", "text/css");
    app.get("/static/x/nope.js").await.assert_not_found();
}

#[laravel::test]
async fn unknown_squads_and_pages_are_404(app: Application) {
    let body = app
        .get("/s/00000000-0000-0000-0000-000000000000")
        .await
        .assert_not_found()
        .text();
    assert!(body.contains("Not found"));
    app.get("/nope").await.assert_not_found();
    let r = app
        .add(
            "/s/00000000-0000-0000-0000-000000000000",
            "Aldric-Thornwood",
            "",
        )
        .await;
    r.assert_not_found();
    let r = app.post("/nope").await;
    r.assert_not_found();
    assert!(r.text().contains("There's nothing here."));
}

#[laravel::test]
async fn the_front_page_shows_what_the_site_has(app: Application) {
    let page = app.page("/").await;
    // A card each for squads and the auction house, leading to them.
    let cards: Vec<&str> = page
        .split("<section class=\"home-card\">")
        .skip(1)
        .collect();
    assert_eq!(cards.len(), 2, "{page}");
    assert!(cards[0].contains(r#"<h2><a href="/squads">Squads</a></h2>"#));
    assert!(cards[0].contains(r#"<a href="/squads" class="button">Start a squad</a>"#));
    assert!(cards[1].contains(r#"<h2><a href="/auctions">Auction house</a></h2>"#));
    // No squad form or lists of its own; those are on the squads page.
    let main = page.split("<main>").nth(1).unwrap();
    assert!(!main.contains("<form"), "{main}");

    let example = page.split("What a squad looks like").nth(1).unwrap();
    assert_eq!(example.matches("class=\"member ").count(), 3, "{example}");
    assert!(example.contains("Level 60"), "{example}");
    assert!(
        example.contains("3 characters · 2 at level 60 · 3 Alliance"),
        "{example}"
    );
    // Class tags from the made-up Armory data, typed tags, and nothing to click that changes
    // anything or leads to a squad that doesn't exist.
    assert!(
        example.contains(">Priest<") && example.contains(">raid<"),
        "{example}"
    );
    for absent in ["<form", "/s/example", "Remove", "+ tag"] {
        assert!(!example.contains(absent), "{absent} in {example}");
    }

    // Newcomers get how squads work on the squads page.
    let squads = app.page("/squads").await;
    assert!(squads.contains("How it works"), "{squads}");
    assert!(squads.contains("<h1>Start a squad</h1>"), "{squads}");

    // Someone with squads gets their list there instead, and the way to it on the front page.
    let squad = app.squad("Raiders").await;
    let visit = app.get(&squad).await;
    let squads = app.get("/squads").with_cookies_from(&visit).await.text();
    assert!(
        squads.contains("Your squads") && !squads.contains("How it works"),
        "{squads}"
    );
    let page = app.get("/").with_cookies_from(&visit).await.text();
    assert!(
        page.contains(r#"<a href="/squads" class="button">Your squads (1)</a>"#),
        "{page}"
    );
}

#[laravel::test]
async fn the_theme_switch_remembers_a_fixed_theme(app: Application) {
    let squad = app.squad("Raiders").await;

    // Every page offers it, following the system until picked.
    let page = app.page(&squad).await;
    assert!(page.contains(r#"class="theme-switch"#), "{page}");
    assert!(page.contains(r#"<html lang="en">"#), "{page}");
    assert!(
        page.contains(r#"value="auto" class="theme-option on" aria-pressed="true""#),
        "{page}"
    );

    // Picking one sets the cookie and goes back to the page.
    let r = app
        .post("/theme")
        .form([("theme", "dark"), ("next", &squad)])
        .await;
    r.assert_found().assert_redirect_to(&squad);
    let set = r.header("set-cookie").unwrap();
    assert!(
        set.starts_with("zesquad_theme=dark;") && set.contains("SameSite=Lax"),
        "{set}"
    );
    let page = app
        .get(&squad)
        .header("cookie", "zesquad_theme=dark")
        .await
        .text();
    assert!(
        page.contains(r#"<html lang="en" data-theme="dark">"#),
        "{page}"
    );
    assert!(
        page.contains(r#"value="dark" class="theme-option on" aria-pressed="true""#),
        "{page}"
    );
    assert!(
        page.contains(r##"content="#15140f" data-for="dark" media="all""##),
        "{page}"
    );

    // Auto forgets it; a cookie it doesn't know is auto too, and so is anywhere but here.
    let r = app
        .post("/theme")
        .form([("theme", "auto"), ("next", "https://evil.example/")])
        .await;
    r.assert_found().assert_redirect_to("/");
    let set = r.header("set-cookie").unwrap();
    assert!(
        set.starts_with("zesquad_theme=;") && set.contains("Max-Age=0"),
        "{set}"
    );
    let page = app
        .get(&squad)
        .header("cookie", "zesquad_theme=<b>")
        .await
        .text();
    assert!(page.contains(r#"<html lang="en">"#), "{page}");
}

#[laravel::test(app = with_password)]
async fn the_password_page_has_the_theme_switch_too(app: Application) {
    // Picking needs no session, and the login page shows the pick.
    let r = app
        .post("/theme")
        .form([("theme", "light"), ("next", "/login?next=%2Fsquads")])
        .await;
    r.assert_found().assert_redirect_to("/login?next=%2Fsquads");
    let page = app
        .get("/login?next=%2Fsquads")
        .header("cookie", "zesquad_theme=light")
        .await
        .text();
    assert!(
        page.contains(r#"<html lang="en" data-theme="light">"#),
        "{page}"
    );
    assert!(
        page.contains(r#"name="next" value="/login?next=%2Fsquads""#),
        "{page}"
    );
}

#[laravel::test]
async fn the_theme_cookie_is_secure_behind_https(app: Application) {
    let r = app
        .post("/theme")
        .header("x-forwarded-proto", "https")
        .form([("theme", "light")])
        .await;
    let set = r.header("set-cookie").unwrap();
    assert!(set.contains("; Secure"), "{set}");
}

#[laravel::test]
async fn every_page_links_the_privacy_page(app: Application) {
    let front = app.page("/").await;
    assert!(front.contains("href=\"/privacy\""), "{front}");
    let privacy = app.page("/privacy").await;
    assert!(privacy.contains("account id") && privacy.contains("zesquad_recent"));
    // Without logging in there's no account to see.
    app.get("/account").await.assert_not_found();
}

/// Where asking for `path` redirects to.
async fn moved(app: &Application, path: &str) -> String {
    app.get(path).await.location()
}

#[laravel::test]
async fn every_page_has_a_link_preview_card(app: Application) {
    // The site's, big on X too.
    let page = app.page("/").await;
    let site = og_image(&page);
    assert!(site.starts_with("/card.png?v="), "{site}");
    assert!(page.contains(r#"<meta name="twitter:card" content="summary_large_image">"#));
    assert!(page.contains(r#"<meta property="og:image:width" content="1200">"#));
    app.card(&site).await;
    // A card asked for by another version's URL is the current one's.
    assert_eq!(moved(&app, "/card.png?v=old").await, site);
}

#[laravel::test(app = with_auctions)]
async fn an_items_card_shows_its_price(app: Application) {
    let _services = Services::fake();
    auctions::follow(&app).await;
    app.page_after_work("/auctions", "1 in neither, 5 with icons.")
        .await;
    auctions::seed_overview().await;

    // Its price and how it moved, said in the preview too, with a card named by the snapshot it
    // shows.
    let page = app.page("/auctions/items/2589?region=eu&house=113").await;
    assert!(
        page.contains(r#"<meta property="og:description" content="4s 50c in Horde PvP (Europe), +350% in 24 hours."#),
        "{page}"
    );
    assert!(page.contains(r#"<meta property="og:title" content="Made-up Item 2589">"#));
    let item = og_image(&page);
    assert!(
        item.starts_with("/auctions/items/2589/card.png?region=eu&house=113&at="),
        "{item}"
    );
    let png = app.card(&item).await;
    // Drawn once, then kept.
    assert_eq!(app.card(&item).await, png);
    // Another snapshot's URL, or none, leads to this one; houses not followed have none.
    assert_eq!(
        moved(
            &app,
            "/auctions/items/2589/card.png?region=eu&house=113&at=1"
        )
        .await,
        item
    );
    assert_eq!(
        moved(&app, "/auctions/items/2589/card.png?region=eu&house=113").await,
        item
    );
    app.get("/auctions/items/2589/card.png?region=eu&house=999&at=0")
        .await
        .assert_not_found();
    // Each house has its own.
    let page = app.page("/auctions/items/2589?region=us&house=110").await;
    assert!(
        page.contains(r#"content="10c in Alliance PvP (Americas)."#),
        "{page}"
    );
    app.card(&og_image(&page)).await;
}

#[laravel::test(app = with_armory)]
async fn squads_and_characters_have_their_own_cards(app: Application) {
    let _services = Services::fake();
    // A squad's: named by what it shows, so a change makes another.
    let squad = app.squad("Raiders").await;
    let page = app.page(&squad).await;
    let before = og_image(&page);
    assert!(
        before.starts_with(&format!("{squad}/card.png?v=")),
        "{before}"
    );
    app.card(&before).await;
    app.add(&squad, "Aldric-Thornwood", "raid").await;
    app.page_after_work(&squad, "Level 26").await;
    let page = app.page(&squad).await;
    let after = og_image(&page);
    assert_ne!(after, before);
    assert!(
        page.contains("og:image:alt\" content=\"Raiders: 1 character · 1 at level 26"),
        "{page}"
    );
    assert_eq!(moved(&app, &before).await, after);
    app.card(&after).await;

    // A character's: what it is beside its render, said in the preview too.
    let page = app.page(&squad).await;
    let path = character_page(&page, 0);
    let page = app.page(&path).await;
    let card = og_image(&page);
    assert!(card.starts_with(&format!("{path}/card.png?v=")), "{card}");
    assert!(
        page.contains(r#"<meta property="og:description" content="Aldric: Level 26 Night Elf"#),
        "{page}"
    );
    assert!(page.contains(", in Raiders.\">"), "{page}");
    app.card(&card).await;
    assert_eq!(moved(&app, &format!("{path}/card.png?v=old")).await, card);
    // A private squad's character has no card of its own.
    db::set_visibility(&squad, Visibility::Private).await;
    app.get(&card).await.assert_not_found();
}

/// With limits low enough to run into.
fn with_low_limits() -> Application {
    low_limits(configure_with_login()).create()
}

fn low_limits(app: ApplicationBuilder) -> ApplicationBuilder {
    app.with_envs([
        ("LIMIT_LOGINS_PER_MINUTE", "2"),
        ("LIMIT_NEW_SQUADS_PER_HOUR", "1"),
        ("LIMIT_CHANGES_PER_MINUTE", "3"),
    ])
}

#[laravel::test(app = with_low_limits)]
async fn repeated_logins_and_changes_are_slowed_down(app: Application) {
    let _services = Services::fake();
    let me = db::user("Testhero#1234").await;
    // Logging in: the second start is the last.
    start_login(&app, "/").await;
    start_login(&app, "/").await;
    let r = app.get("/auth/login").await;
    r.assert_too_many_requests();
    assert!(r.header("retry-after").unwrap().parse::<u64>().unwrap() > 0);
    assert!(r.text().contains("Wait a minute,"));

    // One new squad, then no more.
    let squad = app.squad_by(Some(&me), "Thursday raiders").await;
    let r = app
        .post("/squads")
        .form([("name", "Another")])
        .acting_as(&me)
        .await;
    r.assert_too_many_requests();
    // The wait is as long as the limit says.
    assert!(r.text().contains("Wait an hour,"));

    // Changes: three, then refused, htmx included; looking is never limited.
    for tag in ["a", "b", "c"] {
        let r = app
            .post(format!("{squad}/characters"))
            .form([("character", &format!("Aldric-Thorn{tag}"))])
            .acting_as(&me)
            .await;
        r.assert_found();
    }
    let r = app
        .htmx(&squad, &format!("{squad}/characters"))
        .form([("character", "Bryn-Ashvale")])
        .acting_as(&me)
        .await;
    r.assert_too_many_requests();
    for _ in 0..10 {
        app.get(&squad).acting_as(&me).await.assert_ok();
    }
    // Logging out always works.
    let r = app.post("/logout").acting_as(&me).await;
    r.assert_found();
    // The page tells htmx users why nothing happened.
    let page = app.page("/").await;
    assert!(page.contains("/slow-down.js"), "{page}");
}

/// Not behind a proxy anyone trusts, with limits low enough to run into.
fn without_a_proxy() -> Application {
    low_limits(zesquad::testing::configure())
        .with_env("TRUSTED_PROXIES", "")
        .create()
}

fn behind_a_proxy() -> Application {
    low_limits(zesquad::testing::configure()).create()
}

/// Starts a squad, forwarded for these addresses.
async fn start_squad_for(app: &Application, forwarded_for: &str) -> TestResponse {
    app.post("/squads")
        .form([("name", "Raiders")])
        .header("x-forwarded-for", forwarded_for)
        .await
}

#[laravel::test(app = behind_a_proxy)]
async fn behind_a_trusted_proxy_each_client_has_its_own_limits(app: Application) {
    // What the client put in front of the proxy's X-Forwarded-For entry means nothing.
    start_squad_for(&app, "203.0.113.1, 192.0.2.1")
        .await
        .assert_found();
    start_squad_for(&app, "203.0.113.2, 192.0.2.1")
        .await
        .assert_too_many_requests();
    start_squad_for(&app, "192.0.2.2").await.assert_found();
}

#[laravel::test(app = without_a_proxy)]
async fn without_a_trusted_proxy_forwarded_addresses_mean_nothing(app: Application) {
    // Everyone here is 127.0.0.1.
    start_squad_for(&app, "192.0.2.1").await.assert_found();
    start_squad_for(&app, "192.0.2.2")
        .await
        .assert_too_many_requests();
}

fn with_password_and_one_guess() -> Application {
    zesquad::testing::configure()
        .with_envs([
            ("SITE_PASSWORD", PASSWORD),
            ("LIMIT_LOGINS_PER_MINUTE", "1"),
        ])
        .create()
}

#[laravel::test(app = with_password_and_one_guess)]
async fn only_who_gave_the_password_can_log_out(app: Application) {
    let guess = async || app.post("/login").form([("password", "wrong")]).await;

    guess().await.assert_found();
    guess()
        .await
        .assert_status(429)
        .assert_see("Slow down")
        .assert_dont_see("Log out");
}
