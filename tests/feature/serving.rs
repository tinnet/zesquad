//! How the app behaves where it runs: behind proxies, for probes and bots, with bad settings.

use laravel::foundation::ApplicationBuilder;

use crate::support::*;

/// Behind a proxy that ends TLS, which nobody told the app about.
fn behind_an_unknown_proxy() -> Application {
    zesquad::testing::configure()
        .with_env("TRUSTED_PROXIES", "")
        .create()
}

/// A request as a client sends it that doesn't say where it comes from. The test client always
/// says so; a value that isn't text counts as none.
fn unsaid(request: TestRequest) -> TestRequest {
    request.header("sec-fetch-site", "é")
}

#[laravel::test(app = behind_an_unknown_proxy)]
async fn an_https_app_url_is_enough_behind_a_proxy(app: Application) {
    // As the proxy passes them on: over HTTP.
    let arrives = |url: &str| url.replacen("https", "http", 1);

    let started = app
        .post("http://zesquad.test/squads")
        .form([("name", "Raiders")])
        .await;
    let squad = started.assert_found().header("location").unwrap();
    assert!(squad.starts_with("https://zesquad.test/s/"), "{squad}");

    let page = app.page(&arrives(squad)).await;
    assert!(!page.contains("http://zesquad.test"), "{page}");
    assert!(page.contains("https://zesquad.test/s/"), "{page}");

    // Back to the page it was sent from, with what went wrong and the order still picked.
    let from = format!("{squad}?sort=level");
    let refused = app
        .post(arrives(&format!("{squad}/characters")))
        .header("referer", &from)
        .form([("character", "nobody")])
        .await;
    refused.assert_found().assert_header("location", &from);
    app.get(arrives(&from))
        .with_cookies_from(&refused)
        .await
        .assert_ok()
        .assert_see("Check “nobody”");
}

#[laravel::test]
async fn reading_starts_no_session(app: Application) {
    for path in [
        "/",
        "/squads",
        "/version",
        "/robots.txt",
        "/card.png",
        "/nope",
    ] {
        let page = unsaid(app.get(path)).header("accept-language", "en").await;
        page.assert_cookie_missing("zesquad_session");
    }
    app.assert_database_count("sessions", 0).await;
}

fn over_plain_http() -> Application {
    zesquad::testing::configure()
        .with_env("APP_URL", "http://zesquad.test")
        .create()
}

#[laravel::test(app = over_plain_http)]
async fn a_browser_over_plain_http_sends_forms(app: Application) {
    let send = |origin: &'static str| {
        unsaid(app.post("http://zesquad.test/squads"))
            .header("origin", origin)
            .form([("name", "Raiders")])
    };

    send("http://zesquad.test").await.assert_found();
    for elsewhere in ["http://elsewhere.test", "http://zesquad.test:81", "null"] {
        send(elsewhere).await.assert_forbidden();
    }
}

#[laravel::test]
async fn a_form_without_its_token_says_so(app: Application) {
    unsaid(app.post("/squads"))
        .form([("name", "Raiders")])
        .await
        .assert_forbidden()
        .assert_see("This form is out of date")
        .assert_dont_see("Only members");
}

fn without_a_database() -> Application {
    zesquad::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", "sqlite:///nowhere/zesquad.db")
        .create()
}

#[laravel::test(app = without_a_database)]
async fn it_is_unhealthy_without_its_database(app: Application) {
    app.get("/healthz").await.assert_status(503);
}

fn refusal(configured: ApplicationBuilder) -> String {
    configured
        .try_create()
        .expect_err("refuses to start")
        .to_string()
}

#[test]
fn settings_that_make_no_sense_are_refused() {
    let set = |name, value| refusal(zesquad::testing::configure().with_env(name, value));

    let region = set("SITE_REGION", "xx");
    assert!(region.contains("`SITE_REGION` is set to `xx`"), "{region}");
    let refresh = set("BATTLENET_REFRESH_MINUTES", "0");
    assert!(
        refresh.contains("`BATTLENET_REFRESH_MINUTES` is set to `0`"),
        "{refresh}"
    );
}

#[laravel::test]
async fn a_session_is_written_only_when_it_changes(app: Application) {
    let started = app.post("/squads").form([("name", "Raiders")]).await;
    let page = started
        .assert_found()
        .header("location")
        .unwrap()
        .to_owned();
    let seen = async || {
        laravel::db::table("sessions")
            .value::<laravel::time::Timestamp>("last_activity")
            .await
            .unwrap()
            .unwrap()
    };
    let start = seen().await;

    app.travel(59.minutes());
    app.get(&page).with_cookies_from(&started).await.assert_ok();
    assert_eq!(seen().await, start);

    app.travel(2.minutes());
    app.get(&page).with_cookies_from(&started).await.assert_ok();
    assert!(seen().await > start);
}
