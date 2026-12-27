use crate::support::*;

#[tokio::test]
async fn with_a_password_everything_but_health_and_static_needs_a_login() {
    let app = app_with(false, Some(PASSWORD)).await;
    let r = app
        .http
        .get(format!("{}/s/abc?tag=raid", app.base))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::FOUND);
    assert_eq!(
        r.headers()[header::LOCATION],
        "/login?next=%2Fs%2Fabc%3Ftag%3Draid"
    );
    assert_eq!(
        app.post("/squads", &[("name", "x")]).await.status(),
        StatusCode::FOUND
    );
    // Unknown paths too, so they don't reveal what exists.
    for path in ["/nope", "/loginx"] {
        let r = app
            .http
            .get(format!("{}{path}", app.base))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::FOUND, "{path}");
    }

    assert_eq!(app.get("/healthz").await.0, StatusCode::OK);
    assert_eq!(app.get("/version").await.0, StatusCode::OK);
    let (status, login) = app.get("/login?next=/s/abc").await;
    assert_eq!(status, StatusCode::OK);
    assert!(login.contains("type=\"password\"") && login.contains("value=\"/s/abc\""));
    let css = login
        .split("href=\"")
        .find_map(|s| s.split('"').next().filter(|h| h.contains("/style.css?v=")))
        .unwrap();
    assert_eq!(app.get(css).await.0, StatusCode::OK);
}

#[tokio::test]
async fn the_right_password_logs_in_and_back_to_where_you_were() {
    let app = app_with(false, Some(PASSWORD)).await;
    let r = log_in(&app, PASSWORD, "/?from=login").await;
    assert_eq!(r.status(), StatusCode::FOUND);
    assert_eq!(r.headers()[header::LOCATION], "/?from=login");
    let set_cookie = set_session(&r);
    assert!(
        set_cookie.contains("HttpOnly") && set_cookie.contains("SameSite=Lax"),
        "{set_cookie}"
    );
    let cookie = session(&r);

    let page = app
        .http
        .get(format!("{}/", app.base))
        .header(header::COOKIE, &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(page.status(), StatusCode::OK);
    assert!(page.text().await.unwrap().contains("Log out"));

    let created = app
        .http
        .post(format!("{}/squads", app.base))
        .header(header::COOKIE, &cookie)
        .form(&[("name", "Raiders")])
        .send()
        .await
        .unwrap();
    assert!(
        created.headers()[header::LOCATION]
            .to_str()
            .unwrap()
            .starts_with("/s/")
    );
}

#[tokio::test]
async fn a_wrong_password_or_cookie_gets_nowhere() {
    let app = app_with(false, Some(PASSWORD)).await;
    let r = log_in(&app, "Correct horse", "/").await;
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
    let guest = session(&r);
    assert!(r.text().await.unwrap().contains("not the password"));
    // Every visitor gets a session; this one doesn't let anyone in.
    let page = app.get_with("/", &guest).await;
    assert_eq!(page.status(), StatusCode::FOUND);

    let forged = app
        .http
        .get(format!("{}/", app.base))
        .header(header::COOKIE, "zesquad_session=00ff")
        .send()
        .await
        .unwrap();
    assert_eq!(forged.status(), StatusCode::FOUND);
}

#[tokio::test]
async fn login_only_redirects_within_the_site() {
    let app = app_with(false, Some(PASSWORD)).await;
    // Browsers drop the tab and newline, which would leave //evil.example.
    for next in [
        "https://evil.example/",
        "/\t/evil.example",
        "/\n/evil.example",
    ] {
        let r = log_in(&app, PASSWORD, next).await;
        assert_eq!(r.status(), StatusCode::FOUND, "{next:?}");
        assert_eq!(r.headers()[header::LOCATION], "/", "{next:?}");
    }
}

#[tokio::test]
async fn without_a_password_login_still_only_redirects_within_the_site() {
    let app = app(false).await;
    for next in ["/%09/evil.example", "/%0A/evil.example", "/%5Cevil.example"] {
        let r = app
            .http
            .get(format!("{}/login?next={next}", app.base))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::FOUND, "{next}");
        assert_eq!(r.headers()[header::LOCATION], "/", "{next}");
    }
}

