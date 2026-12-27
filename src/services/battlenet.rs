//! Battle.net's API, in any region: characters and guilds in WoW: Forever's realmless form,
//! items, and auction house dumps. See `docs/battlenet-api.md`.

use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use laravel::cache;
use laravel::config::Section;
use laravel::container::singleton;
use laravel::http::StatusCode;
use laravel::http::client::{self, PendingRequest, Response};
use laravel::prelude::*;
use laravel::task;
use laravel::time::ExactDuration;
use serde::Deserialize;
use serde_json::Value;
use thiserror::Error;
use zesquad_core::Region;
use zesquad_core::armory::Endpoint;
use zesquad_core::auctions::RULESET;
use zesquad_core::guild::{self, Slug};
use zesquad_core::items::Source;
use zesquad_core::retry;

use crate::config::services::BattleNet as Config;

/// Cache keys of the app token, and of the pause Battle.net asked for with a 429.
const TOKEN: &str = "battlenet.token";
const PAUSED_UNTIL: &str = "battlenet.paused_until";

/// 50 requests a second at most: jobs run side by side, and Battle.net allows 100.
const GAP: Duration = Duration::from_millis(20);

/// One slow lookup holds up the ones after it.
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(20);
/// An auction dump is 20-30 MB of JSON (2-3 MB gzipped).
const DUMP_TIMEOUT: Duration = Duration::from_secs(120);

/// Asks Battle.net as the app, with a token from its client credentials.
pub struct BattleNet {
    config: Config,
    /// When the next request may start.
    next: Mutex<Instant>,
}

#[singleton]
async fn battlenet(config: Section<Config>) -> laravel::Result<BattleNet> {
    Ok(BattleNet {
        config: Config::clone(&config),
        next: Mutex::new(Instant::now()),
    })
}

/// What a lookup found.
pub enum Lookup {
    Found(Value),
    NotFound,
}

/// An auction dump, or that it hasn't changed since the time asked about.
pub enum Dump {
    Changed {
        body: String,
        /// Battle.net's `Last-Modified`, to send back as `If-Modified-Since` next time.
        last_modified: Option<String>,
    },
    NotModified,
}

/// Battle.net answered 429 Too Many Requests. Its quota is per API client, so every request is
/// held back for as long as its `Retry-After` asked, not only the one that was refused.
#[derive(Debug, Error)]
#[error("Battle.net asked us to slow down (429); waiting {wait}s")]
pub struct RateLimited {
    pub wait: i64,
}

#[derive(Deserialize)]
struct Token {
    access_token: String,
    expires_in: u64,
}

impl BattleNet {
    /// Looks up one endpoint of a character by its key (`name-surname`) in its region.
    pub async fn character(
        &self,
        region: Region,
        key: &str,
        endpoint: Endpoint,
    ) -> laravel::Result<Lookup> {
        let path = under("/profile/wow/character/{key}", endpoint.path());

        self.lookup(region, &path, key, &region.profile_namespace())
            .await
    }

    /// Looks up one document of a guild by its slug in its region.
    pub async fn guild(
        &self,
        region: Region,
        slug: &Slug,
        endpoint: guild::Endpoint,
    ) -> laravel::Result<Lookup> {
        let path = under("/data/wow/guild/{key}", endpoint.path());

        self.lookup(region, &path, slug.as_str(), &region.profile_namespace())
            .await
    }

    /// Looks up an item in one source's static item data.
    pub async fn item(&self, region: Region, id: u32, source: Source) -> laravel::Result<Lookup> {
        let namespace = source.namespace(region);

        self.lookup(region, "/data/wow/item/{key}", &id.to_string(), &namespace)
            .await
    }

    /// Looks up an item's media (its icon) in Forever's static data.
    pub async fn item_media(&self, region: Region, id: u32) -> laravel::Result<Lookup> {
        let namespace = Source::Forever.namespace(region);

        self.lookup(
            region,
            "/data/wow/media/item/{key}",
            &id.to_string(),
            &namespace,
        )
        .await
    }

    /// A house's auctions as JSON: its items, or with `commodities` its stackables. With
    /// `if_modified_since` (a `Last-Modified` from before), a dump that hasn't changed since
    /// isn't sent again.
    pub async fn auctions(
        &self,
        region: Region,
        house: u32,
        commodities: bool,
        if_modified_since: Option<&str>,
    ) -> laravel::Result<Dump> {
        let commodities = if commodities { "/commodities" } else { "" };
        let path = format!("/data/wow/ruleset/{RULESET}/auctions/{house}{commodities}");
        let namespace = region.dynamic_namespace();
        let request = |request: PendingRequest| {
            let request = request.timeout(DUMP_TIMEOUT);

            match if_modified_since {
                Some(since) => request.header("if-modified-since", since),
                None => request,
            }
        };
        let response = self.get(region, &path, &namespace, request).await?;

        match response.status() {
            StatusCode::OK => Ok(Dump::Changed {
                last_modified: response.header("last-modified").map(str::to_owned),
                body: response.text().into_owned(),
            }),
            StatusCode::NOT_MODIFIED if if_modified_since.is_some() => Ok(Dump::NotModified),
            status => Err(laravel::Error::msg(format!(
                "Battle.net answered {status} for auction house {house}"
            ))),
        }
    }

    /// GETs any API path and returns the response, for exploring the API.
    pub async fn raw(
        &self,
        region: Region,
        path: &str,
        namespace: &str,
    ) -> laravel::Result<Response> {
        // Always a path, never another host that would get the token.
        let path = format!("/{}", path.trim_start_matches('/'));

        self.get(region, &path, namespace, |request| {
            request.timeout(DUMP_TIMEOUT)
        })
        .await
    }

