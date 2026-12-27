use laravel::queue;
use zesquad::jobs::{AnnounceJoin, FollowAuctionHouse, PostCard, RefreshCharacter, RefreshGuild};

use crate::support::*;

/// On the real queue, whose jobs wait for [`work`].
fn with_queue() -> Application {
    configure_with_armory()
        .with_env("QUEUE_CONNECTION", "database")
        .create()
}

/// Works the jobs that are ready.
async fn work(app: &Application) {
    app.command("queue:work --queue=high,default --stop-when-empty")
        .await
        .assert_successful();
}

#[laravel::test(app = with_armory)]
async fn adding_a_character_queues_its_look_up_ahead_of_the_others(app: Application) {
    let queue = queue::fake();
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;

    queue.assert_pushed_where::<RefreshCharacter>(|job| {
        job.character.key == "aldric-thornwood" && job.queue() == "high"
    });

    app.get(format!("/g/eu/{GUILD}")).await.assert_ok();
    queue.assert_pushed_where::<RefreshGuild>(|job| job.queue() == "high");
}

#[laravel::test(app = with_armory)]
async fn a_character_is_queued_only_once(app: Application) {
    let queue = queue::fake();
    let first = app.squad("Raiders").await;
    let second = app.squad("Thursday raiders").await;
    app.add(&first, "Aldric-Thornwood", "").await;
    app.add(&second, "Aldric-Thornwood", "").await;
    run_schedule(&app).await;

    queue.assert_pushed_times::<RefreshCharacter>(1);
}

#[laravel::test(app = with_auctions)]
async fn auction_houses_are_queued_apart_and_only_when_due(app: Application) {
    let queue = queue::fake().only::<FollowAuctionHouse>();
    let _services = Services::fake();
    run_schedule(&app).await;
    run_schedule(&app).await;

    let houses = zesquad_core::auctions::followed().count();
    queue.assert_pushed_times::<FollowAuctionHouse>(houses);
    queue.assert_pushed_where::<FollowAuctionHouse>(|job| job.queue() == "auctions");
    drop(queue);

    auctions::follow(&app).await;
    let queue = queue::fake();
    run_schedule(&app).await;
    queue.assert_not_pushed::<FollowAuctionHouse>();
}

#[laravel::test(app = with_queue)]
async fn a_look_up_waits_for_the_worker(app: Application) {
    let _services = Services::fake();
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    app.get(&squad)
        .await
        .assert_see_html("Looking up on the Armory");

    work(&app).await;
    app.get(&squad).await.assert_see_html("Level 26");
}

#[laravel::test(app = with_queue)]
async fn a_join_is_posted_once_discord_is_back(app: Application) {
    let services = Services::fake();
    let squad = app.squad("Raiders").await;
    app.connect_discord(&squad).await;
    services.world().discord_refuses = Some(503);
    app.add(&squad, "Aldric-Thornwood", "").await;
    work(&app).await;

    // It waits to be tried again, without the webhook's secret.
    let queued = db::queued().await;
    assert!(
        queued.len() == 1 && queued[0].contains("AnnounceJoin"),
        "{queued:?}"
    );
    assert!(!queued[0].contains(WEBHOOK_TOKEN), "{queued:?}");

    let refused = services.discord_messages().len();
    services.world().discord_refuses = None;
    let character = db::character("Aldric").await;
    app.job(AnnounceJoin { character }).await.assert_succeeded();
    assert_eq!(
        services.discord_messages()[refused..],
        ["Aldric Thornwood joined"]
    );

    // And only once.
    let character = db::character("Aldric").await;
    app.job(AnnounceJoin { character }).await.assert_succeeded();
    assert_eq!(services.discord_messages().len(), refused + 1);
}

#[laravel::test(app = with_queue)]
async fn news_a_deleted_webhook_refuses_fails_for_good_without_its_secret(app: Application) {
    let services = Services::fake();
    let squad = app.squad("Raiders").await;
    app.connect_discord(&squad).await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    work(&app).await;

    services.world().level = Some(27);
    services.world().discord_refuses = Some(404);
    let member = member_id(&app.page(&squad).await, 0);
    app.refresh(&squad, &member).await;
    work(&app).await;

    let kept = db::queued().await;
    assert!(
        kept.len() == 1 && kept[0].contains("PostCard") && kept[0].contains("404"),
        "{kept:?}"
    );
    assert!(!kept[0].contains(WEBHOOK_TOKEN), "{kept:?}");
}

#[laravel::test(app = with_armory)]
async fn news_goes_to_the_queue_for_each_squad(app: Application) {
    let services = Services::fake();
    let squads = [app.squad("Raiders").await, app.squad("Thursday").await];
    for squad in &squads {
        app.connect_discord(squad).await;
        app.add(squad, "Aldric-Thornwood", "").await;
    }
    let member = member_id(&app.page(&squads[0]).await, 0);

    let queue = queue::fake().only::<PostCard>();
    services.world().level = Some(27);
    app.refresh(&squads[0], &member).await;

    queue.assert_pushed_times::<PostCard>(2);
    queue.assert_pushed_where::<PostCard>(|job| {
        job.card["embeds"][0]["title"] == "Aldric Thornwood reached level 27"
    });
}

#[laravel::test(app = with_armory)]
async fn battle_nets_failures_are_stored_with_the_character(app: Application) {
    let queue = queue::fake();
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    drop(queue);

    // Asked again when it's due, not by the queue.
    let services = Services::fake();
    services.world().armory_down = true;
    let character = db::armory_character("aldric-thornwood").await;
    app.job(RefreshCharacter { character })
        .await
        .assert_succeeded();
    let character = db::armory_character("aldric-thornwood").await;
    assert!(character.error.is_some_and(|error| error.contains("503")));
}
