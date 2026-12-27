use crate::support::*;

#[laravel::test(app = with_password)]
async fn with_a_password_everything_but_health_and_static_needs_a_login(app: Application) {
    let r = app.get("/s/abc?tag=raid").await;
    r.assert_found()
        .assert_redirect_to("/login?next=%2Fs%2Fabc%3Ftag%3Draid");
    app.post("/squads")
        .form([("name", "x")])
        .await
        .assert_found();
    // Unknown paths too, so they don't reveal what exists.
    for path in ["/nope", "/loginx"] {
        app.get(path).await.assert_found();
    }

    app.get("/healthz").await.assert_ok();
    app.get("/version").await.assert_ok();
    let login = app.page("/login?next=/s/abc").await;
    assert!(login.contains("type=\"password\"") && login.contains("value=\"/s/abc\""));
    let css = login
        .split("href=\"")
        .find_map(|s| s.split('"').next().filter(|h| h.contains("/style.css?v=")))
        .unwrap();
    app.get(css).await.assert_ok();
}

#[laravel::test(app = with_password)]
async fn the_right_password_logs_in_and_back_to_where_you_were(app: Application) {
    let r = log_in(&app, PASSWORD, "/?from=login").await;
    r.assert_found().assert_redirect_to("/?from=login");
    let set_cookie = set_session(&r);
    assert!(
        set_cookie.contains("HttpOnly") && set_cookie.contains("SameSite=Lax"),
        "{set_cookie}"
    );

    app.get("/")
        .with_cookies_from(&r)
        .await
        .assert_ok()
        .assert_see("Log out");

    let created = app
        .post("/squads")
        .with_cookies_from(&r)
        .form([("name", "Raiders")])
        .await;
    assert!(created.location().starts_with("/s/"));
}

#[laravel::test(app = with_password)]
async fn a_wrong_password_or_cookie_gets_nowhere(app: Application) {
    let r = log_in(&app, "Correct horse", "/").await;
    r.assert_redirect_to("/login?next=%2F");
    app.get("/login?next=%2F")
        .with_cookies_from(&r)
        .await
        .assert_see("not the password");
    // Every visitor gets a session; this one doesn't let anyone in.
    r.assert_cookie_present("zesquad_session");
    app.get("/").with_cookies_from(&r).await.assert_found();

    let forged = app.get("/").header("cookie", "zesquad_session=00ff").await;
    forged.assert_found();
}

#[laravel::test(app = with_password)]
async fn login_only_redirects_within_the_site(app: Application) {
    // Browsers drop the tab and newline, which would leave //evil.example.
    for next in [
        "https://evil.example/",
        "/\t/evil.example",
        "/\n/evil.example",
    ] {
        let r = log_in(&app, PASSWORD, next).await;
        r.assert_found().assert_redirect_to("/");
    }
}

#[laravel::test]
async fn without_a_password_login_still_only_redirects_within_the_site(app: Application) {
    for next in ["/%09/evil.example", "/%0A/evil.example", "/%5Cevil.example"] {
        let r = app.get(format!("/login?next={next}")).await;
        r.assert_found().assert_redirect_to("/");
    }
}

#[laravel::test(app = with_password)]
async fn htmx_requests_without_a_session_are_sent_to_the_login_page(app: Application) {
    // Back to the page htmx was on, not the form's endpoint or the polled fragment.
    let r = app
        .post("/s/abc/characters")
        .header("hx-request", "true")
        .header("HX-Current-URL", format!("{PUBLIC_URL}/s/abc?tag=raid"))
        .form([("character", "Aldric-Thornwood")])
        .await;
    r.assert_ok()
        .assert_header("hx-redirect", "/login?next=%2Fs%2Fabc%3Ftag%3Draid");
    let r = app
        .get("/s/abc/roster")
        .header("HX-Request", "true")
        .header("HX-Current-URL", format!("{PUBLIC_URL}/s/abc"))
        .await;
    r.assert_header("hx-redirect", "/login?next=%2Fs%2Fabc");

    // Without the header, the front page: the endpoint itself isn't a page.
    let r = app
        .post("/s/abc/characters")
        .header("hx-request", "true")
        .form([("character", "Aldric-Thornwood")])
        .await;
    r.assert_header("hx-redirect", "/login?next=%2F");
}