#[tokio::test]
async fn htmx_requests_without_a_session_are_sent_to_the_login_page() {
    let app = app_with(false, Some(PASSWORD)).await;
    // Back to the page htmx was on, not the form's endpoint or the polled fragment.
    let r = app
        .http
        .post(format!("{}/s/abc/characters", app.base))
        .header("HX-Request", "true")
        .header("HX-Current-URL", format!("{}/s/abc?tag=raid", app.base))
        .form(&[("character", "Aldric-Thornwood")])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(
        r.headers()["hx-redirect"],
        "/login?next=%2Fs%2Fabc%3Ftag%3Draid"
    );
    let r = app
        .http
        .get(format!("{}/s/abc/roster", app.base))
        .header("HX-Request", "true")
        .header("HX-Current-URL", format!("{}/s/abc", app.base))
        .send()
        .await
        .unwrap();
    assert_eq!(r.headers()["hx-redirect"], "/login?next=%2Fs%2Fabc");

    // Without the header, the front page: the endpoint itself isn't a page.
    let r = app
        .http
        .post(format!("{}/s/abc/characters", app.base))
        .header("HX-Request", "true")
        .form(&[("character", "Aldric-Thornwood")])
        .send()
        .await
        .unwrap();
    assert_eq!(r.headers()["hx-redirect"], "/login?next=%2F");
}

#[tokio::test]
async fn a_form_post_without_a_session_returns_to_the_page_it_came_from() {
    let app = app_with(false, Some(PASSWORD)).await;
    let post = |referer: Option<String>| {
        let mut r = app
            .http
            .post(format!("{}/s/abc/characters", app.base))
            .form(&[("character", "Aldric-Thornwood")]);
        if let Some(referer) = referer {
            r = r.header(header::REFERER, referer);
        }
        r.send()
    };
    let r = post(Some(format!("{}/s/abc", app.base))).await.unwrap();
    assert_eq!(r.status(), StatusCode::FOUND);
    assert_eq!(r.headers()[header::LOCATION], "/login?next=%2Fs%2Fabc");
    let r = post(None).await.unwrap();
    assert_eq!(r.headers()[header::LOCATION], "/login?next=%2F");
    // Only the path of a Referer counts, and it must pass the same-site check.
    let r = post(Some("https://evil.example/%09/x".into()))
        .await
        .unwrap();
    assert_eq!(r.headers()[header::LOCATION], "/login?next=%2F%2509%2Fx");
}

#[tokio::test]
async fn logging_out_clears_the_session() {
    let app = app_with(false, Some(PASSWORD)).await;
    let before = session(&log_in(&app, PASSWORD, "/").await);
    assert_eq!(
        app.get_with("/privacy", &before).await.status(),
        StatusCode::OK
    );

    let r = app.post_with("/logout", &before).await;
    assert_eq!(r.status(), StatusCode::FOUND);
    // The session that was logged in is gone, and the new one isn't.
    for cookie in [before, session(&r)] {
        let page = app.get_with("/privacy", &cookie).await;
        assert_eq!(page.status(), StatusCode::FOUND);
    }
}

#[tokio::test]
async fn without_a_password_there_is_no_login() {
    let app = app(false).await;
    assert_eq!(app.get("/").await.0, StatusCode::OK);
    assert!(!app.get("/").await.1.contains("Log out"));
    let r = app
        .http
        .get(format!("{}/login?next=/s/x", app.base))
        .send()
        .await
        .unwrap();
    assert_eq!(r.headers()[header::LOCATION], "/s/x");
}

