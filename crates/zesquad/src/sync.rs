//! Keeps squad members' and viewed guilds' Armory data fresh in the background.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use sqlx::SqlitePool;
use tokio::sync::Notify;
use tracing::Instrument as _;
use zesquad_core::Region;
use zesquad_core::armory::{Documents, Endpoint, Profile};
use zesquad_core::discord;
use zesquad_core::guild::{self, Slug};
use zesquad_core::refresh::Status;

use crate::armory::{Client, Lookup, RateLimited};
use crate::db::{self, Fetched};
use crate::discord::{Discord, Stale};

/// Without a wake-up, look for due characters this often.
const TICK: Duration = Duration::from_secs(60);
/// Guilds nobody opened for this long stop being refreshed.
const GUILD_INTEREST: i64 = 7 * 86_400;
/// How long a character's Armory data is kept after the Armory last gave it. Blizzard wants
/// player data refreshed or deleted within 30 days, as the player may have asked for it to be
/// erased (see "Keeping player data" in `docs/battlenet-api.md`).
const DATA_LIFE: i64 = 30 * 86_400;
/// How long the sync keeps checking for a character's new render (see `render_waits`).
const RENDER_PATIENCE: i64 = 2 * 86_400;
/// How long a join waits for a first fetch that keeps failing, or that Battle.net keeps asking
/// us to put off, before it's posted as text.
const JOIN_PATIENCE: i64 = 15 * 60;
/// Pause between characters. With ~6 requests each this stays far below Battle.net's
/// 100 requests per second, and a squad of 40 still refreshes in a few seconds.
const PAUSE: Duration = Duration::from_millis(100);

pub struct Syncer {
    pub db: SqlitePool,
    pub client: Arc<Client>,
    pub interval: Duration,
    /// Notified when a character or guild is added or a refresh asked for, so it's fetched
    /// right away.
    pub wake: Arc<Notify>,
    /// Tells squads' Discord channels about joins, level-ups and new gear.
    pub discord: Arc<Discord>,
}

impl Syncer {
    /// Runs until the task is dropped.
    pub async fn run(self: Arc<Self>) {
        loop {
            if let Err(e) = db::forget_stale_cards(&self.db).await {
                tracing::warn!("forgetting old Discord cards failed: {e:#}");
            }
            if let Err(e) = self.refresh_due().await {
                tracing::warn!("armory refresh failed: {e:#}");
            }
            // After the refresh, so a server that was off for a month asks before it deletes.
            match db::expire_armory(&self.db, db::now() - DATA_LIFE).await {
                Ok(0) => {}
                Ok(characters) => tracing::info!(characters, "deleted expired armory data"),
                Err(e) => tracing::warn!("deleting expired armory data failed: {e:#}"),
            }
            // A join marked as announced has to be sent, so a stop waits here too.
            let syncer = self.clone();
            let joins = async move { syncer.announce_joins().await };
            if let Err(e) = self.discord.outgoing.run(joins).await {
                tracing::warn!("announcing joins failed: {e:#}");
            }
            if let Err(e) = self.refresh_guilds().await {
                tracing::warn!("guild refresh failed: {e:#}");
            }
            tokio::select! {
                () = self.wake.notified() => {}
                () = tokio::time::sleep(TICK) => {}
            }
        }
    }

    /// Fetches every character that's due. Fails only on database errors; Battle.net errors
    /// are stored per character instead. When Battle.net asks us to slow down the round ends,
    /// and whoever is left stays due for a later one.
    async fn refresh_due(self: &Arc<Self>) -> anyhow::Result<()> {
        let interval = i64::try_from(self.interval.as_secs()).unwrap_or(i64::MAX);
        let due = db::due(&self.db, db::now(), interval).await?;
        for (region, key) in &due {
            match self.refresh_one(*region, key).await {
                Err(e) if e.is::<RateLimited>() => {
                    tracing::debug!("armory refresh paused: {e}");
                    break;
                }
                done => done?,
            }
            tokio::time::sleep(PAUSE).await;
        }
        Ok(())
    }

    /// Fetches one character, stores it, keeps its render and announces its news. Fails with
    /// [`RateLimited`], storing nothing, while Battle.net wants to be left alone. The span
    /// names only the region; a failed fetch's warning, in it, names the character.
    #[tracing::instrument(name = "armory refresh", skip(self, key))]
    async fn refresh_one(self: &Arc<Self>, region: Region, key: &str) -> anyhow::Result<()> {
        let before = db::armory_profile(&self.db, region, key).await?;
        let worn = db::worn_items(&self.db, region, key).await?;
        let fetched = self.fetch(region, key).await?;
        if let Fetched::Failed(e) = &fetched {
            tracing::warn!(character = %key, %region, "armory fetch failed: {e}");
        }
        // Once it's stored, the next fetch finds nothing new to post. So a stop, which aborts
        // the sync wherever it is, waits for the rest.
        let (syncer, key) = (self.clone(), key.to_owned());
        let rest = async move { syncer.keep(region, &key, before, worn, fetched).await };
        self.discord.outgoing.run(rest.in_current_span()).await
    }

