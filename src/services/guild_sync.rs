//! Keeps guilds fresh whose pages people open. The scheduler queues the due ones every minute;
//! [`look_up_soon`] doesn't wait for it.

use laravel::config::Section;
use laravel::container::singleton;
use laravel::prelude::*;
use laravel::queue;
use serde_json::Value;
use zesquad_core::guild::Endpoint;

use crate::config::services::BattleNet as Config;
use crate::jobs::{HIGH, RefreshGuild};
use crate::models::Guild;
use crate::services::battlenet::{BattleNet, Lookup};

pub struct GuildSync {
    battlenet: Inject<BattleNet>,
}

#[singleton]
async fn guild_sync(battlenet: Inject<BattleNet>) -> laravel::Result<GuildSync> {
    Ok(GuildSync { battlenet })
}

/// Queues every guild that's due and was viewed lately.
pub async fn queue_due(config: Section<Config>) -> laravel::Result<()> {
    let guilds = Guild::query()
        .filter(Guild::is_followed())
        .oldest(Guild::fetched_at)
        .get()
        .await?;
    let interval = config.refresh_secs();
    let due = guilds.into_iter().filter(|guild| guild.is_due(interval));

    queue::bulk(due.map(|guild| RefreshGuild { guild }))
        .await
        .map(drop)
}

/// Looks up a guild that was just opened for the first time, ahead of the routine refreshes.
pub async fn look_up_soon(guild: Guild) -> laravel::Result<()> {
    RefreshGuild { guild }
        .dispatch()
        .on_queue(HIGH)
        .await
        .map(drop)
}

impl GuildSync {
    /// Fetches one guild and stores it. Fails only on database errors; Battle.net's are stored
    /// with the guild instead.
    #[tracing::instrument(name = "guild refresh", skip_all, fields(region = %*guild.region))]
    pub async fn refresh(&self, guild: &mut Guild) -> laravel::Result<()> {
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