#[tokio::test]
async fn logging_in_with_battle_net() {
    let app = app_with_login(None).await;
    let (_, page) = app.get("/auctions?x=1").await;
    assert!(
        page.contains("href=\"/auth/login?next=%2Fauctions%3Fx%3D1\""),
        "{page}"
    );
    let (_, front) = app.get("/").await;
    assert!(front.contains("Log in with Battle.net") && !front.contains("Log out"));

    let session = log_in_bnet(&app, "/auctions?x=1").await;
    let page = app.get_with("/", &session).await.text().await.unwrap();
    assert!(
        page.contains("Testhero#1234") && page.contains("Log out"),
        "{page}"
    );
    assert!(!page.contains("Log in with Battle.net"), "{page}");

    // The database keeps the account and the session, never the cookie itself.
    let db = db::open(&app.dir.path().join("zesquad.db")).await;
    let token = session.strip_prefix("zesquad_session=").unwrap();
    let (users, stored): (i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM users), (SELECT COUNT(*) FROM sessions WHERE id = ?)",
    )
    .bind(token)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!((users, stored), (1, 0));

    // Logging in again is the same account.
    log_in_bnet(&app, "/").await;
    let users: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(users, 1);

    // Logging out ends the session for good.
    let r = app
        .http
        .post(format!("{}/logout", app.base))
        .header(header::COOKIE, &session)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::FOUND);
    assert_eq!(r.headers()[header::LOCATION], "/");
    let page = app.get_with("/", &session).await.text().await.unwrap();
    assert!(!page.contains("Testhero#1234"), "{page}");
}

#[tokio::test]
async fn sessions_last_a_month_and_are_extended_when_used() {
    let app = app_with_login(None).await;
    let session = log_in_bnet(&app, "/").await;
    let db = db::open(&app.dir.path().join("zesquad.db")).await;
    let last_used = |days: i64| {
        sqlx::query("UPDATE sessions SET last_activity = datetime('now', ? || ' days')")
            .bind(-days)
            .execute(&db)
    };

    // Used on its last day, it starts another month, for the server and the browser.
    last_used(29).await.unwrap();
    let r = app.get_with("/", &session).await;
    let cookie = set_session(&r);
    assert!(cookie.contains("Max-Age=2592000"), "{cookie}");
    assert!(r.text().await.unwrap().contains("Testhero#1234"));
    let idle: i64 = sqlx::query_scalar(
        "SELECT unixepoch() - unixepoch(last_activity) FROM sessions WHERE user_id IS NOT NULL",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert!((0..60).contains(&idle), "{idle}");

    // An expired one is nobody.
    last_used(31).await.unwrap();
    let page = app.get_with("/", &session).await.text().await.unwrap();
    assert!(!page.contains("Testhero#1234"), "{page}");
}

#[tokio::test]
async fn your_account_shows_what_is_kept_and_can_go() {
    let app = app_with_login(None).await;
    // Not logged in: log in first, then come back.
    let r = app.get_with("/account", "").await;
    assert_eq!(r.status(), StatusCode::FOUND);
    assert_eq!(r.headers()[header::LOCATION], "/auth/login?next=%2Faccount");

    let phone = log_in_bnet(&app, "/").await;
    let laptop = log_in_bnet(&app, "/").await;
    let page = app.get_with("/account", &phone).await.text().await.unwrap();
    assert!(
        page.contains("<strong>Testhero#1234</strong>, since just now"),
        "{page}"
    );
    assert!(page.contains("href=\"/account\""), "{page}");

    // Log out everywhere ends both sessions, keeps the account.
    let r = app.post_with("/account/sessions/delete", &phone).await;
    assert_eq!(r.status(), StatusCode::FOUND);
    for session in [&phone, &laptop] {
        let page = app.get_with("/", session).await.text().await.unwrap();
        assert!(!page.contains("Testhero#1234"));
    }
    let db = db::open(&app.dir.path().join("zesquad.db")).await;
    let count = |sql: &'static str| {
        let db = db.clone();
        async move {
            sqlx::query_scalar::<_, i64>(sql)
                .fetch_one(&db)
                .await
                .unwrap()
        }
    };
    assert_eq!(count("SELECT COUNT(*) FROM users").await, 1);
    let logged_in = "SELECT COUNT(*) FROM sessions WHERE user_id IS NOT NULL";
    assert_eq!(count(logged_in).await, 0);

    // Deleting the account leaves nothing about you.
    let session = log_in_bnet(&app, "/").await;
    let r = app.post_with("/account/delete", &session).await;
    assert_eq!(r.status(), StatusCode::FOUND);
    for session in [session, set_cookie(&r, "zesquad_session").unwrap()] {
        let r = app.get_with("/account", &session).await;
        assert_eq!(r.status(), StatusCode::FOUND);
    }
    assert_eq!(count("SELECT COUNT(*) FROM users").await, 0);
    assert_eq!(count(logged_in).await, 0);
    // Without a session, the account actions only send you to log in.
    let r = app.post_with("/account/delete", "").await;
    assert_eq!(r.status(), StatusCode::FOUND);
    assert!(
        r.headers()[header::LOCATION]
            .to_str()
            .unwrap()
            .starts_with("/auth/login")
    );
}

