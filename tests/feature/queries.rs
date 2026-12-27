//! How many queries a page takes, whatever is on it.

use std::sync::{Arc, Mutex};

use zesquad::models::{Character, Squad, Tag, User};

use crate::support::*;

/// Makes `owner` a squad of `size` characters the Armory knows, two tags each.
async fn squad_of(size: usize, owner: &User) -> String {
    let squad = Squad::factory().owned_by(owner).create().await.unwrap();
    Character::factory()
        .found(26)
        .count(size)
        .for_(Character::squad, &squad)
        .has(Character::tags, Tag::factory().count(2))
        .recycle(&squad)
        .create()
        .await
        .unwrap();

    zesquad::links::squad(&squad.id)
}

#[laravel::test(app = with_login)]
async fn a_big_squad_takes_no_more_queries_than_a_small_one(app: Application) {
    let me = db::user("Testhero#1234").await;
    let ran = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&ran);
    laravel::db::listen(move |query| log.lock().unwrap().push(query.sql.clone()));

    let mut taken = Vec::new();
    for size in [1, 10] {
        let squad = squad_of(size, &me).await;
        // Nothing of it is parsed yet, then all of it is.
        for documents_read in [1, 0] {
            ran.lock().unwrap().clear();
            let page = app.get(&squad).acting_as(&me).await.assert_ok().text();
            assert_eq!(page.matches("Level 26").count(), size, "{page}");

            let queries = std::mem::take(&mut *ran.lock().unwrap());
            let documents = queries
                .iter()
                .filter(|sql| sql.contains("`armory_documents`"));
            assert_eq!(documents.count(), documents_read, "{queries:#?}");
            taken.push(queries.len());
        }
    }

    assert_eq!(taken[..2], taken[2..]);
}
