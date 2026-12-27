//! The real app on a random port with a temporary database, driven over HTTP the way a browser
//! (or htmx) would.

use laravel::testing::prelude::*;
use zesquad::services::archive::Archive;
use zesquad::services::auctions::AuctionFollower;

use super::*;

/// How a test wants the app set up.
pub struct Settings {
    pub armory: bool,
    pub password: Option<String>,
    pub auctions: bool,
    pub login: bool,
    /// The proxies whose word on a client's address is believed.
    pub trusted_proxies: &'static str,
    /// Allowed per client: logins and changes a minute, new squads and new guilds an hour.
    pub limits: Option<[u32; 4]>,
}

impl Settings {
    /// As the environment variables that would set the app up like this, with `fake_url` playing
    /// Battle.net, Discord and the bucket.
    fn env(&self, fake_url: &str, dir: &std::path::Path) -> Vec<(&'static str, String)> {
        let mut env = vec![
            ("APP_URL", PUBLIC_URL.to_owned()),
            ("DATABASE_URL", database_url(&dir.join("zesquad.db"))),
            ("DISCORD_API_URL", fake_url.to_owned()),
            ("RENDER_URL", fake_url.to_owned()),
            ("SITE_CARD_ICONS", "false".to_owned()),
            ("TRUSTED_PROXIES", self.trusted_proxies.to_owned()),
        ];
        // A developer's .env mustn't switch on what a test leaves out.
        for off in [
            "SITE_PASSWORD",
            "BATTLENET_CLIENT_ID",
            "BATTLENET_CLIENT_SECRET",
        ] {
            env.push((off, String::new()));
        }
        if self.armory {
            env.extend([
                ("BATTLENET_CLIENT_ID", CLIENT_ID.to_owned()),
                ("BATTLENET_CLIENT_SECRET", CLIENT_SECRET.to_owned()),
                ("BATTLENET_API_URL", fake_url.to_owned()),
                ("BATTLENET_OAUTH_URL", fake_url.to_owned()),
                ("BATTLENET_LOGIN", self.login.to_string()),
            ]);
        }
        if let Some(password) = &self.password {
            env.push(("SITE_PASSWORD", password.clone()));
        }
        if self.auctions {
            env.extend([
                ("AUCTIONS_ENABLED", "true".to_owned()),
                ("AUCTIONS_ARCHIVE", "true".to_owned()),
                (
                    "AUCTIONS_ARCHIVE_DIR",
                    dir.join("archive").display().to_string(),
                ),
                ("AWS_BUCKET", "bucket".to_owned()),
                ("AWS_PREFIX", "zesquad".to_owned()),
                ("AWS_ENDPOINT", fake_url.to_owned()),
                ("AWS_USE_PATH_STYLE_ENDPOINT", "true".to_owned()),
                ("AWS_DEFAULT_REGION", "auto".to_owned()),
                ("AWS_ACCESS_KEY_ID", ARCHIVE_KEY_ID.to_owned()),
                ("AWS_SECRET_ACCESS_KEY", "test-archive-secret".to_owned()),
            ]);
        }
        if let Some([logins, squads, changes, guilds]) = self.limits {
            env.extend([
                ("LIMIT_LOGINS_PER_MINUTE", logins.to_string()),
                ("LIMIT_NEW_SQUADS_PER_HOUR", squads.to_string()),
                ("LIMIT_CHANGES_PER_MINUTE", changes.to_string()),
                ("LIMIT_NEW_GUILDS_PER_HOUR", guilds.to_string()),
            ]);
        }
        env
    }
}

fn database_url(path: &std::path::Path) -> String {
    format!(
        "sqlite://{}?mode=rwc&journal_mode=wal&synchronous=normal&busy_timeout=5000",
        path.display()
    )
}

pub struct App {
    pub base: String,
    pub http: reqwest::Client,
    pub fake: Fake,
    pub dir: TempDir,
    /// The same app next to the served one, to call its code: `app.laravel.scope(..)`.
    pub laravel: laravel::Application,
    env: Vec<(&'static str, String)>,
}

pub async fn app(with_armory: bool) -> App {
    app_with(with_armory, None).await
}

pub async fn app_with(with_armory: bool, password: Option<&str>) -> App {
    app_with_auctions(with_armory, password, false).await
}

pub async fn app_with_auctions(with_armory: bool, password: Option<&str>, auctions: bool) -> App {
    app_full(with_armory, password, auctions, false).await
}

/// With logging in through the fake Battle.net.
pub async fn app_with_login(password: Option<&str>) -> App {
    app_full(true, password, false, true).await
}

pub async fn app_full(
    with_armory: bool,
    password: Option<&str>,
    auctions: bool,
    login: bool,
) -> App {
    app_tweaked(with_armory, password, auctions, login, |_| {}).await
}

impl App {
    pub async fn get(&self, path: &str) -> (StatusCode, String) {
        let r = self
            .http
            .get(format!("{}{path}", self.base))
            .send()
            .await
            .unwrap();
        (r.status(), r.text().await.unwrap())
    }