    /// Stores what was fetched for a character, keeps its render and announces its news.
    async fn keep(
        &self,
        region: Region,
        key: &str,
        before: Arc<Profile>,
        worn: HashSet<u64>,
        fetched: Fetched,
    ) -> anyhow::Result<()> {
        let after = match &fetched {
            Fetched::Found(docs) => {
                let mut parsed = Documents::default();
                for (endpoint, doc) in docs {
                    parsed.set(*endpoint, doc.clone());
                }
                Some(Profile::from_documents(&parsed))
            }
            _ => None,
        };
        db::store(&self.db, region.as_str(), key, fetched).await?;
        if let Some(after) = after {
            if let Err(e) = self.keep_render(region, key, &before, &after).await {
                tracing::warn!(character = %key, %region, "keeping the render failed: {e:#}");
            }
            if let Some(news) = discord::news(&before, &after, &worn) {
                self.announce(region, key, &news, &after).await?;
            }
        }
        Ok(())
    }

    /// Fetches and keeps the character's render when its gear changed, none is kept yet, or
    /// it's still waiting for one. Blizzard redraws a render some time after logout, so one
    /// drawn before the login of the session that changed things is the old look: then the
    /// character waits (`render_waits`) and every refresh asks again, with If-Modified-Since,
    /// until a new one is drawn or [`RENDER_PATIENCE`] runs out (`db::forget_stale_cards`); only
    /// new gear starts that over. When it comes, the cards posted with the old look get the new one.
    async fn keep_render(
        &self,
        region: Region,
        key: &str,
        before: &Profile,
        after: &Profile,
    ) -> anyhow::Result<()> {
        let now = db::now();
        let has_one = !db::renders(&self.db, region, key).await?.is_empty();
        let new_gear = before.gear != after.gear;
        let waiting = db::render_wait(&self.db, region, key).await?;
        let wait = match (new_gear, waiting) {
            (false, None) if has_one => return Ok(()),
            (false, Some(wait)) => wait,
            // New gear, or none kept yet: wanted is a render drawn since this session's login.
            (_, waiting) => db::RenderWait {
                since: after.last_login_ms.map_or(0, |ms| ms / 1000),
                until: now + RENDER_PATIENCE,
                last_modified: waiting.and_then(|w| w.last_modified),
            },
        };
        let render = self
            .discord
            .render(after.render_url.as_deref(), wait.last_modified.as_deref())
            .await;
        let Some(render) = render else {
            // Unchanged or not to be had: still waiting.
            return db::wait_for_render(&self.db, region, key, &wait).await;
        };
        let fresh = render.drawn_at.is_none_or(|at| at >= wait.since);
        // An old look is only kept when there's nothing better to show.
        if fresh || !has_one {
            db::store_render(&self.db, region, key, after.level, &render.png).await?;
        }
        if fresh {
            for card in db::end_render_wait(&self.db, region, key).await? {
                if let Err(e) = self
                    .discord
                    .edit_picture(
                        &card.webhook,
                        &card.message_id,
                        &card.body,
                        render.png.clone(),
                    )
                    .await
                {
                    tracing::info!("discord: {e:#}");
                }
            }
            return Ok(());
        }
        let wait = db::RenderWait {
            last_modified: render.last_modified,
            ..wait
        };
        db::wait_for_render(&self.db, region, key, &wait).await
    }

    /// Where to remember a card about this character, when its render is behind.
    async fn stale(&self, region: Region, key: &str) -> anyhow::Result<Option<Stale>> {
        Ok(db::render_wait(&self.db, region, key)
            .await?
            .map(|_| Stale {
                db: self.db.clone(),
                region,
                key: key.to_owned(),
            }))
    }

    /// Posts the characters that joined a squad, once their first fetch is done: a card when
    /// the Armory knows them, the line of text when it doesn't (or can't be asked for long).
    async fn announce_joins(&self) -> anyhow::Result<()> {
        let now = db::now();
        for join in db::pending_joins(&self.db).await? {
            let ready = match join.status {
                Status::Found | Status::NotFound => true,
                Status::Failed | Status::Pending => now - join.added_at > JOIN_PATIENCE,
            };
            if !ready {
                continue;
            }
            let squad = &join.squad;
            let link = self.discord.squad_link(&squad.squad_id);
            let page = self.discord.character_link(&squad.squad_id, &squad.page_id);
            let profile = db::armory_profile(&self.db, join.region, &join.char_key).await?;
            let message = if profile.level.is_some() {
                let render = db::render_png(&self.db, join.region, &join.char_key, None).await?;
                discord::joined_card(&discord::Post {
                    character: &squad.character,
                    squad_name: &squad.squad_name,
                    link: link.as_deref(),
                    page: page.as_deref(),
                    profile: &profile,
                    render: render.as_deref(),
                    version: now,
                })
            } else {
                discord::joined(&squad.character, &squad.squad_name, link.as_deref()).into()
            };
            db::join_announced(&self.db, join.character_id).await?;
            let stale = self.stale(join.region, &join.char_key).await?;
            self.discord.send(join.squad.webhook, message, stale);
        }
        Ok(())
    }

