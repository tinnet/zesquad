//! The app as tests want it set up, and what they do to it over and over.

use laravel::foundation::ApplicationBuilder;
use laravel::task;
use zesquad::models::User;

use super::*;

/// Where the app says it lives.
pub const PUBLIC_URL: &str = "https://zesquad.test";

pub const PASSWORD: &str = "correct horse";

/// Looks characters and guilds up on the Armory: hold [`Services::fake`] while it does.
pub fn with_armory() -> Application {
    configure_with_armory().create()
}

/// With logging in through Battle.net.
pub fn with_login() -> Application {
    configure_with_login().create()
}

/// With a shared password in front.
pub fn with_password() -> Application {
    zesquad::testing::configure()
        .with_env("SITE_PASSWORD", PASSWORD)
        .create()
}

pub fn with_password_and_login() -> Application {
    configure_with_login()
        .with_env("SITE_PASSWORD", PASSWORD)
        .create()
}

/// Follows auction houses and archives their dumps in a bucket, on `follow-auctions` ticks.
pub fn with_auctions() -> Application {
    configure_with_armory()
        .with_envs([
            ("AUCTIONS_ENABLED", "true"),
            ("AUCTIONS_ARCHIVE", "true"),
            ("AWS_BUCKET", "bucket"),
        ])
        .create()
}

pub fn configure_with_armory() -> ApplicationBuilder {
    zesquad::testing::configure().with_envs([
        ("BATTLENET_CLIENT_ID", CLIENT_ID),
        ("BATTLENET_CLIENT_SECRET", CLIENT_SECRET),
    ])
}

pub fn configure_with_login() -> ApplicationBuilder {
    configure_with_armory().with_env("BATTLENET_LOGIN", "true")
}

/// Waits until nothing runs in the background any more: lookups, Discord messages.
///
/// The framework only waits for `task::background` when it shuts down. Each test has a runtime
/// of its own, though, so the tasks alive on it are the app's, and they run while this yields.
pub async fn background_work() {
    let runtime = tokio::runtime::Handle::current().metrics();
    let done = async {
        while runtime.num_alive_tasks() > 0 {
            tokio::task::yield_now().await;
        }
    };

    task::timeout(30.seconds(), done)
        .await
        .expect("background work finishes");
}

/// Requests tests make over and over.
pub trait SquadRequests: MakesHttpRequests {
    /// The app's clock moves on.
    fn a_second_later(&self);

    /// A page that's there.
    async fn page(&self, path: &str) -> String {
        self.get(path).await.assert_ok().text()
    }

    /// A page that shows `text` once nothing runs in the background any more, neither from
    /// before nor because someone opened the page.
    async fn page_after_work(&self, path: &str, text: &str) -> String {
        self.get(path).await;
        background_work().await;

        self.get(path)
            .await
            .assert_ok()
            .assert_see_html(text)
            .text()
    }

    /// Posts like htmx does, which gets the part of the page to swap in.
    fn htmx(&self, path: &str) -> TestRequest {
        self.post(path).header("hx-request", "true")
    }

    /// Starts a squad and returns its path, `/s/<id>`.
    async fn squad(&self, name: &str) -> String {
        self.squad_by(None, name).await
    }

    /// Starts a squad as `user`.
    async fn squad_by(&self, user: Option<&User>, name: &str) -> String {
        self.post("/squads")
            .form([("name", name)])
            .by(user)
            .await
            .location()
    }

    fn add(&self, squad: &str, character: &str, tags: &str) -> TestRequest {
        self.post(format!("{squad}/characters"))
            .form([("character", character), ("tags", tags)])
    }

    /// Asks for new Armory data and waits for it, and for anything posted about it. A second
    /// passes first: pages tell one fetch from the next by its second.
    async fn refresh(&self, squad: &str, member: &str) {
        self.a_second_later();
        self.post(format!("{squad}/characters/{member}/refresh"))
            .await
            .assert_redirect();
        background_work().await;
    }

    /// Sets the squad's Discord channel up.
    async fn connect_discord(&self, squad: &str) {
        self.post(format!("{squad}/discord"))
            .form([("webhook", webhook_url())])
            .await
            .assert_redirect();
        background_work().await;
    }

    /// A card's PNG, checked to be one kept for good.
    async fn card(&self, path: &str) -> Vec<u8> {
        let response = self.get(path).await;
        response
            .assert_ok()
            .assert_header("content-type", "image/png")
            .assert_header("cache-control", "public, max-age=31536000, immutable")
            // Caches keep it for everyone, so it mustn't carry anyone's session.
            .assert_header_missing("set-cookie");
        let png = response.bytes().to_vec();
        assert!(png.starts_with(b"\x89PNG"), "{path}");

        png
    }
}

impl SquadRequests for Application {
    fn a_second_later(&self) {
        self.travel(1.second());
    }
}

pub trait SentBy {
    /// As `user`, or as somebody who isn't logged in.
    fn by(self, user: Option<&User>) -> Self;
}

impl SentBy for TestRequest {
    fn by(self, user: Option<&User>) -> Self {
        match user {
            Some(user) => self.acting_as(user),
            None => self,
        }
    }
}

pub trait RedirectTarget {
    /// The path or URL a redirect leads to.
    fn location(&self) -> String;
}

impl RedirectTarget for TestResponse {
    #[track_caller]
    fn location(&self) -> String {
        self.assert_found().header("location").unwrap().to_owned()
    }
}
