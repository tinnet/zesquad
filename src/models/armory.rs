use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use laravel::db;
use serde_json::Value;
use zesquad_core::Region;
use zesquad_core::armory::{Documents, Endpoint, Item, Profession, Profile};
use zesquad_core::discord::Webhook;
use zesquad_core::refresh::{Status, is_due};

use super::{Character, Squad, Text, UnixTime};

/// A character as Battle.net knows it: what the Armory said about it is kept under its region
/// and key, once for every squad that has it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ArmoryCharacter {
    pub region: Region,
    pub key: String,
}

/// What the stored Armory documents of a character add up to. Cheap to clone.
#[derive(Debug, Default, Clone)]
pub struct Armory {
    pub profile: Arc<Profile>,
    /// The Armory has answered for this character (kept through a failed refresh).
    pub answered: bool,
}

/// A character's snapshots that tell its history, each oldest first with when it was fetched.
pub struct Snapshots {
    pub levels: Vec<(i64, u64)>,
    pub equipment: Vec<(i64, Vec<Item>)>,
    pub professions: Vec<(i64, Vec<Profession>)>,
}

/// A kept render, without its picture.
#[derive(Debug, Clone, db::FromRow)]
pub struct Render {
    pub id: i64,
    pub fetched_at: UnixTime,
    pub level: Option<i64>,
}

/// A character whose render is behind (see the `render_waits` table).
#[derive(Debug, Clone, db::FromRow)]
pub struct RenderWait {
    /// Wanted is a render drawn since then.
    pub since: i64,
    /// When to give up.
    pub until: i64,
    /// The old render's, so it isn't downloaded again.
    pub last_modified: Option<String>,
}

/// A Discord card posted with a render that was behind.
pub struct StaleCard {
    pub webhook: Webhook,
    pub message_id: String,
    /// The JSON it was posted with.
    pub body: Value,
}

/// A squad with a Discord channel that has a given character.
pub struct DiscordSquad {
    pub squad_id: String,
    pub squad_name: String,
    /// The character as the squad shows it, "Name Surname", and the id of its page there.
    pub character: String,
    pub page_id: String,
    pub webhook: Webhook,
}

/// A character whose joining a squad is still to be posted.
pub struct PendingJoin {
    pub character: Character,
    pub squad: DiscordSquad,
    /// Where its Armory fetch stands.
    pub status: Status,
}

#[derive(db::FromRow)]
struct Due {
    region: String,
    char_key: String,
    status: String,
    fetched_at: Option<i64>,
}

#[derive(db::FromRow)]
struct Document {
    endpoint: String,
    body: String,
}

#[derive(db::FromRow)]
struct Snapshot {
    fetched_at: i64,
    body: String,
}

#[derive(db::FromRow)]
struct WornItem {
    id: i64,
}

#[derive(db::FromRow)]
struct LevelSeen {
    fetched_at: i64,
    level: i64,
}

#[derive(db::FromRow)]
struct LevelThen {
    id: i64,
    level: Option<i64>,
}

#[derive(db::FromRow)]
struct StaleRow {
    webhook: String,
    message_id: String,
    body: String,
}

impl DiscordSquad {
    /// `None` when the squad has no channel.
    fn new(squad: &Squad, character: &Character) -> Option<Self> {
        Some(Self {
            webhook: squad.webhook()?,
            squad_id: squad.id.clone(),
            squad_name: squad.name.clone(),
            character: format!("{} {}", character.name, character.surname),
            page_id: character.page_id.clone().unwrap_or_default(),
        })
    }
}

impl PendingJoin {
    /// Characters added to a squad with a Discord channel whose joining isn't posted yet.
    pub async fn all() -> laravel::Result<Vec<Self>> {
        let characters = Character::query()
            .filter(Character::announce_join.eq(true))
            .order_by(Character::id.asc())
            .get()
            .await?;
        let mut joins = Vec::new();
        for mut character in characters {
            let squad = Squad::find(&character.squad_id).await?;
            let Some(squad) = squad.and_then(|squad| DiscordSquad::new(&squad, &character)) else {
                // The channel went away: nothing to post any more.
                character.join_announced().await?;
                continue;
            };
            joins.push(Self {
                status: ArmoryCharacter::from(&character).status().await?,
                character,
                squad,
            });
        }

        Ok(joins)
    }
}

impl From<&Character> for ArmoryCharacter {
    fn from(character: &Character) -> Self {
        Self {
            region: *character.region,
            key: character.char_key.clone(),
        }
    }
}