/// Every visitor gets a session: checks that the one in this response isn't logged in.
async fn assert_nobody(app: &App, r: &reqwest::Response) {
    let session = set_cookie(r, "zesquad_session").unwrap();
    let account = app.get_with("/account", &session).await;
    assert_eq!(account.status(), StatusCode::FOUND);
}

#[tokio::test]
async fn a_login_must_come_back_to_where_it_started() {
    let app = app_with_login(None).await;
    // Starts a login and comes back with `query`; one comes back only once, so each try is new.
    let callback = async |query: &str, keep_cookie: bool| {
        let (cookie, state) = start_login(&app, "/").await;
        let query = query.replace("{state}", &state);
        let cookie = if keep_cookie { cookie } else { String::new() };
        app.get_with(&format!("/auth/callback?{query}"), &cookie)
            .await
    };
    let good = format!("code={GOOD_CODE}&state={{state}}");
    // Another state, no state, no login cookie: refused, nobody logged in.
    for (q, c) in [
        (&*format!("code={GOOD_CODE}&state=other"), true),
        (&*format!("code={GOOD_CODE}"), true),
        (&*good, false),
    ] {
        let r = callback(q, c).await;
        assert_eq!(r.status(), StatusCode::BAD_REQUEST, "{q}");
        assert_nobody(&app, &r).await;
        assert!(r.text().await.unwrap().contains("Log in again"));
    }
    // Declining on Battle.net's page.
    let r = callback("error=access_denied&state={state}", true).await;
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    assert!(r.text().await.unwrap().contains("nothing was shared"));
    // A code Battle.net doesn't accept.
    let r = callback("code=bad&state={state}", true).await;
    assert_eq!(r.status(), StatusCode::BAD_GATEWAY);
    assert_nobody(&app, &r).await;
    // A made-up session cookie is nobody.
    let page = app
        .get_with("/", "zesquad_session=0123456789abcdef")
        .await
        .text()
        .await
        .unwrap();
    assert!(page.contains("Log in with Battle.net"), "{page}");
    // Somewhere else to return to is the front page.
    let session_cookie = {
        let (cookie, state) = start_login(&app, "//evil.example").await;
        let r = app
            .get_with(
                &format!("/auth/callback?code={GOOD_CODE}&state={state}"),
                &cookie,
            )
            .await;
        assert_eq!(r.headers()[header::LOCATION], "/");
        set_cookie(&r, "zesquad_session")
    };
    assert!(session_cookie.is_some());
}

