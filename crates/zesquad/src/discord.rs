//! Posts a squad's news to its Discord channel. Failures are logged and dropped: a missed
//! message isn't worth retrying, and a squad page never waits for Discord except when someone
//! sets a webhook up and wants to know it works.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use reqwest::Url;
use zesquad_core::discord::{self as news, Message, Webhook};
use zesquad_core::render;

use sqlx::SqlitePool;
use tokio::sync::watch;
use tokio::task::{JoinError, JoinHandle};
use zesquad_core::Region;

use crate::db;
use crate::web::{character_path, squad_path};

/// The code in Discord's 404 when the webhook itself is gone. A deleted thread or message is a
/// 404 too, with another code (10003, 10008). See "JSON error codes" in Discord's API docs.
const UNKNOWN_WEBHOOK: u64 = 10_015;

/// Discord's API host.
pub const API_URL: &str = "https://discord.com";

pub struct Config {
    /// Discord's API host; only tests change it.
    pub api_url: Url,
    /// Where zesquad is reached, for links to squads in messages; `None` leaves them out.
    pub public_url: Option<Url>,
    /// Where Blizzard's character renders are downloaded from ([`render::HOST`]); only tests
    /// change it.
    pub render_url: Url,
}

pub struct Discord {
    /// News on its way out, which a stop waits for.
    pub outgoing: Outgoing,
    http: reqwest::Client,
    config: Config,
    /// To drop webhooks that were deleted in Discord.
    db: SqlitePool,
}

impl Discord {
    /// # Errors
    ///
    /// When the HTTP client can't be built.
    pub fn new(config: Config, db: SqlitePool) -> anyhow::Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .user_agent(concat!("zesquad/", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(Self {
            outgoing: Outgoing::default(),
            http,
            config,
            db,
        })
    }

    /// The squad's page, for linking to from a message.
    #[must_use]
    pub fn squad_link(&self, squad_id: &str) -> Option<String> {
        self.link(&squad_path(squad_id))
    }

    /// A squad's character's page, for linking a card's title to.
    #[must_use]
    pub fn character_link(&self, squad_id: &str, page_id: &str) -> Option<String> {
        self.link(&character_path(squad_id, page_id))
    }

    fn link(&self, path: &str) -> Option<String> {
        let base = self.config.public_url.as_ref()?;
        Some(format!("{}{path}", base.as_str().trim_end_matches('/')))
    }

    /// Posts a message and waits for Discord to take it. Gives back the message's id.
    ///
    /// # Errors
    ///
    /// When Discord can't be reached or refuses the message; a deleted webhook answers 404.
    pub async fn post(&self, hook: &Webhook, message: &Message) -> anyhow::Result<Option<String>> {
        let path = hook.path();
        let sep = if path.contains('?') { '&' } else { '?' };
        let url = self
            .config
            .api_url
            .join(&format!("{path}{sep}wait=true"))
            .context("webhook URL")?;
        let mut body = message.json();
        body["username"] = "zesquad".into();
        let request = with_body(self.http.post(url), body, message.picture.clone())?;
        let response = request
            .send()
            .await
            // reqwest's errors carry the URL, which here holds the webhook's token.
            .map_err(reqwest::Error::without_url)
            .with_context(|| format!("posting to Discord {hook}"))?;
        let response = self.accepted(hook, response).await?;
        let posted: serde_json::Value = response.json().await.unwrap_or_default();
        Ok(posted["id"].as_str().map(str::to_owned))
    }

    /// Edits a card posted earlier to show a new picture in its corner.
    ///
    /// # Errors
    ///
    /// When Discord can't be reached or refuses the edit; a deleted message answers 404.
    pub async fn edit_picture(
        &self,
        hook: &Webhook,
        message_id: &str,
        body: &serde_json::Value,
        png: Vec<u8>,
    ) -> anyhow::Result<()> {
        let path = hook.message_path(message_id).context("message id")?;
        let url = self.config.api_url.join(&path).context("webhook URL")?;
        let request = with_body(
            self.http.patch(url),
            news::with_new_picture(body),
            Some(png),
        )?;
        let response = request
            .send()
            .await
            .map_err(reqwest::Error::without_url)
            .with_context(|| format!("editing a message of Discord {hook}"))?;
        self.accepted(hook, response).await?;
        Ok(())
    }

    /// Discord's answer when it took the request, else an error. When the webhook was deleted in
    /// Discord, squads stop posting to it, and their pages say so.
    async fn accepted(
        &self,
        hook: &Webhook,
        response: reqwest::Response,
    ) -> anyhow::Result<reqwest::Response> {
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        let answer: serde_json::Value = response.json().await.unwrap_or_default();
        if status == reqwest::StatusCode::NOT_FOUND && answer["code"] == UNKNOWN_WEBHOOK {
            db::forget_webhook(&self.db, hook)
                .await
                .with_context(|| format!("dropping Discord {hook}, which was deleted"))?;
            anyhow::bail!("Discord {hook} was deleted; nothing is posted there any more");
        }
        anyhow::bail!("Discord {hook} answered {status}");
    }

    /// A character's render (`profile.render_url`) cropped to the character, for the corner of
    /// a card, with when Blizzard drew it. `since` is the render's Last-Modified from last time:
    /// an unchanged render isn't downloaded again. Nothing when there's no render, it isn't on
    /// Blizzard's render host, it's unchanged, or it can't be fetched or cropped.
    pub async fn render(&self, url: Option<&str>, since: Option<&str>) -> Option<Render> {
        let path = render::path(url?)?;
        let url = self.config.render_url.join(path).ok()?;
        let (png, last_modified) = match self.download(url, since).await {
            Ok(Some(got)) => got,
            Ok(None) => return None,
            Err(e) => {
                tracing::info!("character render: {e:#}");
                return None;
            }
        };
        let png = tokio::task::spawn_blocking(move || render::crop(&png))
            .await
            .ok()
            .flatten()?;
        let drawn_at = last_modified
            .as_deref()
            .and_then(|lm| httpdate::parse_http_date(lm).ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|d| i64::try_from(d.as_secs()).ok());
        Some(Render {
            png,
            last_modified,
            drawn_at,
        })
    }

    /// The body and Last-Modified header, or nothing when it's unchanged since `since`.
    async fn download(
        &self,
        url: Url,
        since: Option<&str>,
    ) -> anyhow::Result<Option<(Vec<u8>, Option<String>)>> {
        let mut request = self.http.get(url);
        if let Some(since) = since {
            request = request.header(reqwest::header::IF_MODIFIED_SINCE, since);
        }
        let response = request.send().await?;
        if response.status() == reqwest::StatusCode::NOT_MODIFIED {
            return Ok(None);
        }
        let mut response = response.error_for_status()?;
        let last_modified = response
            .headers()
            .get(reqwest::header::LAST_MODIFIED)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            body.extend_from_slice(&chunk);
            anyhow::ensure!(
                body.len() <= render::MAX_BYTES,
                "over {} bytes",
                render::MAX_BYTES
            );
        }
        Ok(Some((body, last_modified)))
    }