#[laravel::test(app = with_password)]
async fn a_form_post_without_a_session_returns_to_the_page_it_came_from(app: Application) {
    let post = |referer: Option<String>| {
        let mut r = app
            .post("/s/abc/characters")
            .form([("character", "Aldric-Thornwood")]);
        if let Some(referer) = referer {
            r = r.header("referer", referer);
        }
        r
    };
    let r = post(Some(format!("{PUBLIC_URL}/s/abc"))).await;
    r.assert_found()
        .assert_redirect_to("/login?next=%2Fs%2Fabc");
    let r = post(None).await;
    r.assert_found().assert_redirect_to("/login?next=%2F");
    // Only the path of a Referer counts, and it must pass the same-site check.
    let r = post(Some("https://evil.example/%09/x".into())).await;
    r.assert_found()
        .assert_redirect_to("/login?next=%2F%2509%2Fx");
}

#[laravel::test(app = with_password)]
async fn logging_out_clears_the_session(app: Application) {
    let before = log_in(&app, PASSWORD, "/").await;
    app.get("/privacy")
        .with_cookies_from(&before)
        .await
        .assert_ok();

    let r = app.post("/logout").with_cookies_from(&before).await;
    r.assert_found();
    // The session that was logged in is gone, and the new one isn't.
    for session in [before, r] {
        session.assert_cookie_present("zesquad_session");
        app.get("/privacy")
            .with_cookies_from(&session)
            .await
            .assert_found();
    }
}

#[laravel::test]
async fn without_a_password_there_is_no_login(app: Application) {
    app.get("/").await.assert_ok();
    assert!(!app.page("/").await.contains("Log out"));
    let r = app.get("/login?next=/s/x").await;
    r.assert_found().assert_redirect_to("/s/x");
}

#[laravel::test(app = with_login)]
async fn logging_in_with_battle_net(app: Application) {
    let _services = Services::fake();
    let page = app.page("/auctions?x=1").await;
    assert!(
        page.contains("href=\"/auth/login?next=%2Fauctions%3Fx%3D1\""),
        "{page}"
    );
    let front = app.page("/").await;
    assert!(front.contains("Log in with Battle.net") && !front.contains("Log out"));

    let session = log_in_with_battle_net(&app, "/auctions?x=1").await;
    let page = app.get("/").with_cookies_from(&session).await.text();
    assert!(
        page.contains("Testhero#1234") && page.contains("Log out"),
        "{page}"
    );
    assert!(!page.contains("Log in with Battle.net"), "{page}");

    // The database keeps the account and the session, never the cookie itself.
    let cookie = set_session(&session);
    let cookie = cookie.strip_prefix("zesquad_session=").unwrap();
    assert!(!db::has_session(cookie.split(';').next().unwrap()).await);
    assert_eq!((db::user_count().await, db::logins().await), (1, 1));

    // Logging in again is the same account.
    log_in_with_battle_net(&app, "/").await;
    assert_eq!(db::user_count().await, 1);

    // Logging out ends the session for good.
    let r = app.post("/logout").with_cookies_from(&session).await;
    r.assert_found().assert_redirect_to("/");
    let page = app.get("/").with_cookies_from(&session).await.text();
    assert!(!page.contains("Testhero#1234"), "{page}");
}