#[tokio::test]
async fn without_a_public_url_there_is_no_battle_net_login() {
    let app = app(true).await;
    let (_, page) = app.get("/").await;
    assert!(!page.contains("Log in with Battle.net"), "{page}");
    assert_eq!(app.get("/auth/login").await.0, StatusCode::NOT_FOUND);
    assert_eq!(
        app.get("/auth/callback?code=x&state=y").await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn logging_out_ends_both_the_password_and_the_battle_net_session() {
    let app = app_with_login(Some(PASSWORD)).await;
    let password = session(&log_in(&app, PASSWORD, "/").await);
    let bnet = {
        let r = app.get_with("/auth/login?next=/", &password).await;
        let to = reqwest::Url::parse(r.headers()[header::LOCATION].to_str().unwrap()).unwrap();
        let state = to
            .query_pairs()
            .find(|(k, _)| k == "state")
            .unwrap()
            .1
            .into_owned();
        let r = app
            .get_with(
                &format!("/auth/callback?code={GOOD_CODE}&state={state}"),
                &password,
            )
            .await;
        set_cookie(&r, "zesquad_session").unwrap()
    };
    // One session knows both.
    let both = bnet;
    let page = app.get_with("/", &both).await.text().await.unwrap();
    assert!(page.contains("Testhero#1234"), "{page}");
    let r = app
        .http
        .post(format!("{}/logout", app.base))
        .header(header::COOKIE, &both)
        .send()
        .await
        .unwrap();
    assert_eq!(r.headers()[header::LOCATION], "/login");
    for session in [both, set_cookie(&r, "zesquad_session").unwrap()] {
        // Not let in, and with the password not logged in either.
        let r = app.get_with("/account", &session).await;
        assert_eq!(r.headers()[header::LOCATION], "/login?next=%2Faccount");
        let r = app
            .post_as(&session, "/login", &[("password", PASSWORD)])
            .await;
        let r = app
            .get_with("/account", &set_cookie(&r, "zesquad_session").unwrap())
            .await;
        assert_eq!(r.headers()[header::LOCATION], "/auth/login?next=%2Faccount");
    }
}

#[tokio::test]
async fn deleting_your_account_hands_your_squads_on() {
    let app = app_with_login(None).await;
    let owner = log_in_as(&app, GOOD_CODE, "/").await;
    let friend = log_in_as(&app, FRIEND_CODE, "/").await;
    let stranger = log_in_as(&app, STRANGER_CODE, "/").await;
    let shared = app.squad_as(&owner, "Thursday raiders").await;
    let alone = app.squad_as(&owner, "Solo alts").await;
    let invite = invite_path(&app.page_as(&owner, &format!("{shared}/settings")).await.1);
    // The friend joined first, so the squad goes to them, not the stranger.
    app.post_as(&friend, &invite, &[]).await;
    app.post_as(&stranger, &invite, &[]).await;
    let db = app.db().await;
    sqlx::query("UPDATE squad_members SET created_at = datetime(created_at, '-10 seconds') WHERE user_id = ?")
        .bind(user_id(&db, "Friendly#5678").await)
        .execute(&db)
        .await
        .unwrap();
    // The friend's own squad isn't touched.
    let theirs = app.squad_as(&friend, "Friendly alts").await;

    let (_, page) = app.page_as(&owner, "/account").await;
    assert!(
        page.contains("Thursday raiders</a>: goes to <strong>Friendly#5678</strong>"),
        "{page}"
    );
    assert!(
        page.contains("Solo alts</a>: <strong>deleted</strong>"),
        "{page}"
    );
    assert!(!page.contains("Friendly alts"), "{page}");

    let r = app.post_as(&owner, "/account/delete", &[]).await;
    assert_eq!(r.status(), StatusCode::FOUND);
    assert_eq!(app.page_as(&friend, &alone).await.0, StatusCode::NOT_FOUND);
    let (_, page) = app.page_as(&friend, &format!("{shared}/settings")).await;
    assert!(
        page.contains("<strong>Friendly#5678</strong> · owner · you"),
        "{page}"
    );
    assert!(
        page.contains("Members (2)") && !page.contains("Testhero"),
        "{page}"
    );
    let (_, page) = app.page_as(&friend, &format!("{theirs}/settings")).await;
    assert!(page.contains("Members (1)"), "{page}");
}