    /// Posts in the background, logging a failure. With `stale`, the card shows a render that's
    /// behind, so it's remembered to edit when the new one comes (see `stale_cards`).
    pub fn send(self: &Arc<Self>, hook: Webhook, message: Message, stale: Option<Stale>) {
        let discord = self.clone();
        self.outgoing.spawn(async move {
            match discord.post(&hook, &message).await {
                Err(e) => tracing::warn!("discord: {e:#}"),
                Ok(Some(id)) => {
                    if let Some(Stale { db, region, key }) = stale
                        && let Err(e) =
                            db::remember_stale_card(&db, region, &key, &hook, &id, &message.json())
                                .await
                    {
                        tracing::warn!("discord: {e:#}");
                    }
                }
                Ok(None) => {}
            }
        });
    }
}

/// Tasks that would lose a squad's news if they were cut off. Each holds a receiver while it
/// runs, so the channel is closed when none is left.
#[derive(Default)]
pub struct Outgoing(watch::Sender<()>);

impl Outgoing {
    /// Runs `work` in the background.
    fn spawn<T: Send + 'static>(
        &self,
        work: impl Future<Output = T> + Send + 'static,
    ) -> JoinHandle<T> {
        let open = self.0.subscribe();
        tokio::spawn(async move {
            let _open = open;
            work.await
        })
    }

    /// Runs `work` and waits for it. When the caller is aborted meanwhile, it still finishes; a
    /// panic in it is the caller's.
    pub async fn run<T: Send + 'static>(
        &self,
        work: impl Future<Output = T> + Send + 'static,
    ) -> T {
        match self.spawn(work).await.map_err(JoinError::try_into_panic) {
            Ok(done) => done,
            Err(Ok(panic)) => std::panic::resume_unwind(panic),
            // Nobody aborts it, so the whole program is ending.
            Err(Err(_)) => std::future::pending().await,
        }
    }

    /// Waits until everything started has ended, and what that started.
    pub async fn finished(&self) {
        self.0.closed().await;
    }
}

/// A character's render, cropped.
pub struct Render {
    pub png: Vec<u8>,
    /// Blizzard's Last-Modified header, to send back as If-Modified-Since.
    pub last_modified: Option<String>,
    /// When Blizzard drew it (Unix seconds), from that header.
    pub drawn_at: Option<i64>,
}

/// Where to remember a card posted with a render that's behind.
pub struct Stale {
    pub db: SqlitePool,
    pub region: Region,
    pub key: String,
}

/// A request with a message's JSON, and a picture as a file beside it. Mentions are off: no
/// @everyone, @here, role or user pings, whatever a name says.
fn with_body(
    request: reqwest::RequestBuilder,
    mut body: serde_json::Value,
    picture: Option<Vec<u8>>,
) -> anyhow::Result<reqwest::RequestBuilder> {
    body["allowed_mentions"] = serde_json::json!({ "parse": [] });
    Ok(match picture {
        None => request.json(&body),
        Some(png) => request.multipart(
            reqwest::multipart::Form::new()
                .text("payload_json", body.to_string())
                .part(
                    "files[0]",
                    reqwest::multipart::Part::bytes(png)
                        .file_name(news::PICTURE)
                        .mime_str("image/png")?,
                ),
        ),
    })
}