impl ArmoryCharacter {
    /// Characters in at least one squad whose Armory data is due, never fetched ones first.
    /// Rows with a region this version doesn't know are skipped.
    pub async fn due(now: i64, interval_secs: i64) -> laravel::Result<Vec<Self>> {
        let rows: Vec<Due> = db::query!(
            "SELECT a.region, a.char_key, a.status, a.fetched_at FROM armory a
             WHERE EXISTS (SELECT 1 FROM characters c
                           WHERE (c.region, c.char_key) = (a.region, a.char_key))
             ORDER BY a.fetched_at IS NOT NULL, a.fetched_at"
        )
        .select_as()
        .await?;

        Ok(rows
            .into_iter()
            .filter(|row| {
                is_due(
                    Status::parse(&row.status),
                    row.fetched_at,
                    now,
                    interval_secs,
                )
            })
            .filter_map(|row| {
                Some(Self {
                    region: row.region.parse().ok()?,
                    key: row.char_key,
                })
            })
            .collect())
    }

    async fn status(&self) -> laravel::Result<Status> {
        let region = self.region.as_str();
        let status: Option<String> = db::query!(
            "SELECT status FROM armory WHERE region = {region} AND char_key = {self.key}"
        )
        .scalar()
        .await?;

        Ok(Status::parse(&status.unwrap_or_default()))
    }

    /// Reads and parses its stored documents; empty when it was never found.
    pub async fn load(&self) -> laravel::Result<Armory> {
        let region = self.region.as_str();
        let rows: Vec<Document> = db::query!(
            "SELECT endpoint, body FROM armory_documents
             WHERE region = {region} AND char_key = {self.key}"
        )
        .select_as()
        .await?;
        let mut docs = Documents::default();
        for row in rows {
            if let (Some(endpoint), Ok(body)) = (
                Endpoint::parse(&row.endpoint),
                serde_json::from_str(&row.body),
            ) {
                docs.set(endpoint, body);
            }
        }

        Ok(Armory {
            profile: Arc::new(Profile::from_documents(&docs)),
            answered: docs.summary.is_some(),
        })
    }

    /// One of its stored documents, parsed.
    pub async fn document(&self, endpoint: Endpoint) -> laravel::Result<Option<Value>> {
        let (region, endpoint) = (self.region.as_str(), endpoint.as_str());
        let body: Option<String> = db::query!(
            "SELECT body FROM armory_documents
             WHERE region = {region} AND char_key = {self.key} AND endpoint = {endpoint}"
        )
        .scalar()
        .await?;

        Ok(body.and_then(|body| serde_json::from_str(&body).ok()))
    }

    /// Records what the Armory said: each document, and a snapshot of those that differ from
    /// their last one.
    pub async fn found(&self, documents: &[(Endpoint, Value)]) -> laravel::Result<()> {
        db::transaction(async |_| {
            let at = self.fetched(Status::Found, None).await?;
            self.forget_documents().await?;
            for (endpoint, body) in documents {
                self.keep(*endpoint, &body.to_string(), at).await?;
            }

            Ok(())
        })
        .await
    }

    /// Records that the Armory doesn't know it.
    pub async fn not_found(&self) -> laravel::Result<()> {
        db::transaction(async |_| {
            self.fetched(Status::NotFound, None).await?;

            self.forget_documents().await
        })
        .await
    }

    /// Records that asking failed; the documents from the last good fetch stay.
    pub async fn failed(&self, error: &str) -> laravel::Result<()> {
        self.fetched(Status::Failed, Some(error)).await.map(drop)
    }

    async fn fetched(&self, status: Status, error: Option<&str>) -> laravel::Result<UnixTime> {
        let (region, status, at) = (self.region.as_str(), status.as_str(), UnixTime::now());
        db::query!(
            "UPDATE armory SET status = {status}, fetched_at = {at}, error = {error}
             WHERE region = {region} AND char_key = {self.key}"
        )
        .update()
        .await?;

        Ok(at)
    }

    async fn forget_documents(&self) -> laravel::Result<()> {
        let region = self.region.as_str();

        db::query!("DELETE FROM armory_documents WHERE region = {region} AND char_key = {self.key}")
            .delete()
            .await
            .map(drop)
    }

    async fn keep(&self, endpoint: Endpoint, body: &str, at: UnixTime) -> laravel::Result<()> {
        let (region, name) = (self.region.as_str(), endpoint.as_str());
        db::query!(
            "INSERT INTO armory_documents (region, char_key, endpoint, body)
             VALUES ({region}, {self.key}, {name}, {body})"
        )
        .insert()
        .await?;
        db::query!(
            "INSERT INTO armory_snapshots (region, char_key, endpoint, fetched_at, body)
             SELECT {region}, {self.key}, {name}, {at}, {body}
             WHERE {body} IS NOT (
                 SELECT body FROM armory_snapshots
                 WHERE region = {region} AND char_key = {self.key} AND endpoint = {name}
                 ORDER BY id DESC LIMIT 1
             )"
        )
        .insert()
        .await?;
        // Worn items get a row like auctioned ones, so the item sync finds their icons.
        if endpoint == Endpoint::Equipment {
            db::query!(
                "INSERT OR IGNORE INTO items (id)
                 SELECT json_extract(i.value, '$.item.id')
                 FROM json_each({body}, '$.equipped_items') i
                 WHERE json_type(i.value, '$.item.id') = 'integer'"
            )
            .insert()
            .await?;
        }

        Ok(())
    }

