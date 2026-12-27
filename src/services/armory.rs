//! Keeps squads' characters fresh: looks them up on the Armory, keeps their renders and has
//! announced who joined (what's new about them is `listeners::post_news`). The scheduler queues
//! the due ones every minute; [`look_up_soon`] doesn't wait for it.

use std::time::Duration;

use laravel::config::Section;
use laravel::container::singleton;
use laravel::prelude::*;
use laravel::queue;
use laravel::time::Timestamp;
use serde_json::Value;
use zesquad_core::armory::{Endpoint, Profile};
use zesquad_core::refresh::Status;

use crate::config::services::BattleNet as Config;
use crate::events::CharacterRefreshed;
use crate::jobs::{AnnounceJoin, HIGH, RefreshCharacter, UpdateCard};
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
}

#[singleton]
async fn armory_sync(
    battlenet: Inject<BattleNet>,
    discord: Inject<Discord>,
) -> laravel::Result<ArmorySync> {
    Ok(ArmorySync { battlenet, discord })
}

/// Queues every character that's due, and the joins whose wait is over.
pub async fn queue_due(config: Section<Config>) -> laravel::Result<()> {
    let due = ArmoryCharacter::due(config.refresh_secs()).await?;
    let refreshes = due
        .into_iter()
        .map(|character| RefreshCharacter { character });
    queue::bulk(refreshes).await?;

    announce_joins(None).await
}

/// Looks up what was just added or asked for if it's due, ahead of the routine refreshes, and
/// announces who joined if that needn't wait for it.
pub async fn look_up_soon(character: &mut Character) -> laravel::Result<()> {
    character.load(Character::armory).await?;
    let config = laravel::config();
    let config = config.section::<Config>();
    if config.is_enabled() && character.armory.is_due(config.refresh_secs()) {
        RefreshCharacter {
            character: ArmoryCharacter::clone(&character.armory),
        }
        .dispatch()
        .on_queue(HIGH)
        .await?;
    }

    announce_joins(Some(character.armory_character_id)).await
}

/// Queues the joins (all, or of one character) that wait no longer: the first look-up is done,
/// keeps failing, or won't come.
async fn announce_joins(character_id: Option<i64>) -> laravel::Result<()> {
    let look_ups = laravel::config().section::<Config>().is_enabled();
    let joined = Character::query()
        .filter(Character::announce_join.eq(true))
        .filter(character_id.map(|id| Character::armory_character_id.eq(id)))
        .with(Character::armory)
        .order_by(Character::id)
        .get()
        .await?;

    for character in joined {
        let is_ready = match *character.armory.status {
            Status::Found | Status::NotFound => true,
            Status::Failed => laravel::now().timestamp() > character.added_at + JOIN_PATIENCE,
            Status::Pending => !look_ups,
        };
        if is_ready {
            AnnounceJoin { character }.dispatch().await?;
        }
    }

    Ok(())
}

impl ArmorySync {
    /// Looks one character up, then announces it where it joined. Fails only on database errors;
    /// Battle.net's are stored with the character instead.
    pub async fn refresh(&self, character: &mut ArmoryCharacter) -> laravel::Result<()> {
        self.look_up(character).await?;

        announce_joins(Some(character.id)).await
    }

    /// Fetches one character, stores it, keeps its render and says it's done.
    #[tracing::instrument(name = "armory refresh", skip_all, fields(region = %character.region.0))]
    async fn look_up(&self, character: &mut ArmoryCharacter) -> laravel::Result<()> {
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
                character.stale_cards().delete().await?;
                return character.end_render_wait().await;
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

        for card in character.stale_cards().get().await? {
            UpdateCard { card }.dispatch().await?;
        }

        character.end_render_wait().await
    }
}