    /// The JSON document at `path`, with `key` for its `{key}`: found, or a 404.
    async fn lookup(
        &self,
        region: Region,
        path: &str,
        key: &str,
        namespace: &str,
    ) -> laravel::Result<Lookup> {
        let request = |request: PendingRequest| {
            request
                .url_parameters([("key", key)])
                .timeout(LOOKUP_TIMEOUT)
        };
        let response = self.get(region, path, namespace, request).await?;

        match response.status() {
            StatusCode::OK => Ok(Lookup::Found(response.json()?)),
            StatusCode::NOT_FOUND => Ok(Lookup::NotFound),
            status => Err(laravel::Error::msg(format!(
                "Battle.net answered {status} for {}",
                path.rsplit('/')
                    .next()
                    .unwrap_or_default()
                    .replace("{key}", key)
            ))),
        }
    }

    /// One retry with a fresh token on 401, in case Battle.net revoked the cached one early.
    async fn get(
        &self,
        region: Region,
        path: &str,
        namespace: &str,
        with: impl Fn(PendingRequest) -> PendingRequest,
    ) -> laravel::Result<Response> {
        let host = match &self.config.api_url {
            Some(url) => url.clone(),
            None => format!("https://{region}.api.blizzard.com"),
        };
        for _ in 0..2 {
            check_paused().await?;

            let request = client::base_url(&host)
                .query([("namespace", namespace), ("locale", region.locale())])
                .token(self.token().await?);
            self.take_turn().await;

            let response = with(request).get(path).await?;
            match response.status() {
                StatusCode::TOO_MANY_REQUESTS => return Err(pause(&response).await?.into()),
                StatusCode::UNAUTHORIZED => {
                    token_store()?.forget(TOKEN).await?;
                }
                _ => return Ok(response),
            }
        }

        Err(laravel::Error::msg(
            "Battle.net rejected a fresh token (401); check BATTLENET_CLIENT_ID and _SECRET",
        ))
    }

    /// Lets requests start [`GAP`] apart, whichever job sends them.
    async fn take_turn(&self) {
        let turn = {
            let mut next = self.next.lock().unwrap_or_else(PoisonError::into_inner);
            let turn = Instant::now().max(*next);
            *next = turn + GAP;
            turn
        };

        task::sleep(turn.saturating_duration_since(Instant::now())).await;
    }

    /// The app token, cached until shortly before it expires.
    async fn token(&self) -> laravel::Result<String> {
        if let Some(token) = token_store()?.get::<String>(TOKEN).await? {
            return Ok(token);
        }

        let (id, secret) = self.config.credentials().ok_or_else(|| {
            laravel::Error::msg("set BATTLENET_CLIENT_ID and BATTLENET_CLIENT_SECRET")
        })?;
        let token: Token = client::post(format!("{}/token", self.config.oauth_url))
            .basic_auth(id, secret)
            .form([("grant_type", "client_credentials")])
            .ensure_successful()
            .await
            .context("Battle.net refused the client credentials")?
            .json()?;

        token_store()?
            .put(TOKEN, &token.access_token, use_for(token.expires_in))
            .await?;

        Ok(token.access_token)
    }
}

/// How long a token that expires in `secs` is used: until five minutes before it expires, or
/// halfway for a short-lived one, so it's always reused at least for a while.
fn use_for(secs: u64) -> ExactDuration {
    Duration::from_secs(secs - (secs / 2).min(300)).into()
}

/// Where the app token is kept: only in memory, as a new one is had for the asking.
fn token_store() -> laravel::Result<cache::Repository> {
    cache::store("memory")
}

/// `path` with an endpoint's segments behind it.
fn under(path: &str, endpoint: &[&str]) -> String {
    endpoint
        .iter()
        .fold(path.to_owned(), |path, segment| path + "/" + segment)
}

/// Fails with [`RateLimited`] while a 429's `Retry-After` hasn't passed.
async fn check_paused() -> laravel::Result<()> {
    let until = cache::get::<i64>(PAUSED_UNTIL).await?.unwrap_or_default();
    let wait = until - laravel::now().timestamp().as_second();

    if wait > 0 {
        return Err(RateLimited { wait }.into());
    }

    Ok(())
}

/// Holds requests back for as long as a 429's `Retry-After` asks.
async fn pause(response: &Response) -> laravel::Result<RateLimited> {
    let wait = retry::retry_after(response.header("retry-after"), SystemTime::now());
    let secs = i64::try_from(wait.as_secs()).unwrap_or(i64::MAX).max(1);
    let until = laravel::now().timestamp().as_second().saturating_add(secs);
    let paused = cache::get::<i64>(PAUSED_UNTIL).await?.unwrap_or_default();

    // A request answered late mustn't shorten a longer pause.
    if until > paused {
        cache::put(PAUSED_UNTIL, until, ExactDuration::from(wait)).await?;
    }
    tracing::warn!(
        wait_secs = secs,
        "Battle.net answered 429; holding requests back"
    );

    Ok(RateLimited { wait: secs })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_renewed_before_they_expire_but_always_reused() {
        let secs = |s| ExactDuration::from(Duration::from_secs(s));
        assert_eq!(use_for(86_399), secs(86_099), "five minutes early");
        assert_eq!(use_for(600), secs(300));
        assert_eq!(use_for(300), secs(150), "short-lived: half its life");
        assert_eq!(use_for(0), secs(0));
    }
}
