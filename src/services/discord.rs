//! Posts a squad's news to its Discord channel. Failures are reported and dropped: a missed
//! message isn't worth retrying, and a squad page never waits for Discord except when someone
//! sets a webhook up and wants to know it works.

use std::time::UNIX_EPOCH;

use laravel::config::Section;
use laravel::container::singleton;
use laravel::http::StatusCode;
use laravel::http::client::{self, Attachment, PendingRequest};
use laravel::prelude::*;
use laravel::stream::TryStreamExt;
use laravel::task;
use serde_json::{Value, json};
use zesquad_core::discord::{self as news, Message, Webhook};
use zesquad_core::render;

use crate::config::services::Discord as Config;
use crate::links;
use crate::models::{ArmoryCharacter, StaleCard};

#[derive(Clone)]
pub struct Discord {
    config: Config,
    /// Where zesquad is reached, for links in messages.
    public_url: String,
}

#[singleton]
async fn discord(config: Section<Config>) -> laravel::Result<Discord> {
    Ok(Discord {
        config: Config::clone(&config),
        public_url: laravel::config::config()
            .app
            .url
            .trim_end_matches('/')
            .to_owned(),
    })
}

/// A character's render, cropped.
pub struct Render {
    pub png: Vec<u8>,
    /// Blizzard's Last-Modified header, to send back as If-Modified-Since.
    pub last_modified: Option<String>,
    /// When Blizzard drew it (Unix seconds), from that header.
    pub drawn_at: Option<i64>,
}

impl Discord {
    /// The squad's page, for linking to from a message.
    pub fn squad_link(&self, squad_id: &str) -> String {
        format!("{}{}", self.public_url, links::squad(squad_id))
    }

    /// A squad's character's page, for linking a card's title to.
    pub fn character_link(&self, squad_id: &str, page_id: &str) -> String {
        format!("{}{}", self.public_url, links::character(squad_id, page_id))
    }

    /// Posts a message and waits for Discord to take it. Gives back the message's id.
    pub async fn post(&self, hook: &Webhook, message: &Message) -> laravel::Result<Option<String>> {
        let path = hook.path();
        let sep = if path.contains('?') { '&' } else { '?' };
        let mut body = message.json();
        body["username"] = "zesquad".into();

        let request = client::post(format!("{}{path}{sep}wait=true", self.config.api_url));
        let response = with_body(request, body, message.picture.clone())
            .await
            .with_context(|| format!("posting to Discord {hook}"))?;
        let posted: Value = response.json().unwrap_or_default();

        Ok(posted["id"].as_str().map(str::to_owned))
    }

    /// Edits a card posted earlier to show a new picture in its corner.
    pub async fn edit_picture(&self, card: &StaleCard, png: Vec<u8>) -> laravel::Result<()> {
        let path = card
            .webhook
            .message_path(&card.message_id)
            .ok_or_else(|| laravel::Error::msg("a Discord message id that isn't one"))?;
        let request = client::patch(format!("{}{path}", self.config.api_url));

        with_body(request, news::with_new_picture(&card.body), Some(png))
            .await
            .with_context(|| format!("editing a message of Discord {}", card.webhook))
            .map(drop)
    }

    /// Posts in the background. With `behind`, the card shows a render of that character that's
    /// behind, so it's remembered to edit when the new one comes (see `stale_cards`).
    pub fn send(
        &self,
        webhook: Webhook,
        message: Message,
        behind: Option<ArmoryCharacter>,
    ) -> laravel::Result<()> {
        let discord = self.clone();

        task::background(async move {
            let posted = discord.post(&webhook, &message).await?;
            if let (Some(message_id), Some(character)) = (posted, behind) {
                let body = message.json();
                let card = StaleCard {
                    webhook,
                    message_id,
                    body,
                };
                character.remember_stale_card(&card).await?;
            }

            Ok(())
        })
        .map(drop)
    }

    /// A character's render (`profile.render_url`) cropped to the character, for the corner of
    /// a card, with when Blizzard drew it. `since` is the render's Last-Modified from last time:
    /// an unchanged render isn't downloaded again. Nothing when there's no render, it isn't on
    /// Blizzard's render host, it's unchanged, or it can't be fetched or cropped.
    pub async fn render(&self, url: Option<&str>, since: Option<&str>) -> Option<Render> {
        let url = format!("{}{}", self.config.render_url, render::path(url?)?);
        let (png, last_modified) = match download(url, since).await {
            Ok(got) => got?,
            Err(error) => {
                tracing::info!(%error, "fetching a character's render");
                return None;
            }
        };
        let png = task::spawn_blocking(move || render::crop(&png))
            .await
            .ok()??;
        let drawn_at = last_modified
            .as_deref()
            .and_then(|at| httpdate::parse_http_date(at).ok())
            .and_then(|at| at.duration_since(UNIX_EPOCH).ok())
            .and_then(|at| i64::try_from(at.as_secs()).ok());

        Some(Render {
            png,
            last_modified,
            drawn_at,
        })
    }
}

/// The body and Last-Modified header, or nothing when it's unchanged since `since`.
async fn download(
    url: String,
    since: Option<&str>,
) -> laravel::Result<Option<(Vec<u8>, Option<String>)>> {
    let mut request = client::get(url).timeout(10.seconds());
    if let Some(since) = since {
        request = request.header("if-modified-since", since);
    }
    let response = request.stream().await?;
    match response.status() {
        StatusCode::OK => {}
        StatusCode::NOT_MODIFIED => return Ok(None),
        status => {
            return Err(laravel::Error::msg(format!(
                "the render host said {status}"
            )));
        }
    }

    let last_modified = response.header("last-modified").map(str::to_owned);
    let mut chunks = response.chunks();
    let mut body = Vec::new();
    while let Some(chunk) = chunks.try_next().await? {
        body.extend_from_slice(&chunk);
        if body.len() > render::MAX_BYTES {
            return Err(laravel::Error::msg("the render is too big"));
        }
    }

    Ok(Some((body, last_modified)))
}

/// A request with a message's JSON, and a picture as a file beside it. Mentions are off: no
/// @everyone, @here, role or user pings, whatever a name says. The URL is a secret.
fn with_body(request: PendingRequest, mut body: Value, picture: Option<Vec<u8>>) -> PendingRequest {
    body["allowed_mentions"] = json!({ "parse": [] });
    let request = request
        .timeout(10.seconds())
        .redact_url()
        .ensure_successful();

    match picture {
        None => request.json(&body),
        Some(png) => request
            .form([("payload_json", body.to_string())])
            .attach("files[0]", Attachment::from_data(png, news::PICTURE)),
    }
}
