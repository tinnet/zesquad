//! Keeps guilds fresh whose pages people open. A tick looks for due ones every minute;
//! [`look_up_soon`] doesn't wait for it.

use laravel::config::Section;
use laravel::container::singleton;
use laravel::prelude::*;
use laravel::task;
use serde_json::Value;
use tokio::sync::Mutex;
use zesquad_core::guild::Endpoint;

use crate::config::services::BattleNet as Config;
use crate::models::Guild;
use crate::services::battlenet::{BattleNet, Lookup};

pub struct GuildSync {
    battlenet: Inject<BattleNet>,
    enabled: bool,
    /// How old a guild's data may get, in seconds.
    interval: i64,
    /// Held for a pass over what's due, so a guild isn't fetched twice at once.
    running: Mutex<()>,
}

#[singleton]
async fn guild_sync(
    config: Section<Config>,
    battlenet: Inject<BattleNet>,
) -> laravel::Result<GuildSync> {
    Ok(GuildSync {
        battlenet,
        enabled: config.is_enabled(),
        interval: config.refresh.as_secs().try_into().unwrap_or(i64::MAX),
        running: Mutex::new(()),
    })
}

/// The tick.
pub async fn refresh_guilds(sync: Inject<GuildSync>) -> laravel::Result<()> {
    sync.run().await
}

/// Looks up a guild that was just opened for the first time, in the background.
pub fn look_up_soon() -> laravel::Result<()> {
    task::background(async { laravel::resolve::<GuildSync>().await?.run().await }).map(drop)
}

impl GuildSync {
    /// Fetches every guild that's due and was viewed lately. Fails only on database errors;
    /// Battle.net's are stored per guild instead.
    async fn run(&self) -> laravel::Result<()> {
        if !self.enabled {
            return Ok(());
        }

        let _pass = self.running.lock().await;
        let guilds = Guild::query()
            .filter(Guild::is_followed())
            .oldest(Guild::fetched_at)
            .get()
            .await?;
        for mut guild in guilds.into_iter().filter(|g| g.is_due(self.interval)) {
            self.refresh(&mut guild).await?;
            // Stays far below Battle.net's 100 requests per second.
            task::sleep(100.milliseconds()).await;
        }

        Ok(())
    }

    #[tracing::instrument(name = "guild refresh", skip_all, fields(region = %*guild.region))]
    async fn refresh(&self, guild: &mut Guild) -> laravel::Result<()> {
        match self.fetch(guild).await {
            Ok(Some(documents)) => guild.found(documents).await,
            Ok(None) => guild.not_found().await,
            Err(error) => {
                tracing::warn!(guild = %*guild.slug, %error, "guild fetch failed");

                guild.failed(&error).await
            }
        }
    }

    /// The guild document decides whether the guild exists; a 404 on the roster leaves it out.
    async fn fetch(&self, guild: &Guild) -> laravel::Result<Option<Vec<(Endpoint, Value)>>> {
        let mut documents = Vec::new();
        for endpoint in Endpoint::ALL {
            match self
                .battlenet
                .guild(*guild.region, &guild.slug, endpoint)
                .await?
            {
                Lookup::Found(document) => documents.push((endpoint, document)),
                Lookup::NotFound if endpoint == Endpoint::Guild => return Ok(None),
                Lookup::NotFound => {}
            }
        }

        Ok(Some(documents))
    }
}
