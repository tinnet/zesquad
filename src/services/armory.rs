//! Keeps squads' characters fresh: looks them up on the Armory, keeps their renders and posts
//! their news. A tick looks for due ones every minute; [`look_up_soon`] doesn't wait for it.

use laravel::config::Section;
use laravel::container::singleton;
use laravel::prelude::*;
use laravel::task;
use serde_json::Value;
use tokio::sync::Mutex;
use zesquad_core::armory::{Documents, Endpoint, Profile};
use zesquad_core::discord::{self, News, Post};
use zesquad_core::refresh::Status;

use crate::config::services::BattleNet as Config;
use crate::models::{ArmoryCharacter, DiscordSquad, PendingJoin, RenderWait, UnixTime};
use crate::services::battlenet::{BattleNet, Lookup};
use crate::services::discord::Discord;

/// How long the sync keeps checking for a character's new render (see `render_waits`).
const RENDER_PATIENCE: i64 = 2 * 86_400;
/// How long a join waits for a first fetch that keeps failing before it's posted as text.
const JOIN_PATIENCE: i64 = 15 * 60;

pub struct ArmorySync {
    battlenet: Inject<BattleNet>,
    discord: Inject<Discord>,
    enabled: bool,
    /// How old a character's data may get, in seconds.
    interval: i64,
    /// Held for a pass over what's due, so a character isn't fetched twice at once.
    running: Mutex<()>,
}

#[singleton]
async fn armory_sync(
    config: Section<Config>,
    battlenet: Inject<BattleNet>,
    discord: Inject<Discord>,
) -> laravel::Result<ArmorySync> {
    Ok(ArmorySync {
        battlenet,
        discord,
        enabled: config.is_enabled(),
        interval: config.refresh.as_secs().try_into().unwrap_or(i64::MAX),
        running: Mutex::new(()),
    })
}

/// The tick.
pub async fn refresh_armory(sync: Inject<ArmorySync>) -> laravel::Result<()> {
    sync.run().await
}

/// Looks up what was just added or asked for, in the background.
pub fn look_up_soon() -> laravel::Result<()> {
    task::background(async { laravel::resolve::<ArmorySync>().await?.run().await }).map(drop)
}

impl ArmorySync {
    /// Fetches every character that's due, then posts the joins that waited for it. Fails only
    /// on database errors; Battle.net's are stored per character instead.
    async fn run(&self) -> laravel::Result<()> {
        if !self.enabled {
            return Ok(());
        }

        let _pass = self.running.lock().await;
        let refreshed = self.refresh_due().await;
        self.announce_joins().await?;

        refreshed
    }

    async fn refresh_due(&self) -> laravel::Result<()> {
        for character in ArmoryCharacter::due(UnixTime::now().0, self.interval).await? {
            self.refresh(&character).await?;
            // With ~6 requests each this stays far below Battle.net's 100 requests per second,
            // and a squad of 40 still refreshes in a few seconds.
            task::sleep(100.milliseconds()).await;
        }

        Ok(())
    }

    /// Fetches one character, stores it, keeps its render and announces its news.
    #[tracing::instrument(name = "armory refresh", skip_all, fields(region = %character.region))]
    async fn refresh(&self, character: &ArmoryCharacter) -> laravel::Result<()> {
        let before = character.load().await?.profile;
        let worn = character.worn_items().await?;
        let documents = match self.fetch(character).await {
            Ok(Some(documents)) => documents,
            Ok(None) => return character.not_found().await,
            Err(error) => {
                tracing::warn!(character = character.key, %error, "armory fetch failed");
                return character.failed(&error.to_string()).await;
            }
        };

        let mut parsed = Documents::default();
        for (endpoint, document) in &documents {
            parsed.set(*endpoint, document.clone());
        }
        let after = Profile::from_documents(&parsed);

        character.found(&documents).await?;
        self.keep_render(character, &before, &after).await?;
        if let Some(news) = discord::news(&before, &after, &worn) {
            self.announce(character, &news, &after).await?;
        }

        Ok(())
    }

    /// The summary decides whether the character exists; the other endpoints are extras, so a
    /// 404 on one of them is skipped rather than failing the character.
    async fn fetch(
        &self,
        character: &ArmoryCharacter,
    ) -> laravel::Result<Option<Vec<(Endpoint, Value)>>> {
        let ask = |endpoint| {
            self.battlenet
                .character(character.region, &character.key, endpoint)
        };
        let Lookup::Found(summary) = ask(Endpoint::Summary).await? else {
            return Ok(None);
        };

        let mut documents = Vec::new();
        for endpoint in Endpoint::ALL {
            if endpoint != Endpoint::Summary
                && Profile::wants(&summary, endpoint)
                && let Lookup::Found(document) = ask(endpoint).await?
            {
                documents.push((endpoint, document));
            }
        }
        documents.push((Endpoint::Summary, summary));

        Ok(Some(documents))
    }

