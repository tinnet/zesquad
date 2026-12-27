//! Calls the real Battle.net API. Ignored by `just test`; `just network-test` runs it with the
//! credentials from .env and a real character in `ZESQUAD_TEST_CHARACTER` (`Name-Surname`), in
//! `ZESQUAD_TEST_REGION` (default `eu`). Real character names stay out of the repo, so the
//! character comes from the environment.

extern crate app as zesquad;

use laravel::Application;
use laravel::prelude::*;
use zesquad::config::services::BattleNet as Config;
use zesquad::services::battlenet::{BattleNet, Dump, Lookup};
use zesquad_core::armory::{Documents, Endpoint, Profile};
use zesquad_core::auctions;
use zesquad_core::{CharacterName, Region};

/// The app with the credentials from .env.
fn app() -> Application {
    let app = zesquad::testing::configure().create();
    assert!(
        app.config().section::<Config>().is_enabled(),
        "set BATTLENET_CLIENT_ID and BATTLENET_CLIENT_SECRET (or put them in .env)"
    );

    app
}

async fn client() -> Inject<BattleNet> {
    laravel::resolve().await.unwrap()
}

#[tokio::test]
#[ignore = "calls the real Battle.net API"]
async fn looks_up_a_real_forever_character() {
    app()
        .scope(async || {
            let name: CharacterName = std::env::var("ZESQUAD_TEST_CHARACTER")
                .expect("set ZESQUAD_TEST_CHARACTER=Name-Surname to a Forever character")
                .parse()
                .unwrap();
            let region: Region = std::env::var("ZESQUAD_TEST_REGION")
                .map_or(Ok(Region::Eu), |r| r.parse())
                .unwrap();
            let client = client().await;
            let mut docs = Documents::default();
            for endpoint in [Endpoint::Summary, Endpoint::Media, Endpoint::Equipment] {
                match client
                    .character(region, &name.key(), endpoint)
                    .await
                    .unwrap()
                {
                    Lookup::Found(doc) => docs.set(endpoint, doc),
                    Lookup::NotFound => panic!(
                        "{} not found on {} in {region}",
                        endpoint.as_str(),
                        name.key()
                    ),
                }
            }
            let profile = Profile::from_documents(&docs);
            assert_eq!(
                profile.name.as_deref().map(str::to_lowercase),
                Some(name.name().to_lowercase())
            );
            assert!(
                profile.level.is_some() && profile.class.is_some(),
                "{profile:?}"
            );
            assert!(profile.avatar_url.is_some(), "{profile:?}");
        })
        .await;
}

#[tokio::test]
#[ignore = "calls the real Battle.net API"]
async fn unknown_characters_are_not_found() {
    app()
        .scope(async || {
            let lookup = client()
                .await
                .character(Region::Eu, "nobody-xqzvjw", Endpoint::Summary)
                .await
                .unwrap();
            assert!(matches!(lookup, Lookup::NotFound));
        })
        .await;
}

#[tokio::test]
#[ignore = "calls the real Battle.net API"]
async fn reads_real_auction_houses_in_eu_and_us() {
    app()
        .scope(async || {
            let client = client().await;
            for region in auctions::REGIONS {
                let mut dumps = Vec::new();
                for commodities in [false, true] {
                    let Dump::Changed {
                        body,
                        last_modified,
                    } = client
                        .auctions(region, 110, commodities, None)
                        .await
                        .unwrap()
                    else {
                        panic!("{region}: a plain request gets the dump");
                    };
                    // Asking again with its Last-Modified gets a 304 instead of the dump.
                    let since = last_modified.expect("dumps have a Last-Modified");
                    let again = client
                        .auctions(region, 110, commodities, Some(&since))
                        .await
                        .unwrap();
                    assert!(matches!(again, Dump::NotModified), "{region}");
                    dumps.push(body);
                }
                let snapshot = auctions::snapshot(&[&dumps[0], &dumps[1]]).unwrap();
                // A busy house: thousands of items (about 7,000 in November 2026).
                assert!(
                    snapshot.items.len() > 1000,
                    "{region}: {}",
                    snapshot.items.len()
                );
            }
        })
        .await;
}

/// The followed houses are hard-coded; this notices if Blizzard renumbers them.
#[tokio::test]
#[ignore = "calls the real Battle.net API"]
async fn the_followed_auction_houses_still_exist() {
    app()
        .scope(async || {
            let client = client().await;
            for region in auctions::REGIONS {
                let path = format!("/data/wow/ruleset/{}/auctions/index", auctions::RULESET);
                let response = client
                    .raw(region, &path, &region.dynamic_namespace())
                    .await
                    .unwrap();
                let body = response.text();
                assert_eq!(response.status(), 200, "{region}: {body}");
                let index: serde_json::Value = serde_json::from_str(&body).unwrap();
                let houses = index["auctions"].as_array().unwrap();
                for (id, faction, _) in auctions::HOUSES {
                    let name = houses
                        .iter()
                        .find(|h| h["id"] == id)
                        .and_then(|h| h["name"].as_str())
                        .unwrap_or_else(|| panic!("{region}: no house {id} in {body}"));
                    let expected = match faction {
                        auctions::Faction::Alliance => "Alliance",
                        auctions::Faction::Horde => "Horde",
                    };
                    assert!(name.contains(expected), "{region}: house {id} is {name:?}");
                }
            }
        })
        .await;
}