    /// Fetches every guild that's due and was viewed lately, until Battle.net asks us to slow
    /// down, like [`Self::refresh_due`].
    async fn refresh_guilds(&self) -> anyhow::Result<()> {
        let interval = i64::try_from(self.interval.as_secs()).unwrap_or(i64::MAX);
        let now = db::now();
        for (region, slug) in db::due_guilds(&self.db, now, interval, now - GUILD_INTEREST).await? {
            let done = async {
                let fetched = self.fetch_guild(region, &slug).await?;
                if let Fetched::Failed(e) = &fetched {
                    tracing::warn!(guild = %slug, %region, "guild fetch failed: {e}");
                }
                db::store_guild(&self.db, region, &slug, fetched).await
            }
            .instrument(tracing::info_span!("guild refresh", %region))
            .await;
            match done {
                Err(e) if e.is::<RateLimited>() => {
                    tracing::debug!("guild refresh paused: {e}");
                    break;
                }
                done => done?,
            }
            tokio::time::sleep(PAUSE).await;
        }
        Ok(())
    }

    /// The guild document decides whether the guild exists; a 404 on the roster leaves it out.
    async fn fetch_guild(
        &self,
        region: Region,
        slug: &Slug,
    ) -> Result<Fetched<guild::Endpoint>, RateLimited> {
        let mut docs = Vec::new();
        for endpoint in guild::Endpoint::ALL {
            match self.client.guild(region, slug, endpoint).await {
                Ok(Lookup::Found(doc)) => docs.push((endpoint, doc)),
                Ok(Lookup::NotFound) if endpoint == guild::Endpoint::Guild => {
                    return Ok(Fetched::NotFound);
                }
                Ok(Lookup::NotFound) => {}
                Err(e) => return failed(e),
            }
        }
        Ok(Fetched::Found(docs))
    }

    /// Tells every squad with this character and a Discord channel the news.
    async fn announce(
        &self,
        region: Region,
        key: &str,
        news: &discord::News,
        profile: &Profile,
    ) -> anyhow::Result<()> {
        let squads = db::discord_squads_with(&self.db, region, key).await?;
        if squads.is_empty() {
            return Ok(());
        }
        let version = db::now();
        let render = db::render_png(&self.db, region, key, None).await?;
        for squad in squads {
            let link = self.discord.squad_link(&squad.squad_id);
            let page = self.discord.character_link(&squad.squad_id, &squad.page_id);
            let message = discord::message(
                news,
                &discord::Post {
                    character: &squad.character,
                    squad_name: &squad.squad_name,
                    link: link.as_deref(),
                    page: page.as_deref(),
                    profile,
                    render: render.as_deref(),
                    version,
                },
            );
            let stale = self.stale(region, key).await?;
            self.discord.send(squad.webhook, message, stale);
        }
        Ok(())
    }

    /// The summary decides whether the character exists; the other endpoints are extras, so a
    /// 404 on one of them is skipped rather than failing the character.
    async fn fetch(&self, region: Region, key: &str) -> Result<Fetched, RateLimited> {
        let summary = match self.client.character(region, key, Endpoint::Summary).await {
            Ok(Lookup::Found(doc)) => doc,
            Ok(Lookup::NotFound) => return Ok(Fetched::NotFound),
            Err(e) => return failed(e),
        };
        let mut docs = Vec::new();
        for endpoint in Endpoint::ALL {
            if endpoint == Endpoint::Summary || !Profile::wants(&summary, endpoint) {
                continue;
            }
            match self.client.character(region, key, endpoint).await {
                Ok(Lookup::Found(doc)) => docs.push((endpoint, doc)),
                Ok(Lookup::NotFound) => {}
                Err(e) => return failed(e),
            }
        }
        docs.push((Endpoint::Summary, summary));
        Ok(Fetched::Found(docs))
    }
}

/// A fetch that broke off with `e`: failed, unless Battle.net only asked us to wait. That says
/// nothing about the character or guild, so there's nothing to store.
fn failed<E>(e: anyhow::Error) -> Result<Fetched<E>, RateLimited> {
    e.downcast::<RateLimited>()
        .map_or_else(|e| Ok(Fetched::Failed(format!("{e:#}"))), Err)
}
