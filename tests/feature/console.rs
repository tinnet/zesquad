use laravel::testing::prelude::*;

use crate::support::*;

#[tokio::test]
async fn api_prints_what_battle_net_answers() {
    let path = format!("/data/wow/guild/{GUILD}");

    let app = app(true).await;
    app.laravel
        .command(&format!("api {path}"))
        .await
        .assert_successful()
        .assert_output_contains("200 OK\n{")
        .assert_output_contains("Order of the Lantern");
    app.laravel
        .command("api /data/wow/guild/no-such-guild --region us")
        .await
        .assert_successful()
        .assert_output_contains("404 Not Found");
}

#[tokio::test]
async fn api_needs_credentials() {
    let app = app(false).await;

    app.laravel
        .command("api /data/wow/region/index")
        .await
        .assert_failed();
}
