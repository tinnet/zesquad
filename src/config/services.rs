//! The services zesquad calls: Battle.net and Discord.

use std::num::NonZeroU32;

use laravel::config::{Env, Section};
use laravel::prelude::*;
use laravel::time::ExactDuration;

/// Battle.net's API and OAuth. Without an id and a secret, Armory lookups are off.
#[derive(Clone, Section)]
pub struct BattleNet {
    #[env("BATTLENET_CLIENT_ID")]
    pub client_id: Option<String>,

    #[env("BATTLENET_CLIENT_SECRET")]
    pub client_secret: Option<String>,

    /// Let people log in with Battle.net. `<APP_URL>/auth/callback` must be a redirect URL of
    /// the API client.
    #[env("BATTLENET_LOGIN", default = false)]
    pub login: bool,

    /// How old a character's or guild's data may get before it's fetched again.
    #[env(with = refresh_from_env, default = 60.minutes().into())]
    pub refresh: ExactDuration,

    /// One host for every region, instead of Battle.net's own; only tests set it.
    #[env("BATTLENET_API_URL")]
    pub api_url: Option<String>,

    /// Where `/token`, `/authorize` and `/userinfo` live; only tests change it.
    #[env("BATTLENET_OAUTH_URL", default = "https://oauth.battle.net")]
    pub oauth_url: String,
}

/// At least a minute: with none, everything would always be due.
fn refresh_from_env(env: &Env) -> Option<ExactDuration> {
    let minutes: NonZeroU32 = env.get("BATTLENET_REFRESH_MINUTES")?;

    Some(i64::from(minutes.get()).minutes().into())
}

impl BattleNet {
    /// The API client's id and secret, when both are set.
    pub fn credentials(&self) -> Option<(&str, &str)> {
        let id = self.client_id.as_deref().filter(|v| !v.is_empty())?;
        let secret = self.client_secret.as_deref().filter(|v| !v.is_empty())?;

        Some((id, secret))
    }

    /// How old a character's or guild's data may get, in seconds.
    pub fn refresh_secs(&self) -> i64 {
        self.refresh.as_secs().try_into().unwrap_or(i64::MAX)
    }

    /// Whether Armory lookups are on.
    pub fn is_enabled(&self) -> bool {
        self.credentials().is_some()
    }

    /// Whether people can log in.
    pub fn has_login(&self) -> bool {
        self.login && self.is_enabled()
    }
}

/// Discord's webhooks and the pictures posted to them; only tests change the hosts.
#[derive(Clone, Section)]
pub struct Discord {
    #[env("DISCORD_API_URL", default = "https://discord.com")]
    pub api_url: String,

    /// Blizzard's host for character renders and item icons.
    #[env("RENDER_URL", default = "https://render.worldofwarcraft.com")]
    pub render_url: String,
}