#[laravel::test(app = with_login)]
async fn sessions_last_a_month_and_are_extended_when_used(app: Application) {
    let _services = Services::fake();
    let session = log_in_with_battle_net(&app, "/").await;

    // Used on its last day, it starts another month, for the server and the browser.
    app.travel(29.days());
    let r = app.get("/").with_cookies_from(&session).await;
    r.assert_see("Testhero#1234");
    let cookie = set_session(&r);
    assert!(cookie.contains("Max-Age=2592000"), "{cookie}");
    app.travel(29.days());
    let r = app.get("/").with_cookies_from(&r).await;
    r.assert_see("Testhero#1234");

    // An expired one is nobody.
    app.travel(31.days());
    let r = app.get("/").with_cookies_from(&r).await;
    r.assert_dont_see("Testhero#1234");
}

#[laravel::test(app = with_login)]
async fn your_account_shows_what_is_kept_and_can_go(app: Application) {
    let _services = Services::fake();
    // Not logged in: log in first, then come back.
    let r = app.get("/account").await;
    r.assert_redirect_to("/auth/login");
    let started = app.get("/auth/login").with_cookies_from(&r).await;
    let state = sent_to_battle_net(&started);
    let r = come_back(&app, &started, &state).await;
    r.assert_redirect_to("/account");

    let phone = log_in_with_battle_net(&app, "/").await;
    let laptop = log_in_with_battle_net(&app, "/").await;
    app.get("/account")
        .with_cookies_from(&phone)
        .await
        .assert_see_html("<strong>Testhero#1234</strong>, since just now")
        .assert_see_html("href=\"/account\"");

    // Log out everywhere ends both sessions, keeps the account.
    let r = app
        .delete("/account/sessions")
        .with_cookies_from(&phone)
        .await;
    r.assert_found();
    for session in [&phone, &laptop] {
        app.get("/")
            .with_cookies_from(session)
            .await
            .assert_dont_see("Testhero#1234");
    }
    assert_eq!((db::user_count().await, db::logins().await), (1, 0));

    // Deleting the account leaves nothing about you.
    let session = log_in_with_battle_net(&app, "/").await;
    let r = app.delete("/account").with_cookies_from(&session).await;
    r.assert_found();
    for session in [session, r] {
        session.assert_cookie_present("zesquad_session");
        app.get("/account")
            .with_cookies_from(&session)
            .await
            .assert_found();
    }
    assert_eq!((db::user_count().await, db::logins().await), (0, 0));
    // Without a session, the account actions only send you to log in.
    let r = app.delete("/account").await;
    assert!(r.location().starts_with("/auth/login"));
}

/// Every visitor gets a session: checks that the one in this response isn't logged in.
async fn assert_nobody(app: &Application, response: &TestResponse) {
    response
        .assert_cookie_present("zesquad_session")
        .assert_guest();
    app.get("/account")
        .with_cookies_from(response)
        .await
        .assert_found();
}

#[laravel::test(app = with_login)]
async fn a_login_must_come_back_to_where_it_started(app: Application) {
    let _services = Services::fake();
    // Starts a login and comes back with `query`; one comes back only once, so each try is new.
    let callback = async |query: &str, keep_cookie: bool| {
        let (started, state) = start_login(&app, "/").await;
        let query = query.replace("{state}", &state);
        let back = app.get(format!("/auth/callback?{query}"));
        if keep_cookie {
            back.with_cookies_from(&started).await
        } else {
            back.await
        }
    };
    let good = format!("code={GOOD_CODE}&state={{state}}");
    // Another state, no state, no login cookie: refused, nobody logged in.
    for (query, keep_cookie) in [
        (&*format!("code={GOOD_CODE}&state=other"), true),
        (&*format!("code={GOOD_CODE}"), true),
        (&*good, false),
    ] {
        let r = callback(query, keep_cookie).await;
        r.assert_bad_request().assert_see("Log in again");
        assert_nobody(&app, &r).await;
    }
    // Declining on Battle.net's page.
    let r = callback("error=access_denied&state={state}", true).await;
    r.assert_forbidden().assert_see("nothing was shared");
    // A code Battle.net doesn't accept.
    let r = callback("code=bad&state={state}", true).await;
    r.assert_status(502);
    assert_nobody(&app, &r).await;
    // A made-up session cookie is nobody.
    app.get("/")
        .header("cookie", "zesquad_session=0123456789abcdef")
        .await
        .assert_see("Log in with Battle.net");
    // Somewhere else to return to is the front page.
    let (started, state) = start_login(&app, "//evil.example").await;
    let r = come_back(&app, &started, &state).await;
    r.assert_found()
        .assert_redirect_to("/")
        .assert_authenticated();
}