    /// The ids of every item in its equipment snapshots: everything it was seen wearing.
    pub async fn worn_items(&self) -> laravel::Result<HashSet<u64>> {
        let (region, endpoint) = (self.region.as_str(), Endpoint::Equipment.as_str());
        let worn: Vec<WornItem> = db::query!(
            "SELECT DISTINCT json_extract(i.value, '$.item.id') AS id
             FROM armory_snapshots s, json_each(s.body, '$.equipped_items') i
             WHERE s.region = {region} AND s.char_key = {self.key} AND s.endpoint = {endpoint}
               AND json_type(i.value, '$.item.id') = 'integer'"
        )
        .select_as()
        .await?;

        Ok(worn
            .into_iter()
            .filter_map(|item| item.id.try_into().ok())
            .collect())
    }

    pub async fn snapshots(&self) -> laravel::Result<Snapshots> {
        let (region, endpoint) = (self.region.as_str(), Endpoint::Summary.as_str());
        // The summary changes at every login, so only its level is read, and only when it
        // changed.
        let levels: Vec<LevelSeen> = db::query!(
            "SELECT fetched_at, level FROM (
                 SELECT fetched_at, json_extract(body, '$.level') AS level,
                        lag(json_extract(body, '$.level')) OVER (ORDER BY id) AS was
                 FROM armory_snapshots
                 WHERE region = {region} AND char_key = {self.key} AND endpoint = {endpoint}
             ) WHERE typeof(level) = 'integer' AND level IS NOT was"
        )
        .select_as()
        .await?;