    pub async fn post(&self, path: &str, form: &[(&str, &str)]) -> reqwest::Response {
        self.http
            .post(format!("{}{path}", self.base))
            .form(form)
            .send()
            .await
            .unwrap()
    }

    /// Posts like htmx does and returns the swapped-in roster.
    pub async fn htmx(&self, path: &str, form: &[(&str, &str)]) -> (StatusCode, String) {
        let r = self
            .http
            .post(format!("{}{path}", self.base))
            .header("HX-Request", "true")
            .form(form)
            .send()
            .await
            .unwrap();
        (r.status(), r.text().await.unwrap())
    }

    /// Creates a squad and returns its path, `/s/<id>`.
    pub async fn squad(&self, name: &str) -> String {
        let r = self.post("/squads", &[("name", name)]).await;
        assert_eq!(r.status(), StatusCode::FOUND);
        r.headers()[header::LOCATION].to_str().unwrap().to_owned()
    }

    pub async fn add(&self, squad: &str, character: &str, tags: &str) -> reqwest::Response {
        self.post(
            &format!("{squad}/characters"),
            &[("character", character), ("tags", tags)],
        )
        .await
    }

    /// Polls the squad page until it contains `text` (the Armory sync runs in the background).
    pub async fn wait_for(&self, path: &str, text: &str) -> String {
        for _ in 0..100 {
            let (_, body) = self.get(path).await;
            if body.contains(text) {
                return body;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{path} never showed {text:?}");
    }
}

impl App {
    /// GETs `path` with `cookie`, returning the response.
    pub async fn get_with(&self, path: &str, cookie: &str) -> reqwest::Response {
        self.http
            .get(format!("{}{path}", self.base))
            .header(header::COOKIE, cookie)
            .send()
            .await
            .unwrap()
    }
}

impl App {
    /// Waits for the fake Discord to have `n` messages and returns their text.
    pub async fn discord_messages(&self, n: usize) -> Vec<String> {
        for _ in 0..100 {
            let messages = self.fake.discord_messages();
            if messages.len() >= n {
                return messages;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!(
            "Discord got {:?}, not {n} messages",
            self.fake.discord_messages()
        );
    }
}

impl App {
    /// Refreshes a character and waits until its lookups are done and anything they'd post
    /// would have been posted.
    pub async fn refresh_quietly(&self, squad: &str, member: &str) {
        let lookups = self.fake.lookups.load(Ordering::SeqCst);
        self.post(&format!("{squad}/characters/{member}/refresh"), &[])
            .await;
        for _ in 0..100 {
            if self.fake.lookups.load(Ordering::SeqCst) >= lookups + 5 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

impl App {
    /// POSTs `path` with `cookie` and no form.
    pub async fn post_with(&self, path: &str, cookie: &str) -> reqwest::Response {
        self.http
            .post(format!("{}{path}", self.base))
            .header(header::COOKIE, cookie)
            .send()
            .await
            .unwrap()
    }
}

impl App {
    /// A card's PNG, checked to be one kept for good.
    pub async fn card(&self, path: &str) -> Vec<u8> {
        let r = self
            .http
            .get(format!("{}{path}", self.base))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK, "{path}");
        assert_eq!(r.headers()[header::CONTENT_TYPE], "image/png");
        assert_eq!(
            r.headers()[header::CACHE_CONTROL],
            "public, max-age=31536000, immutable"
        );
        // Caches keep it for everyone, so it mustn't carry anyone's session.
        assert!(!r.headers().contains_key(header::SET_COOKIE), "{path}");
        let png = r.bytes().await.unwrap().to_vec();
        assert!(png.starts_with(b"\x89PNG"), "{path}");
        png
    }

    /// Where asking for `path` redirects to.
    pub async fn moved(&self, path: &str) -> String {
        let r = self
            .http
            .get(format!("{}{path}", self.base))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::FOUND, "{path}");
        r.headers()[header::LOCATION].to_str().unwrap().to_owned()
    }
}

impl App {
    /// The app's database, opened next to it.
    pub async fn db(&self) -> sqlx::SqlitePool {
        db::open(&self.dir.path().join("zesquad.db")).await
    }

    /// POSTs a form with `cookie`.
    pub async fn post_as(
        &self,
        cookie: &str,
        path: &str,
        form: &[(&str, &str)],
    ) -> reqwest::Response {
        self.http
            .post(format!("{}{path}", self.base))
            .header(header::COOKIE, cookie)
            .form(form)
            .send()
            .await
            .unwrap()
    }

    /// Posts like htmx does, with `cookie`.
    pub async fn htmx_as(
        &self,
        cookie: &str,
        path: &str,
        form: &[(&str, &str)],
    ) -> reqwest::Response {
        self.http
            .post(format!("{}{path}", self.base))
            .header(header::COOKIE, cookie)
            .header("HX-Request", "true")
            .form(form)
            .send()
            .await
            .unwrap()
    }

    /// GETs a page with `cookie`: its status and text.
    pub async fn page_as(&self, cookie: &str, path: &str) -> (StatusCode, String) {
        let r = self.get_with(path, cookie).await;
        (r.status(), r.text().await.unwrap())
    }

    /// Creates a squad as whoever `cookie` logs in, and returns its path.
    pub async fn squad_as(&self, cookie: &str, name: &str) -> String {
        let r = self.post_as(cookie, "/squads", &[("name", name)]).await;
        assert_eq!(r.status(), StatusCode::FOUND);
        r.headers()[header::LOCATION].to_str().unwrap().to_owned()
    }
}

/// `app_full`, with the settings changed by `tweak` before starting.
pub async fn app_tweaked(
    with_armory: bool,
    password: Option<&str>,
    auctions: bool,
    login: bool,
    tweak: impl FnOnce(&mut Settings),
) -> App {
    let dir = tempfile::tempdir().unwrap();
    let (fake_url, fake) = start_fake().await;
    let mut settings = Settings {
        armory: with_armory,
        password: password.map(str::to_owned),
        auctions,
        login,
        trusted_proxies: "*",
        limits: None,
    };
    tweak(&mut settings);
    let env = settings.env(&fake_url, dir.path());
    let configure = || zesquad::testing::configure().with_envs(env.clone());

    let laravel = configure().create();
    laravel.boot().await.unwrap();
    laravel.command("migrate").await.assert_successful();
    db::register(dir.path().join("zesquad.db"), laravel.clone());

    // Ticks run only in a served app, and `serve` doesn't say which port it got.
    let addr = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let server = configure().create();
    tokio::spawn(async move { server.serve(addr).await.unwrap() });
    while tokio::net::TcpStream::connect(addr).await.is_err() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }

    App {
        base: format!("http://{addr}"),
        http: reqwest::Client::builder()
            .redirect(Policy::none())
            // Every browser says so of a form on the site's own page.
            .default_headers(
                [(
                    "sec-fetch-site".parse().unwrap(),
                    "same-origin".parse().unwrap(),
                )]
                .into_iter()
                .collect(),
            )
            .build()
            .unwrap(),
        fake,
        dir,
        laravel,
        env,
    }
}

impl App {
    /// The app as after a restart, on the same database.
    pub fn restarted(&self) -> laravel::Application {
        zesquad::testing::configure()
            .with_envs(self.env.clone())
            .create()
    }
}

/// An app that isn't served, so nothing runs in the background: its parts are called one by one.
pub struct Idle {
    pub fake: Fake,
    pub dir: TempDir,
    pub laravel: laravel::Application,
}

impl Idle {
    pub async fn db(&self) -> sqlx::SqlitePool {
        db::open(&self.dir.path().join("zesquad.db")).await
    }
}

/// Follows auctions with the fake Battle.net and bucket, but only when told to.
pub async fn idle_app() -> Idle {
    let dir = tempfile::tempdir().unwrap();
    let (fake_url, fake) = start_fake().await;
    let settings = Settings {
        armory: true,
        password: None,
        auctions: true,
        login: false,
        trusted_proxies: "",
        limits: None,
    };
    let laravel = zesquad::testing::configure()
        .with_envs(settings.env(&fake_url, dir.path()))
        .create();
    laravel.boot().await.unwrap();
    laravel.command("migrate").await.assert_successful();
    db::register(dir.path().join("zesquad.db"), laravel.clone());

    Idle { fake, dir, laravel }
}

/// The app's following of the auction houses, a step at a time.
pub struct AuctionSync(pub laravel::Application);

impl AuctionSync {
    pub async fn update(
        &self,
        house: zesquad_core::auctions::House,
        now: i64,
    ) -> laravel::Result<()> {
        let follower = self.0.resolve::<AuctionFollower>().await;
        self.0
            .scope(async || follower.update(house, now).await)
            .await
    }

    pub async fn learn_items(&self) -> laravel::Result<()> {
        let follower = self.0.resolve::<AuctionFollower>().await;
        self.0.scope(async || follower.learn_items().await).await
    }

    pub async fn learn_icons(&self) -> laravel::Result<()> {
        let follower = self.0.resolve::<AuctionFollower>().await;
        self.0.scope(async || follower.learn_icons().await).await
    }

    /// Uploads the archived dumps that wait; how many there were.
    pub async fn upload(&self) -> laravel::Result<usize> {
        let archive = self.0.resolve::<Archive>().await;
        self.0.scope(async || archive.upload().await).await
    }
}
