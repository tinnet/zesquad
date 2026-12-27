//! How many queries a page takes, whatever is on it.

use laravel::db;
use laravel::testing::prelude::*;
use zesquad::models::User;

use crate::support::{App, Arc, Duration, GOOD_CODE, app_with_login, log_in_as};

/// How many queries `path` takes `user`, asked twice: with nothing kept yet, and once what was
/// parsed is kept.
async fn queries(app: &App, user: &User, path: &str) -> [usize; 2] {
    // An app of its own, so nothing is kept from other requests.
    let fresh = app.restarted();
    let ran = Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = Arc::clone(&ran);
    fresh
        .scope(async move || {
            db::listen(move |query| log.lock().unwrap().push(query.sql.clone()));
        })
        .await;

    let mut counts = [0; 2];
    for count in &mut counts {
        ran.lock().unwrap().clear();
        fresh.get(path).acting_as(user).await.assert_ok();
        *count = ran.lock().unwrap().len();
    }
    counts
}

#[tokio::test]
async fn a_big_squad_takes_no_more_queries_than_a_small_one() {
    let app = app_with_login(None).await;
    let me = log_in_as(&app, GOOD_CODE, "/").await;
    let user = app
        .laravel
        .scope(async || User::query().first_or_fail().await)
        .await
        .unwrap();

    let mut taken = Vec::new();
    for size in [1, 10] {
        let squad = app.squad_as(&me, "Raiders").await;
        for n in 0..size {
            let name = format!("Aldric-Thornwood{}", "a".repeat(n));
            let form = [("character", &*name), ("tags", "raid, alt")];
            app.post_as(&me, &format!("{squad}/characters"), &form)
                .await;
        }
        while app
            .page_as(&me, &squad)
            .await
            .1
            .contains("hx-trigger=\"every")
        {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        taken.push(queries(&app, &user, &squad).await);
    }

    assert_eq!(taken[0], taken[1]);
}