        Ok(Snapshots {
            levels: levels
                .into_iter()
                .filter_map(|seen| Some((seen.fetched_at, seen.level.try_into().ok()?)))
                .collect(),
            equipment: self.history(Endpoint::Equipment, |p| p.gear).await?,
            professions: self
                .history(Endpoint::Professions, |p| p.professions)
                .await?,
        })
    }

    /// `part` of every kept version of a document, oldest first.
    async fn history<T>(
        &self,
        endpoint: Endpoint,
        part: impl Fn(Profile) -> T,
    ) -> laravel::Result<Vec<(i64, T)>> {
        let (region, name) = (self.region.as_str(), endpoint.as_str());
        let rows: Vec<Snapshot> = db::query!(
            "SELECT fetched_at, body FROM armory_snapshots
             WHERE region = {region} AND char_key = {self.key} AND endpoint = {name} ORDER BY id"
        )
        .select_as()
        .await?;

        Ok(rows
            .into_iter()
            .filter_map(|row| {
                let mut docs = Documents::default();
                docs.set(endpoint, serde_json::from_str(&row.body).ok()?);

                Some((row.fetched_at, part(Profile::from_documents(&docs))))
            })
            .collect())
    }

    /// The level each of a squad's characters had at `since`, or when the squad added it if
    /// that's later, by character id: from the last summary snapshot before then, else the
    /// first from then on (seconds are coarse: a refresh in the second it was added comes
    /// after). Characters without a level snapshot are left out.
    pub async fn levels_since(squad: &Squad, since: i64) -> laravel::Result<HashMap<i64, u64>> {
        let summary = Endpoint::Summary.as_str();
        let rows: Vec<LevelThen> = db::query!(
            "SELECT c.id, COALESCE(
                 (SELECT json_extract(s.body, '$.level') FROM armory_snapshots s
                  WHERE s.region = c.region AND s.char_key = c.char_key
                    AND s.endpoint = {summary} AND s.fetched_at < max({since}, c.added_at)
                  ORDER BY s.id DESC LIMIT 1),
                 (SELECT json_extract(s.body, '$.level') FROM armory_snapshots s
                  WHERE s.region = c.region AND s.char_key = c.char_key
                    AND s.endpoint = {summary} AND s.fetched_at >= max({since}, c.added_at)
                  ORDER BY s.id LIMIT 1)) AS level
             FROM characters c WHERE c.squad_id = {squad.id}"
        )
        .select_as()
        .await?;

        Ok(rows
            .into_iter()
            .filter_map(|row| Some((row.id, row.level?.try_into().ok()?)))
            .collect())
    }

    /// The squads with a Discord channel that have it.
    pub async fn discord_squads(&self) -> laravel::Result<Vec<DiscordSquad>> {
        let characters = Character::query()
            .filter(Character::region.eq(Text(self.region)) & Character::char_key.eq(&self.key))
            .order_by(Character::squad_id.asc())
            .get()
            .await?;
        let mut squads = Vec::new();
        for character in &characters {
            let squad = Squad::find(&character.squad_id).await?;
            squads.extend(squad.and_then(|squad| DiscordSquad::new(&squad, character)));
        }

        Ok(squads)
    }

    /// The renders kept of it, newest first.
    pub async fn renders(&self) -> laravel::Result<Vec<Render>> {
        let region = self.region.as_str();

        db::query!(
            "SELECT id, fetched_at, level FROM armory_renders
             WHERE region = {region} AND char_key = {self.key} ORDER BY id DESC"
        )
        .select_as()
        .await
    }

    /// The PNG of one of its renders.
    pub async fn render(&self, id: i64) -> laravel::Result<Option<Vec<u8>>> {
        let region = self.region.as_str();

        db::query!(
            "SELECT png FROM armory_renders
             WHERE region = {region} AND char_key = {self.key} AND id = {id}"
        )
        .scalar()
        .await
    }

    /// The PNG of its newest render.
    pub async fn newest_render(&self) -> laravel::Result<Option<Vec<u8>>> {
        let region = self.region.as_str();

        db::query!(
            "SELECT png FROM armory_renders
             WHERE region = {region} AND char_key = {self.key} ORDER BY id DESC LIMIT 1"
        )
        .scalar()
        .await
    }

    /// Keeps its render (cropped) unless it's the same as the last one kept.
    pub async fn keep_render(&self, level: Option<u64>, png: &[u8]) -> laravel::Result<()> {
        let (region, now) = (self.region.as_str(), UnixTime::now());
        let level = level.and_then(|level| i64::try_from(level).ok());

        db::query!(
            "INSERT INTO armory_renders (region, char_key, fetched_at, level, png)
             SELECT {region}, {self.key}, {now}, {level}, {png}
             WHERE {png} IS NOT (
                 SELECT png FROM armory_renders
                 WHERE region = {region} AND char_key = {self.key} ORDER BY id DESC LIMIT 1
             )"
        )
        .insert()
        .await
        .map(drop)
    }

    pub async fn render_wait(&self) -> laravel::Result<Option<RenderWait>> {
        let region = self.region.as_str();

        db::query!(
            "SELECT since, until, last_modified FROM render_waits
             WHERE region = {region} AND char_key = {self.key}"
        )
        .select_one_as()
        .await
    }

    /// Starts or updates its wait for its render.
    pub async fn wait_for_render(&self, wait: &RenderWait) -> laravel::Result<()> {
        let region = self.region.as_str();

        db::query!(
            "INSERT INTO render_waits (region, char_key, since, until, last_modified)
             VALUES ({region}, {self.key}, {wait.since}, {wait.until}, {wait.last_modified})
             ON CONFLICT (region, char_key) DO UPDATE SET
                 since = excluded.since, until = excluded.until,
                 last_modified = excluded.last_modified"
        )
        .insert()
        .await
        .map(drop)
    }

    /// Ends its wait for its render, handing back the cards to edit (all of them when the
    /// render came, to be dropped when it gave up).
    pub async fn end_render_wait(&self) -> laravel::Result<Vec<StaleCard>> {
        let region = self.region.as_str();
        let rows: Vec<StaleRow> = db::transaction(async |_| {
            db::query!(
                "DELETE FROM render_waits WHERE region = {region} AND char_key = {self.key}"
            )
            .delete()
            .await?;

            db::query!(
                "DELETE FROM stale_cards WHERE region = {region} AND char_key = {self.key}
                 RETURNING webhook, message_id, body"
            )
            .delete_returning_all_as()
            .await
        })
        .await?;

        Ok(rows
            .into_iter()
            .filter_map(|row| {
                Some(StaleCard {
                    webhook: Webhook::from_path(&row.webhook).ok()?,
                    message_id: row.message_id,
                    body: serde_json::from_str(&row.body).ok()?,
                })
            })
            .collect())
    }

    /// Remembers a card posted while its render was behind.
    pub async fn remember_stale_card(&self, card: &StaleCard) -> laravel::Result<()> {
        let (region, webhook) = (self.region.as_str(), card.webhook.path());
        let body = card.body.to_string();

        db::query!(
            "INSERT INTO stale_cards (region, char_key, webhook, message_id, body)
             VALUES ({region}, {self.key}, {webhook}, {card.message_id}, {body})"
        )
        .insert()
        .await
        .map(drop)
    }
}