    /// Fetches and keeps the character's render when its gear changed, none is kept yet, or
    /// it's still waiting for one. Blizzard redraws a render some time after logout, so one
    /// drawn before the login of the session that changed things is the old look: then the
    /// character waits (`render_waits`) and every refresh asks again, with If-Modified-Since,
    /// until a new one is drawn or [`RENDER_PATIENCE`] runs out. When it comes, the cards
    /// posted with the old look get the new one.
    async fn keep_render(
        &self,
        character: &ArmoryCharacter,
        before: &Profile,
        after: &Profile,
    ) -> laravel::Result<()> {
        let now = UnixTime::now().0;
        let has_one = !character.renders().await?.is_empty();
        let changed = before.gear != after.gear || !has_one;
        let waiting = character.render_wait().await?;
        let wait = match (changed, waiting) {
            (false, None) => return Ok(()),
            (false, Some(wait)) if now > wait.until => {
                return character.end_render_wait().await.map(drop);
            }
            (false, Some(wait)) => wait,
            // New gear: wanted is a render drawn since this session's login.
            (true, waiting) => RenderWait {
                since: after.last_login_ms.map_or(0, |ms| ms / 1000),
                until: now + RENDER_PATIENCE,
                last_modified: waiting.and_then(|wait| wait.last_modified),
            },
        };

        let render = self
            .discord
            .render(after.render_url.as_deref(), wait.last_modified.as_deref())
            .await;
        let Some(render) = render else {
            // Unchanged or not to be had: still waiting.
            return character.wait_for_render(&wait).await;
        };
        let fresh = render.drawn_at.is_none_or(|at| at >= wait.since);
        // An old look is only kept when there's nothing better to show.
        if fresh || !has_one {
            character.keep_render(after.level, &render.png).await?;
        }
        if !fresh {
            let wait = RenderWait {
                last_modified: render.last_modified,
                ..wait
            };
            return character.wait_for_render(&wait).await;
        }

        for card in character.end_render_wait().await? {
            if let Err(error) = self.discord.edit_picture(&card, render.png.clone()).await {
                tracing::info!(%error, "updating a card on Discord");
            }
        }

        Ok(())
    }

    /// Posts the characters that joined a squad, once their first fetch is done: a card when
    /// the Armory knows them, the line of text when it doesn't (or keeps failing).
    async fn announce_joins(&self) -> laravel::Result<()> {
        for mut join in PendingJoin::all().await? {
            let waited = UnixTime::now().0 - join.character.added_at.0;
            let ready = match join.status {
                Status::Found | Status::NotFound => true,
                Status::Failed => waited > JOIN_PATIENCE,
                Status::Pending => false,
            };
            if !ready {
                continue;
            }

            let character = ArmoryCharacter::from(&join.character);
            let profile = character.load().await?.profile;
            join.character.join_announced().await?;
            if profile.level.is_some() {
                self.send(&character, join.squad, &profile, discord::joined_card)
                    .await?;
            } else {
                let link = self.discord.squad_link(&join.squad.squad_id);
                let text =
                    discord::joined(&join.squad.character, &join.squad.squad_name, Some(&link));
                self.discord.send(join.squad.webhook, text.into(), None)?;
            }
        }

        Ok(())
    }

    /// Tells every squad with this character and a Discord channel the news.
    async fn announce(
        &self,
        character: &ArmoryCharacter,
        news: &News,
        profile: &Profile,
    ) -> laravel::Result<()> {
        for squad in character.discord_squads().await? {
            self.send(character, squad, profile, |post| {
                discord::message(news, post)
            })
            .await?;
        }

        Ok(())
    }

    /// Posts a card about a character, remembering it when its render is behind.
    async fn send(
        &self,
        character: &ArmoryCharacter,
        squad: DiscordSquad,
        profile: &Profile,
        message: impl Fn(&Post<'_>) -> discord::Message,
    ) -> laravel::Result<()> {
        let render = character.newest_render().await?;
        let message = message(&Post {
            character: &squad.character,
            squad_name: &squad.squad_name,
            link: Some(&self.discord.squad_link(&squad.squad_id)),
            page: Some(&self.discord.character_link(&squad.squad_id, &squad.page_id)),
            profile,
            render: render.as_deref(),
            version: UnixTime::now().0,
        });
        let behind = character.render_wait().await?.map(|_| character.clone());

        self.discord.send(squad.webhook, message, behind)
    }
}
