//! What stays out of the logs. In its own test binary, for the same reason as `telemetry.rs`:
//! other tests, without a subscriber, could switch the log lines off for this one.

use std::io::Write;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use reqwest::{StatusCode, Url, header, redirect::Policy};
use zesquad::{Settings, db, discord, login};
use zesquad_core::account::Identity;
use zesquad_core::discord::{Webhook, hello};
use zesquad_core::{Region, SquadName};

const WEBHOOK_TOKEN: &str = "fake-Token_abc";

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Discord where nothing listens, like when it can't be reached.
fn discord_down() -> discord::Config {
    let nowhere = Url::parse("http://127.0.0.1:1").unwrap();
    discord::Config {
        api_url: nowhere.clone(),
        public_url: None,
        render_url: nowhere,
    }
}

fn webhook_url() -> String {
    format!("https://discord.com/api/webhooks/123456789012345678/{WEBHOOK_TOKEN}")
}

/// Logs in a made-up player, straight in the database, and returns their cookie.
async fn log_in(db: &sqlx::SqlitePool, id: &str, battletag: &str) -> String {
    let identity = Identity {
        id: id.into(),
        battletag: battletag.into(),
    };
    let user = db::upsert_user(db, &identity).await.unwrap();
    db::create_session(db, user.id, &login::hash(id), db::now() + 86_400 * 30)
        .await
        .unwrap();
    format!("zesquad_user={id}")
}

#[tokio::test]
async fn squad_links_and_webhook_tokens_stay_out_of_the_logs() {
    let log = Log::default();
    let writer = log.clone();
    tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .init();
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("zesquad.db");
    let url = Url::parse("http://127.0.0.1:1").unwrap();
    let running = zesquad::start(
        Settings {
            listen: SocketAddr::from(([127, 0, 0, 1], 0)),
            database: database.clone(),
            refresh: Duration::from_hours(1),
            default_region: Region::Eu,
            armory: None,
            password: None,
            auctions: false,
            login: Some(login::Config {
                client_id: "test-id".into(),
                client_secret: "test-secret".into(),
                oauth_url: url.clone(),
                token_url: url.clone(),
                public_url: url,
            }),
            archive: None,
            discord: discord_down(),
            limits: zesquad::limits::Limits::default(),
            trust_proxy: zesquad::limits::TrustProxy::None,
            card_icons: false,
        },
        std::future::pending(),
    )
    .await
    .unwrap();
    let http = reqwest::Client::builder()
        .redirect(Policy::none())
        .build()
        .unwrap();
    let post = async |cookie: &str, path: &str, form: &[(&str, &str)]| {
        http.post(format!("http://{}{path}", running.addr))
            .header(header::COOKIE, cookie)
            .form(form)
            .send()
            .await
            .unwrap()
            .status()
    };
    let db = db::open(&database, Region::Eu).await.unwrap();
    let owner = log_in(&db, "1", "Testhero#1234").await;
    let friend = log_in(&db, "2", "Friendly#5678").await;

    // A squad from before accounts goes to the first to open it, a friend joins, Discord
    // can't be reached, and it's deleted.
    let name = SquadName::new("Raiders").unwrap();
    let id = db::create_squad(&db, &name, Region::Eu, None)
        .await
        .unwrap();
    let r = http
        .get(format!("http://{}/s/{id}", running.addr))
        .header(header::COOKIE, &owner)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let invite = db::squad(&db, &id).await.unwrap().unwrap().invite_token;
    let invite = invite.unwrap();
    assert_eq!(
        post(&friend, &format!("/join/{invite}"), &[]).await,
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        post(
            &owner,
            &format!("/s/{id}/discord"),
            &[("webhook", &webhook_url())]
        )
        .await,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        post(&owner, &format!("/s/{id}/delete"), &[]).await,
        StatusCode::SEE_OTHER
    );

    let log = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    for line in [
        "claimed a squad",
        "joined a squad",
        "posting to Discord webhook …5678",
        "squad deleted",
    ] {
        assert!(log.contains(line), "no {line:?} in {log}");
    }
    for secret in [id.as_str(), &invite, WEBHOOK_TOKEN] {
        assert!(!log.contains(secret), "{secret} in {log}");
    }
}

#[tokio::test]
async fn errors_from_discord_name_no_webhook_token() {
    let dir = tempfile::tempdir().unwrap();
    let db = db::open(&dir.path().join("zesquad.db"), Region::Eu)
        .await
        .unwrap();
    let discord = discord::Discord::new(discord_down(), db).unwrap();
    let hook = Webhook::parse(&webhook_url()).unwrap();
    let message = hello("Raiders", None).into();
    let posting = discord.post(&hook, &message).await.unwrap_err();
    let editing = discord
        .edit_picture(&hook, "100000000000000001", &message.json(), Vec::new())
        .await
        .unwrap_err();
    for e in [posting, editing] {
        let e = format!("{e:#}");
        assert!(e.contains("webhook …5678"), "{e}");
        assert!(!e.contains(WEBHOOK_TOKEN), "{e}");
    }
}
