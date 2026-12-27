use crate::support::*;

#[laravel::test(app = with_armory)]
async fn api_prints_what_battle_net_answers(app: Application) {
    let _services = Services::fake();
    let path = format!("/data/wow/guild/{GUILD}");

    app.command(&format!("api {path}"))
        .await
        .assert_successful()
        .assert_output_contains("200 OK\n{")
        .assert_output_contains("Order of the Lantern");
    app.command("api /data/wow/guild/no-such-guild --region us")
        .await
        .assert_successful()
        .assert_output_contains("404 Not Found");
}

#[laravel::test]
async fn api_needs_credentials(app: Application) {
    app.command("api /data/wow/region/index")
        .await
        .assert_failed();
}
