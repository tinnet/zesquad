//! Keeps squads' characters fresh: looks them up on the Armory, keeps their renders and posts
//! who joined (what's new about them is `listeners::post_news`). A tick looks for due ones every
//! minute; [`look_up_soon`] doesn't wait for it.

use std::time::Duration;

use laravel::config::Section;
use laravel::container::singleton;
use laravel::model::update;
use laravel::prelude::*;
use laravel::task;
use laravel::time::Timestamp;
use serde_json::Value;
use tokio::sync::Mutex;
use zesquad_core::armory::{Endpoint, Profile};
use zesquad_core::discord;
use zesquad_core::refresh::Status;

use crate::config::services::BattleNet as Config;
use crate::events::CharacterRefreshed;
use crate::models::{Armory, ArmoryCharacter, Character};
use crate::services::battlenet::{BattleNet, Lookup};
use crate::services::discord::Discord;

/// How long the sync keeps checking for a character's new render (see `render_waits`).
const RENDER_PATIENCE: Duration = Duration::from_hours(48);
/// How long a join waits for a first fetch that keeps failing before it's posted as text.
const JOIN_PATIENCE: Duration = Duration::from_mins(15);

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
        for mut character in ArmoryCharacter::due(self.interval).await? {
            self.refresh(&mut character).await?;
            // With ~6 requests each this stays far below Battle.net's 100 requests per second,
            // and a squad of 40 still refreshes in a few seconds.
            task::sleep(100.milliseconds()).await;
        }

        Ok(())
    }

    /// Fetches one character, stores it, keeps its render and says it's done.
    #[tracing::instrument(name = "armory refresh", skip_all, fields(region = %character.region.0))]
    async fn refresh(&self, character: &mut ArmoryCharacter) -> laravel::Result<()> {
        let before = character.read().await?.profile;
        let worn = character.worn_item_ids().await?;
        let documents = match self.fetch(character).await {
            Ok(Some(documents)) => documents,
            Ok(None) => return character.not_found().await,
            Err(error) => {
                tracing::warn!(character = character.key, %error, "armory fetch failed");
                return character.failed(&error.to_string()).await;
            }
        };
        let after = Armory::parse(documents.clone()).profile;

        character.found(documents, &after).await?;
        self.keep_render(character, &before, &after).await?;

        CharacterRefreshed {
            character: character.clone(),
            before,
            after,
            worn,
        }
        .dispatch()
        .await
    }

    /// The summary decides whether the character exists; the other endpoints are extras, so a
    /// 404 on one of them is skipped rather than failing the character.
    async fn fetch(
        &self,
        character: &ArmoryCharacter,
    ) -> laravel::Result<Option<Vec<(Endpoint, Value)>>> {
        let ask = |endpoint| {
            self.battlenet
                .character(*character.region, &character.key, endpoint)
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
        let now = laravel::now().timestamp();
        let has_one = character.renders().exists().await?;
        let changed = before.gear != after.gear || !has_one;
        let waiting = character.render_wait().first().await?;
        let (since, until, last_modified) = match (changed, waiting) {
            (false, None) => return Ok(()),
            (false, Some(wait)) if now > wait.until => {
                return character.end_render_wait().await.map(drop);
            }
            (false, Some(wait)) => (wait.since, wait.until, wait.last_modified),
            // New gear: wanted is a render drawn since this session's login.
            (true, waiting) => (
                Timestamp::from_second(after.last_login_ms.map_or(0, |ms| ms / 1000))?,
                now + RENDER_PATIENCE,
                waiting.and_then(|wait| wait.last_modified),
            ),
        };

        let render = self
            .discord
            .render(after.render_url.as_deref(), last_modified.as_deref())
            .await;
        let Some(render) = render else {
            // Unchanged or not to be had: still waiting.
            return character
                .wait_for_render(since, until, last_modified.as_deref())
                .await;
        };
        let fresh = render.drawn_at.is_none_or(|at| at >= since);
        // An old look is only kept when there's nothing better to show.
        if fresh || !has_one {
            character.keep_render(after.level, &render.png).await?;
        }
        if !fresh {
            return character
                .wait_for_render(since, until, render.last_modified.as_deref())
                .await;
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
        let joined = Character::query()
            .filter(Character::announce_join.eq(true))
            .with((Character::squad, Character::armory))
            .order_by(Character::id)
            .get()
            .await?;
        for mut character in joined {
            let Some(webhook) = character.squad.webhook() else {
                // The channel went away: nothing to post any more.
                update!(character {
                    announce_join: false
                })
                .await?;
                continue;
            };
            let ready = match *character.armory.status {
                Status::Found | Status::NotFound => true,
                Status::Failed => laravel::now().timestamp() > character.added_at + JOIN_PATIENCE,
                Status::Pending => false,
            };
            if !ready {
                continue;
            }

            let profile = character.armory.read().await?.profile;
            update!(character {
                announce_join: false
            })
            .await?;
            if profile.level.is_some() {
                let mut armory = ArmoryCharacter::clone(&character.armory);
                armory.load_look().await?;
                self.discord
                    .post_card(&character, &armory, &profile, discord::joined_card)?;
            } else {
                let squad = &character.squad;
                let link = self.discord.squad_link(&squad.id);
                let text = discord::joined(&character.full_name(), &squad.name, Some(&link));
                self.discord.send(webhook, text.into())?;
            }
        }

        Ok(())
    }
}