#[laravel::test(app = with_armory)]
async fn without_a_public_url_there_is_no_battle_net_login(app: Application) {
    let _services = Services::fake();
    let page = app.page("/").await;
    assert!(!page.contains("Log in with Battle.net"), "{page}");
    app.get("/auth/login").await.assert_not_found();
    app.get("/auth/callback?code=x&state=y")
        .await
        .assert_not_found();
}

#[laravel::test(app = with_password_and_login)]
async fn logging_out_ends_both_the_password_and_the_battle_net_session(app: Application) {
    let _services = Services::fake();
    let password = log_in(&app, PASSWORD, "/").await;
    let started = app
        .get("/auth/login?next=/")
        .with_cookies_from(&password)
        .await;
    let state = sent_to_battle_net(&started);
    // One session knows both.
    let both = come_back(&app, &password, &state).await;
    app.get("/")
        .with_cookies_from(&both)
        .await
        .assert_see("Testhero#1234");

    let r = app.post("/logout").with_cookies_from(&both).await;
    r.assert_found().assert_redirect_to("/login");
    for session in [both, r] {
        // Not let in, and with the password not logged in either.
        let r = app.get("/account").with_cookies_from(&session).await;
        r.assert_found()
            .assert_redirect_to("/login?next=%2Faccount");
        let r = app
            .post("/login")
            .form([("password", PASSWORD)])
            .with_cookies_from(&session)
            .await;
        let r = app.get("/account").with_cookies_from(&r).await;
        r.assert_redirect_to("/auth/login");
    }
}

#[laravel::test(app = with_login)]
async fn deleting_your_account_hands_your_squads_on(app: Application) {
    let _services = Services::fake();
    let owner = db::user("Testhero#1234").await;
    let friend = db::user("Friendly#5678").await;
    let stranger = db::user("Stranger#9012").await;
    let shared = app.squad_by(Some(&owner), "Thursday raiders").await;
    let alone = app.squad_by(Some(&owner), "Solo alts").await;
    let invite = invite_path(
        &app.get(format!("{shared}/settings"))
            .acting_as(&owner)
            .await
            .text(),
    );
    // The friend joined first, so the squad goes to them, not the stranger.
    app.post(&invite).acting_as(&friend).await;
    app.travel(10.seconds());
    app.post(&invite).acting_as(&stranger).await;
    // The friend's own squad isn't touched.
    let theirs = app.squad_by(Some(&friend), "Friendly alts").await;

    let page = app.get("/account").acting_as(&owner).await.text();
    assert!(
        page.contains("Thursday raiders</a>: goes to <strong>Friendly#5678</strong>"),
        "{page}"
    );
    assert!(
        page.contains("Solo alts</a>: <strong>deleted</strong>"),
        "{page}"
    );
    assert!(!page.contains("Friendly alts"), "{page}");

    let r = app.delete("/account").acting_as(&owner).await;
    r.assert_found();
    app.get(&alone).acting_as(&friend).await.assert_not_found();
    let page = app
        .get(format!("{shared}/settings"))
        .acting_as(&friend)
        .await
        .text();
    assert!(
        page.contains("<strong>Friendly#5678</strong> · owner · you"),
        "{page}"
    );
    assert!(
        page.contains("Members (2)") && !page.contains("Testhero"),
        "{page}"
    );
    let page = app
        .get(format!("{theirs}/settings"))
        .acting_as(&friend)
        .await
        .text();
    assert!(page.contains("Members (1)"), "{page}");
}
