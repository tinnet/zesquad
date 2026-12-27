use crate::support::*;

#[tokio::test]
async fn health_version_and_static_files() {
    let app = app(false).await;
    assert_eq!(app.get("/healthz").await.0, StatusCode::OK);
    let (status, body) = app.get("/version").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("\"version\""), "{body}");

    let (_, page) = app.get("/").await;
    let css = page
        .split("href=\"")
        .find_map(|s| s.split('"').next().filter(|h| h.contains("/style.css?v=")))
        .unwrap();
    let r = app
        .http
        .get(format!("{}{css}", app.base))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(r.headers()[header::CONTENT_TYPE], "text/css");
    assert_eq!(app.get("/static/x/nope.js").await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn unknown_squads_and_pages_are_404() {
    let app = app(false).await;
    let (status, body) = app.get("/s/00000000-0000-0000-0000-000000000000").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(body.contains("Not found"));
    assert_eq!(app.get("/nope").await.0, StatusCode::NOT_FOUND);
    let r = app
        .add(
            "/s/00000000-0000-0000-0000-000000000000",
            "Aldric-Thornwood",
            "",
        )
        .await;
    assert_eq!(r.status(), StatusCode::NOT_FOUND);
    let r = app.post("/nope", &[]).await;
    assert_eq!(r.status(), StatusCode::NOT_FOUND);
    assert!(r.text().await.unwrap().contains("There's nothing here."));
}

#[tokio::test]
async fn the_front_page_shows_what_the_site_has() {
    let app = app(false).await;
    let (_, page) = app.get("/").await;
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
    let (_, squads) = app.get("/squads").await;
    assert!(squads.contains("How it works"), "{squads}");
    assert!(squads.contains("<h1>Start a squad</h1>"), "{squads}");

    // Someone with squads gets their list there instead, and the way to it on the front page.
    let squad = app.squad("Raiders").await;
    let cookie = recent_cookie(&app.get_with(&squad, "").await);
    let squads = app.get_with("/squads", &cookie).await.text().await.unwrap();
    assert!(
        squads.contains("Your squads") && !squads.contains("How it works"),
        "{squads}"
    );
    let page = app.get_with("/", &cookie).await.text().await.unwrap();
    assert!(
        page.contains(r#"<a href="/squads" class="button">Your squads (1)</a>"#),
        "{page}"
    );
}

#[tokio::test]
async fn the_theme_switch_remembers_a_fixed_theme() {
    let app = app(false).await;
    let squad = app.squad("Raiders").await;

    // Every page offers it, following the system until picked.
    let (_, page) = app.get(&squad).await;
    assert!(page.contains(r#"class="theme-switch"#), "{page}");
    assert!(page.contains(r#"<html lang="en">"#), "{page}");
    assert!(
        page.contains(r#"value="auto" class="theme-option on" aria-pressed="true""#),
        "{page}"
    );

    // Picking one sets the cookie and goes back to the page.
    let r = app
        .post("/theme", &[("theme", "dark"), ("next", &squad)])
        .await;
    assert_eq!(r.status(), StatusCode::FOUND);
    assert_eq!(r.headers()[header::LOCATION], squad.as_str());
    let set = r.headers()[header::SET_COOKIE].to_str().unwrap().to_owned();
    assert!(
        set.starts_with("zesquad_theme=dark;") && set.contains("SameSite=Lax"),
        "{set}"
    );
    let page = app
        .get_with(&squad, "zesquad_theme=dark")
        .await
        .text()
        .await
        .unwrap();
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
        .post(
            "/theme",
            &[("theme", "auto"), ("next", "https://evil.example/")],
        )
        .await;
    assert_eq!(r.headers()[header::LOCATION], "/");
    let set = r.headers()[header::SET_COOKIE].to_str().unwrap();
    assert!(
        set.starts_with("zesquad_theme=;") && set.contains("Max-Age=0"),
        "{set}"
    );
    let page = app
        .get_with(&squad, "zesquad_theme=<b>")
        .await
        .text()
        .await
        .unwrap();
    assert!(page.contains(r#"<html lang="en">"#), "{page}");
}

#[tokio::test]
async fn the_password_page_has_the_theme_switch_too() {
    let app = app_with(false, Some(PASSWORD)).await;
    // Picking needs no session, and the login page shows the pick.
    let r = app
        .post(
            "/theme",
            &[("theme", "light"), ("next", "/login?next=%2Fsquads")],
        )
        .await;
    assert_eq!(r.status(), StatusCode::FOUND);
    assert_eq!(r.headers()[header::LOCATION], "/login?next=%2Fsquads");
    let page = app
        .get_with("/login?next=%2Fsquads", "zesquad_theme=light")
        .await
        .text()
        .await
        .unwrap();
    assert!(
        page.contains(r#"<html lang="en" data-theme="light">"#),
        "{page}"
    );
    assert!(
        page.contains(r#"name="next" value="/login?next=%2Fsquads""#),
        "{page}"
    );
}

#[tokio::test]
async fn the_theme_cookie_is_secure_behind_https() {
    let app = app(false).await;
    let r = app
        .http
        .post(format!("{}/theme", app.base))
        .header("x-forwarded-proto", "https")
        .form(&[("theme", "light")])
        .send()
        .await
        .unwrap();
    let set = r.headers()[header::SET_COOKIE].to_str().unwrap();
    assert!(set.contains("; Secure"), "{set}");
}

#[tokio::test]
async fn every_page_links_the_privacy_page() {
    let app = app(false).await;
    let (_, front) = app.get("/").await;
    assert!(front.contains("href=\"/privacy\""), "{front}");
    let (status, privacy) = app.get("/privacy").await;
    assert_eq!(status, StatusCode::OK);
    assert!(privacy.contains("account id") && privacy.contains("zesquad_recent"));
    // Without logging in there's no account to see.
    assert_eq!(app.get("/account").await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn pages_have_link_preview_cards() {
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    seed_overview(&app.db().await).await;

    // Every page has the site's card, big on X too.
    let (_, page) = app.get("/").await;
    let site = og_image(&page);
    assert!(site.starts_with("/card.png?v="), "{site}");
    assert!(page.contains(r#"<meta name="twitter:card" content="summary_large_image">"#));
    assert!(page.contains(r#"<meta property="og:image:width" content="1200">"#));
    app.card(&site).await;
    // A card asked for by another version's URL is the current one's.
    assert_eq!(app.moved("/card.png?v=old").await, site);

    // An item's: its price and how it moved, said in the preview too, with a card named by the
    // snapshot it shows.
    let (_, page) = app.get("/auctions/items/2589?region=eu&house=113").await;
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
        app.moved("/auctions/items/2589/card.png?region=eu&house=113&at=1")
            .await,
        item
    );
    assert_eq!(
        app.moved("/auctions/items/2589/card.png?region=eu&house=113")
            .await,
        item
    );
    let (status, _) = app
        .get("/auctions/items/2589/card.png?region=eu&house=999&at=0")
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // Each house has its own.
    let (_, page) = app.get("/auctions/items/2589?region=us&house=110").await;
    assert!(
        page.contains(r#"content="10c in Alliance PvP (Americas)."#),
        "{page}"
    );
    app.card(&og_image(&page)).await;

    // A squad's: named by what it shows, so a change makes another.
    let squad = app.squad("Raiders").await;
    let (_, page) = app.get(&squad).await;
    let before = og_image(&page);
    assert!(
        before.starts_with(&format!("{squad}/card.png?v=")),
        "{before}"
    );
    app.card(&before).await;
    app.add(&squad, "Aldric-Thornwood", "raid").await;
    app.wait_for(&squad, "Level 26").await;
    let (_, page) = app.get(&squad).await;
    let after = og_image(&page);
    assert_ne!(after, before);
    assert!(
        page.contains("og:image:alt\" content=\"Raiders: 1 character · 1 at level 26"),
        "{page}"
    );
    assert_eq!(app.moved(&before).await, after);
    app.card(&after).await;

    // A character's: what it is beside its render, said in the preview too.
    let (_, page) = app.get(&squad).await;
    let path = character_page(&page, 0);
    let (_, page) = app.get(&path).await;
    let card = og_image(&page);
    assert!(card.starts_with(&format!("{path}/card.png?v=")), "{card}");
    assert!(
        page.contains(r#"<meta property="og:description" content="Aldric: Level 26 Night Elf"#),
        "{page}"
    );
    assert!(page.contains(", in Raiders.\">"), "{page}");
    app.card(&card).await;
    assert_eq!(app.moved(&format!("{path}/card.png?v=old")).await, card);
    // A private squad's character has no card of its own.
    sqlx::query("UPDATE squads SET visibility = 'private'")
        .execute(&app.db().await)
        .await
        .unwrap();
    assert_eq!(app.get(&card).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn repeated_logins_and_changes_are_slowed_down() {
    let app = app_tweaked(true, None, false, true, |s| s.limits = Some([2, 1, 3, 2])).await;
    let me = log_in_bnet(&app, "/").await;
    // Logging in: the second start is the last.
    start_login(&app, "/").await;
    let r = app.get_with("/auth/login", "").await;
    assert_eq!(r.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(
        r.headers()[header::RETRY_AFTER]
            .to_str()
            .unwrap()
            .parse::<u64>()
            .unwrap()
            > 0
    );
    assert!(r.text().await.unwrap().contains("Wait a minute,"));

    // One new squad, then no more.
    let squad = app.squad_as(&me, "Thursday raiders").await;
    let r = app.post_as(&me, "/squads", &[("name", "Another")]).await;
    assert_eq!(r.status(), StatusCode::TOO_MANY_REQUESTS);
    // The wait is as long as the limit says.
    assert!(r.text().await.unwrap().contains("Wait an hour,"));

    // Changes: three, then refused, htmx included; looking is never limited.
    for tag in ["a", "b", "c"] {
        let r = app
            .post_as(
                &me,
                &format!("{squad}/characters"),
                &[("character", &format!("Aldric-Thorn{tag}"))],
            )
            .await;
        assert_eq!(r.status(), StatusCode::FOUND);
    }
    let r = app
        .htmx_as(
            &me,
            &format!("{squad}/characters"),
            &[("character", "Bryn-Ashvale")],
        )
        .await;
    assert_eq!(r.status(), StatusCode::TOO_MANY_REQUESTS);
    for _ in 0..10 {
        assert_eq!(app.page_as(&me, &squad).await.0, StatusCode::OK);
    }
    // Logging out always works.
    let r = app.post_as(&me, "/logout", &[]).await;
    assert_eq!(r.status(), StatusCode::FOUND);
    // The page tells htmx users why nothing happened.
    let (_, page) = app.get("/").await;
    assert!(page.contains("/slow-down.js"), "{page}");
}

#[tokio::test]
async fn behind_a_trusted_proxy_each_client_has_its_own_limits() {
    /// Starts a squad with these headers; the status.
    async fn post(app: &App, headers: &[(&str, &str)]) -> StatusCode {
        let mut request = app
            .http
            .post(format!("{}/squads", app.base))
            .form(&[("name", "Raiders")]);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        request.send().await.unwrap().status()
    }
    let app_trusting = |proxies| {
        app_tweaked(false, None, false, false, move |s| {
            s.limits = Some([2, 1, 3, 2]);
            s.trusted_proxies = proxies;
        })
    };
    let (ok, slow) = (StatusCode::FOUND, StatusCode::TOO_MANY_REQUESTS);

    // What the client put in front of the proxy's X-Forwarded-For entry means nothing.
    let app = app_trusting("*").await;
    assert_eq!(
        post(&app, &[("x-forwarded-for", "203.0.113.1, 192.0.2.1")]).await,
        ok
    );
    assert_eq!(
        post(&app, &[("x-forwarded-for", "203.0.113.2, 192.0.2.1")]).await,
        slow
    );
    assert_eq!(post(&app, &[("x-forwarded-for", "192.0.2.2")]).await, ok);

    // Not trusted: every header is ignored, and everyone here is 127.0.0.1.
    let app = app_trusting("").await;
    assert_eq!(post(&app, &[("x-forwarded-for", "192.0.2.1")]).await, ok);
    assert_eq!(post(&app, &[("x-forwarded-for", "192.0.2.2")]).await, slow);
}
