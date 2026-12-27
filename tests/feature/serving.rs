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
async fn bots_leave_no_session_behind(app: Application) {
    for path in [
        "/",
        "/squads",
        "/version",
        "/robots.txt",
        "/card.png",
        "/nope",
    ] {
        unsaid(app.get(path)).await;
    }
    app.assert_database_count("sessions", 0).await;

    // A browser over plain HTTP: its forms need the token.
    let page = unsaid(app.get("/squads"))
        .header("accept-language", "en")
        .await;
    page.assert_ok().assert_see_html("name=\"_token\"");
    app.assert_database_count("sessions", 1).await;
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
