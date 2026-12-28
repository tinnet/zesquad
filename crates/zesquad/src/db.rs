//! SQLite: opening the database and every query zesquad runs.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::str::FromStr as _;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Context as _;
use serde_json::Value;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePool, SqlitePoolOptions};
use sqlx::{ConnectOptions as _, Connection as _};
use tracing::Instrument as _;
use zesquad_core::access::{Role, Visibility};
use zesquad_core::armory::{Documents, Endpoint, Profile};
use zesquad_core::auctions;
use zesquad_core::discord::Webhook;
use zesquad_core::guild::{self, Guild, Member as GuildMember, Slug};
use zesquad_core::refresh::{Status, is_due};
use zesquad_core::sales;
use zesquad_core::tags::Colour;
use zesquad_core::{CharacterName, MAX_TAGS, Region, SquadName, Tag};

/// Statements taking longer than this are logged as warnings, with their SQL (sqlx's default
/// is a second, too slow to notice what makes a page sluggish).
const SLOW_STATEMENT: Duration = Duration::from_millis(100);
/// Waiting longer than this for a pooled connection is logged as a warning: requests queueing
/// behind each other or behind the syncs. Higher than [`SLOW_STATEMENT`]: the auctions page
/// asks for every house's prices at once, more queries than connections, so short waits are
/// normal there.
const SLOW_ACQUIRE: Duration = Duration::from_millis(500);

/// Opens (creating if needed) the database and applies the migrations. Squads from before
/// squads had regions, with no characters to tell, get `default_region`.
///
/// # Errors
///
/// When the file can't be opened or a migration fails.
#[tracing::instrument(skip_all)]
pub async fn open(path: &Path, default_region: Region) -> anyhow::Result<SqlitePool> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    let options = SqliteConnectOptions::from_str("sqlite:")?
        .filename(path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(5))
        .log_slow_statements(log::LevelFilter::Warn, SLOW_STATEMENT);
    let pool = SqlitePoolOptions::new()
        .acquire_slow_level(log::LevelFilter::Warn)
        .acquire_slow_threshold(SLOW_ACQUIRE)
        .connect_with(options)
        .await
        .with_context(|| format!("opening {}", path.display()))?;
    sqlx::migrate!()
        .run(&pool)
        .await
        .context("migrating the database")?;
    sqlx::query("UPDATE squads SET region = ? WHERE region IS NULL")
        .bind(default_region.as_str())
        .execute(&pool)
        .await?;
    Ok(pool)
}

/// Checks that the database can still be read, from the file and not from what SQLite remembers
/// of it.
///
/// # Errors
///
/// When it can't be read.
pub async fn check(db: &SqlitePool) -> anyhow::Result<()> {
    let mut connection = db.acquire().await?;
    // Forgets the connection's cached pages, or an unreadable file would go unnoticed.
    sqlx::query("PRAGMA shrink_memory")
        .execute(&mut *connection)
        .await?;
    sqlx::query("SELECT name FROM settings LIMIT 1")
        .execute(&mut *connection)
        .await?;
    Ok(())
}

/// Closes the database and moves what's still in the `-wal` file into the database file, which
/// then holds everything on its own.
///
/// SQLite does that itself when the last connection closes, but not while any other is open. One
/// can be: a task aborted just as the pool hands it a connection drops it, and it closes on its
/// own thread without the pool waiting for it. So it's asked for explicitly.
///
/// # Errors
///
/// When the changes can't be moved; they stay in the `-wal` file then.
pub async fn close(db: &SqlitePool) -> anyhow::Result<()> {
    db.close().await;
    let mut last = SqliteConnectOptions::clone(&db.connect_options())
        .connect()
        .await?;
    let (busy, _, _): (bool, i64, i64) = sqlx::query_as("PRAGMA wal_checkpoint(TRUNCATE)")
        .fetch_one(&mut last)
        .await?;
    last.close().await?;
    anyhow::ensure!(!busy, "another connection is using it");
    Ok(())
}

/// Writes a copy of the database at `path` to the new file `to`: everything stored when it
/// starts, in one file. A server may be using the database meanwhile, and may be an older or
/// newer version: it's opened read-only, so nothing is migrated or changed. The copy is written
/// beside `to` first, so a backup that was interrupted never looks like a whole one.
///
/// # Errors
///
/// When `to` exists already, the database can't be read or the copy can't be written.
pub async fn backup(path: &Path, to: &Path) -> anyhow::Result<()> {
    anyhow::ensure!(
        !to.try_exists()?,
        "{} exists already; name a new file",
        to.display()
    );
    let mut partial = to.as_os_str().to_owned();
    partial.push(".partial");
    let partial = Path::new(&partial);
    anyhow::ensure!(
        !partial.try_exists()?,
        "{} is there from a backup that is still running or was interrupted; name another file \
         or remove it",
        partial.display()
    );
    let mut db = SqliteConnectOptions::new()
        .filename(path)
        .read_only(true)
        .connect()
        .await
        .with_context(|| format!("opening {}", path.display()))?;
    let written = sqlx::query("VACUUM INTO ?")
        .bind(partial.to_str().context("the file's name isn't UTF-8")?)
        .execute(&mut db)
        .await
        .with_context(|| format!("copying {} to {}", path.display(), to.display()));
    let _ = db.close().await;
    if let Err(e) = written.and_then(|_| {
        std::fs::File::open(partial)?.sync_all()?;
        Ok(std::fs::rename(partial, to)?)
    }) {
        // Half a copy is no use to anyone, and may be what filled the disk.
        let _ = std::fs::remove_file(partial);
        return Err(e);
    }
    Ok(())
}

/// Starts a transaction that writes. `BEGIN IMMEDIATE` takes the write lock up front, waiting
/// out the busy timeout if another connection holds it. A plain `BEGIN` takes it at the first
/// write instead, and when another connection wrote since this one's first read, SQLite fails
/// that at once (`SQLITE_BUSY`), busy timeout or not: a 500 for someone tagging a character
/// while the Armory sync stores it.
async fn begin_write(db: &SqlitePool) -> sqlx::Result<sqlx::Transaction<'static, sqlx::Sqlite>> {
    db.begin_with("BEGIN IMMEDIATE").await
}

/// Seconds since the Unix epoch.
#[must_use]
pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

#[derive(Debug, sqlx::FromRow)]
pub struct Squad {
    pub id: String,
    pub name: String,
    #[sqlx(try_from = "String")]
    pub region: Region,
    /// The Discord webhook's path, as stored; see [`Squad::webhook`].
    discord_webhook: Option<String>,
    /// When its webhook turned out to be deleted in Discord, until someone sets up another or
    /// stops posting.
    #[sqlx(rename = "discord_webhook_deleted_at")]
    pub webhook_deleted_at: Option<i64>,
    #[sqlx(try_from = "String")]
    pub visibility: Visibility,
    /// The secret in its `/join/<token>` link; `None` for squads nobody owns yet.
    pub invite_token: Option<String>,
}

impl Squad {
    /// Where the squad's news goes on Discord, if anywhere.
    #[must_use]
    pub fn webhook(&self) -> Option<Webhook> {
        self.discord_webhook
            .as_deref()
            .and_then(|path| Webhook::from_path(path).ok())
    }
}

/// Sets (or with `None` stops) where the squad's news goes on Discord.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn set_webhook(
    db: &SqlitePool,
    squad_id: &str,
    webhook: Option<&Webhook>,
) -> anyhow::Result<()> {
    sqlx::query(
        "UPDATE squads SET discord_webhook = ?, discord_webhook_deleted_at = NULL WHERE id = ?",
    )
    .bind(webhook.map(Webhook::path))
    .bind(squad_id)
    .execute(db)
    .await?;
    Ok(())
}

/// Stops posting to a webhook that was deleted in Discord, for every squad that does, and
/// keeps when, so their pages can say so. One set in its place meanwhile stays.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn forget_webhook(db: &SqlitePool, webhook: &Webhook) -> anyhow::Result<()> {
    sqlx::query(
        "UPDATE squads SET discord_webhook = NULL, discord_webhook_deleted_at = ?
         WHERE discord_webhook = ?",
    )
    .bind(now())
    .bind(webhook.path())
    .execute(db)
    .await?;
    Ok(())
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

/// The squads with a Discord channel that have this character. One whose join is still to be
/// posted is left out: the join says how the character is then.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region))]
pub async fn discord_squads_with(
    db: &SqlitePool,
    region: Region,
    key: &str,
) -> anyhow::Result<Vec<DiscordSquad>> {
    let rows: Vec<(String, String, Option<String>, String, String, String)> = sqlx::query_as(
        "SELECT s.id, s.name, c.page_id, c.name, c.surname, s.discord_webhook
         FROM characters c JOIN squads s ON s.id = c.squad_id
         WHERE c.region = ? AND c.char_key = ? AND s.discord_webhook IS NOT NULL
           AND c.announce_join = 0
         ORDER BY s.id",
    )
    .bind(region.as_str())
    .bind(key)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|(squad_id, squad_name, page_id, name, surname, path)| {
            Some(DiscordSquad {
                webhook: Webhook::from_path(&path).ok()?,
                squad_id,
                squad_name,
                character: format!("{name} {surname}"),
                page_id: page_id.unwrap_or_default(),
            })
        })
        .collect())
}

/// A character whose joining a squad is still to be posted.
pub struct PendingJoin {
    pub character_id: i64,
    pub region: Region,
    pub char_key: String,
    /// Where its Armory fetch stands, and when the character was added.
    pub status: Status,
    pub added_at: i64,
    pub squad: DiscordSquad,
}

/// Characters added to a squad with a Discord channel whose joining isn't posted yet.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn pending_joins(db: &SqlitePool) -> anyhow::Result<Vec<PendingJoin>> {
    type Row = (
        i64,
        String,
        String,
        String,
        i64,
        String,
        String,
        String,
        String,
        Option<String>,
        Option<String>,
    );
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT c.id, c.region, c.char_key, a.status, c.added_at, s.id, s.name, c.name, c.surname,
                s.discord_webhook, c.page_id
         FROM characters c
         JOIN squads s ON s.id = c.squad_id
         JOIN armory a ON a.region = c.region AND a.char_key = c.char_key
         WHERE c.announce_join = 1
         ORDER BY c.id",
    )
    .fetch_all(db)
    .await?;
    let mut joins = Vec::new();
    for (id, region, char_key, status, added_at, squad_id, squad_name, name, surname, hook, page) in
        rows
    {
        let webhook = hook.as_deref().map(Webhook::from_path).and_then(Result::ok);
        let (Ok(region), Some(webhook)) = (Region::try_from(region), webhook) else {
            // The channel went away (or the row is odd): nothing to post any more.
            join_announced(db, id).await?;
            continue;
        };
        joins.push(PendingJoin {
            character_id: id,
            region,
            char_key,
            status: Status::parse(&status),
            added_at,
            squad: DiscordSquad {
                squad_id,
                squad_name,
                character: format!("{name} {surname}"),
                page_id: page.unwrap_or_default(),
                webhook,
            },
        });
    }
    Ok(joins)
}

/// Marks a character's joining as posted.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn join_announced(db: &SqlitePool, character_id: i64) -> anyhow::Result<()> {
    sqlx::query("UPDATE characters SET announce_join = 0 WHERE id = ?")
        .bind(character_id)
        .execute(db)
        .await?;
    Ok(())
}

/// A character as its last good fetch had it; empty when it was never found.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region))]
pub async fn armory_profile(
    db: &SqlitePool,
    region: Region,
    key: &str,
) -> anyhow::Result<Arc<Profile>> {
    Ok(load_armory(db, region.as_str(), key).await?.profile)
}

/// The ids of every item in the character's equipment snapshots: everything it was seen
/// wearing.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region))]
pub async fn worn_items(
    db: &SqlitePool,
    region: Region,
    key: &str,
) -> anyhow::Result<std::collections::HashSet<u64>> {
    let ids: Vec<i64> = sqlx::query_scalar(
        "SELECT DISTINCT json_extract(i.value, '$.item.id')
         FROM armory_snapshots s, json_each(s.body, '$.equipped_items') i
         WHERE s.region = ? AND s.char_key = ? AND s.endpoint = ?
           AND json_type(i.value, '$.item.id') = 'integer'",
    )
    .bind(region.as_str())
    .bind(key)
    .bind(Endpoint::Equipment.as_str())
    .fetch_all(db)
    .await?;
    Ok(ids
        .into_iter()
        .filter_map(|id| u64::try_from(id).ok())
        .collect())
}

/// A squad's character, found by the id in its page's URL.
pub struct CharacterRef {
    pub id: i64,
    pub region: Region,
    pub key: String,
    /// When the squad added it; its page shows nothing from before.
    pub added_at: i64,
    /// Snapshots from before this are too old to say how it was when it was added; 0 when all
    /// of them count.
    pub history_from: i64,
}

/// The squad's character with this page id; nothing for one the squad doesn't have.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn character_by_page(
    db: &SqlitePool,
    squad_id: &str,
    page_id: &str,
) -> anyhow::Result<Option<CharacterRef>> {
    let row: Option<(i64, String, String, i64, i64)> = sqlx::query_as(
        "SELECT id, region, char_key, added_at, COALESCE(history_from, 0) FROM characters
         WHERE squad_id = ? AND page_id = ?",
    )
    .bind(squad_id)
    .bind(page_id)
    .fetch_optional(db)
    .await?;
    Ok(row.and_then(|(id, region, key, added_at, history_from)| {
        Some(CharacterRef {
            id,
            region: Region::try_from(region).ok()?,
            key,
            added_at,
            history_from,
        })
    }))
}

/// A character's snapshots that tell its history, each oldest first with when it was
/// fetched: levels, equipment and professions. `from` is where a squad's history of it starts
/// (see [`CharacterRef::history_from`]).
pub struct CharacterSnapshots {
    pub from: i64,
    pub levels: Vec<(i64, u64)>,
    pub equipment: Vec<(i64, Vec<zesquad_core::armory::Item>)>,
    pub professions: Vec<(i64, Vec<zesquad_core::armory::Profession>)>,
}

/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region))]
pub async fn character_snapshots(
    db: &SqlitePool,
    region: Region,
    key: &str,
    from: i64,
) -> anyhow::Result<CharacterSnapshots> {
    // The summary changes at every login, so only its level is read, and only when it changed;
    // the first from `from` on always counts, as that's the level it starts at.
    let levels: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT fetched_at, level FROM (
             SELECT id, fetched_at, json_extract(body, '$.level') AS level,
                    lag(json_extract(body, '$.level'))
                        OVER (PARTITION BY fetched_at >= ?4 ORDER BY id) AS was
             FROM armory_snapshots WHERE region = ?1 AND char_key = ?2 AND endpoint = ?3
         ) WHERE typeof(level) = 'integer' AND level IS NOT was ORDER BY id",
    )
    .bind(region.as_str())
    .bind(key)
    .bind(Endpoint::Summary.as_str())
    .bind(from)
    .fetch_all(db)
    .await?;
    let documents = |endpoint: Endpoint| async move {
        let rows: Vec<(i64, String)> = sqlx::query_as(
            "SELECT fetched_at, body FROM armory_snapshots
             WHERE region = ? AND char_key = ? AND endpoint = ? ORDER BY id",
        )
        .bind(region.as_str())
        .bind(key)
        .bind(endpoint.as_str())
        .fetch_all(db)
        .await?;
        anyhow::Ok(
            rows.into_iter()
                .filter_map(|(at, body)| {
                    let mut docs = Documents::default();
                    docs.set(endpoint, serde_json::from_str(&body).ok()?);
                    Some((at, Profile::from_documents(&docs)))
                })
                .collect::<Vec<_>>(),
        )
    };
    Ok(CharacterSnapshots {
        from,
        levels: levels
            .into_iter()
            .filter_map(|(at, level)| Some((at, u64::try_from(level).ok()?)))
            .collect(),
        equipment: documents(Endpoint::Equipment)
            .await?
            .into_iter()
            .map(|(at, p)| (at, p.gear))
            .collect(),
        professions: documents(Endpoint::Professions)
            .await?
            .into_iter()
            .map(|(at, p)| (at, p.professions))
            .collect(),
    })
}

/// Keeps a character's render (cropped) unless it's the same as the last one kept.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region))]
pub async fn store_render(
    db: &SqlitePool,
    region: Region,
    key: &str,
    level: Option<u64>,
    png: &[u8],
) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO armory_renders (region, char_key, fetched_at, level, png)
         SELECT ?1, ?2, ?3, ?4, ?5
         WHERE ?5 IS NOT (
             SELECT png FROM armory_renders WHERE region = ?1 AND char_key = ?2
             ORDER BY id DESC LIMIT 1
         )",
    )
    .bind(region.as_str())
    .bind(key)
    .bind(now())
    .bind(level.and_then(|l| i64::try_from(l).ok()))
    .bind(png)
    .execute(db)
    .await?;
    Ok(())
}

/// A character whose render is behind (see `render_waits`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderWait {
    pub since: i64,
    pub until: i64,
    pub last_modified: Option<String>,
}

/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region))]
pub async fn render_wait(
    db: &SqlitePool,
    region: Region,
    key: &str,
) -> anyhow::Result<Option<RenderWait>> {
    let row: Option<(i64, i64, Option<String>)> = sqlx::query_as(
        "SELECT since, until, last_modified FROM render_waits WHERE region = ? AND char_key = ?",
    )
    .bind(region.as_str())
    .bind(key)
    .fetch_optional(db)
    .await?;
    Ok(row.map(|(since, until, last_modified)| RenderWait {
        since,
        until,
        last_modified,
    }))
}

/// Starts or updates a character's wait for its render.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region))]
pub async fn wait_for_render(
    db: &SqlitePool,
    region: Region,
    key: &str,
    wait: &RenderWait,
) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO render_waits (region, char_key, since, until, last_modified)
         VALUES (?, ?, ?, ?, ?)
         ON CONFLICT (region, char_key) DO UPDATE SET
             since = excluded.since, until = excluded.until,
             last_modified = excluded.last_modified",
    )
    .bind(region.as_str())
    .bind(key)
    .bind(wait.since)
    .bind(wait.until)
    .bind(wait.last_modified.as_deref())
    .execute(db)
    .await?;
    Ok(())
}

/// Ends a character's wait for its render, which came, handing back the cards to edit.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region))]
pub async fn end_render_wait(
    db: &SqlitePool,
    region: Region,
    key: &str,
) -> anyhow::Result<Vec<StaleCard>> {
    let mut tx = begin_write(db).await?;
    sqlx::query("DELETE FROM render_waits WHERE region = ? AND char_key = ?")
        .bind(region.as_str())
        .bind(key)
        .execute(&mut *tx)
        .await?;
    let rows: Vec<(String, String, String)> = sqlx::query_as(
        "DELETE FROM stale_cards WHERE region = ? AND char_key = ?
         RETURNING webhook, message_id, body",
    )
    .bind(region.as_str())
    .bind(key)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(rows
        .into_iter()
        .filter_map(|(webhook, message_id, body)| {
            Some(StaleCard {
                webhook: Webhook::from_path(&webhook).ok()?,
                message_id,
                body: serde_json::from_str(&body).ok()?,
            })
        })
        .collect())
}

/// A Discord card posted with a render that was behind.
pub struct StaleCard {
    pub webhook: Webhook,
    pub message_id: String,
    /// The JSON it was posted with.
    pub body: Value,
}

/// Remembers a card posted while the character's render was behind.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region))]
pub async fn remember_stale_card(
    db: &SqlitePool,
    region: Region,
    key: &str,
    webhook: &Webhook,
    message_id: &str,
    body: &Value,
) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO stale_cards (region, char_key, webhook, message_id, body)
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind(region.as_str())
    .bind(key)
    .bind(webhook.path())
    .bind(message_id)
    .bind(body.to_string())
    .execute(db)
    .await?;
    Ok(())
}

/// Ends the waits for a render whose time is up, and drops the cards nothing will edit any more:
/// those whose character isn't waiting, and those posted to a webhook no squad uses now (the
/// squad was deleted or stopped posting), so its token isn't kept.
///
/// A card is only remembered for a character that was already waiting when it was posted, so
/// none is dropped for being early.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn forget_stale_cards(db: &SqlitePool) -> anyhow::Result<()> {
    let mut tx = begin_write(db).await?;
    sqlx::query("DELETE FROM render_waits WHERE until < ?")
        .bind(now())
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "DELETE FROM stale_cards
         WHERE NOT EXISTS (SELECT 1 FROM squads s WHERE s.discord_webhook = stale_cards.webhook)
            OR NOT EXISTS (SELECT 1 FROM render_waits w
                           WHERE w.region = stale_cards.region
                             AND w.char_key = stale_cards.char_key)",
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// A kept render, without its picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Render {
    pub id: i64,
    pub fetched_at: i64,
    pub level: Option<i64>,
}

/// The renders kept of a character, newest first.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region))]
pub async fn renders(db: &SqlitePool, region: Region, key: &str) -> anyhow::Result<Vec<Render>> {
    let rows: Vec<(i64, i64, Option<i64>)> = sqlx::query_as(
        "SELECT id, fetched_at, level FROM armory_renders
         WHERE region = ? AND char_key = ? ORDER BY id DESC",
    )
    .bind(region.as_str())
    .bind(key)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, fetched_at, level)| Render {
            id,
            fetched_at,
            level,
        })
        .collect())
}

/// A kept render's PNG: the one with `id`, or the newest with none.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region))]
pub async fn render_png(
    db: &SqlitePool,
    region: Region,
    key: &str,
    id: Option<i64>,
) -> anyhow::Result<Option<Vec<u8>>> {
    Ok(sqlx::query_scalar(
        "SELECT png FROM armory_renders
         WHERE region = ?1 AND char_key = ?2 AND (?3 IS NULL OR id = ?3)
         ORDER BY id DESC LIMIT 1",
    )
    .bind(region.as_str())
    .bind(key)
    .bind(id)
    .fetch_optional(db)
    .await?)
}

/// Starts a squad. With an `owner` (accounts on), it's theirs, unlisted, with an invite link;
/// without, it's `open` as squads were before accounts.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region))]
pub async fn create_squad(
    db: &SqlitePool,
    name: &SquadName,
    region: Region,
    owner: Option<i64>,
) -> anyhow::Result<String> {
    let id = zesquad_core::squad_id::encode(uuid::Uuid::new_v4().as_u128());
    let now = now();
    let mut tx = begin_write(db).await?;
    let (visibility, token) = match owner {
        Some(_) => (Visibility::Unlisted, Some(invite_token())),
        None => (Visibility::Open, None),
    };
    sqlx::query(
        "INSERT INTO squads (id, name, region, created_at, visibility, invite_token)
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(name.as_str())
    .bind(region.as_str())
    .bind(now)
    .bind(visibility.as_str())
    .bind(token)
    .execute(&mut *tx)
    .await?;
    if let Some(owner) = owner {
        sqlx::query(
            "INSERT INTO squad_members (squad_id, user_id, role, joined_at) VALUES (?, ?, 'owner', ?)",
        )
        .bind(&id)
        .bind(owner)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(id)
}

/// A new invite token: as random as a session token, and as long.
fn invite_token() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn squad(db: &SqlitePool, id: &str) -> anyhow::Result<Option<Squad>> {
    Ok(sqlx::query_as(
        "SELECT id, name, region, discord_webhook, discord_webhook_deleted_at, visibility,
                invite_token
             FROM squads WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(db)
    .await?)
}

/// The squad an invite token is for.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn squad_by_invite(db: &SqlitePool, token: &str) -> anyhow::Result<Option<Squad>> {
    Ok(sqlx::query_as(
        "SELECT id, name, region, discord_webhook, discord_webhook_deleted_at, visibility,
                invite_token
         FROM squads WHERE invite_token = ?",
    )
    .bind(token)
    .fetch_optional(db)
    .await?)
}

/// Makes `user_id` a member of the squad this invite token is for at this very moment. `false`
/// when nothing changed: they're in it already, or the token was reset just now.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn join(db: &SqlitePool, token: &str, user_id: i64) -> anyhow::Result<bool> {
    let joined = sqlx::query(
        "INSERT INTO squad_members (squad_id, user_id, role, joined_at)
         SELECT id, ?, 'member', ? FROM squads WHERE invite_token = ?
         ON CONFLICT DO NOTHING",
    )
    .bind(user_id)
    .bind(now())
    .bind(token)
    .execute(db)
    .await?
    .rows_affected()
        == 1;
    Ok(joined)
}

/// Makes `user_id` the owner of an `open` squad (one from before accounts): it turns unlisted
/// and gets an invite token. `false` when it isn't open (any more): someone was first.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn claim(db: &SqlitePool, squad_id: &str, user_id: i64) -> anyhow::Result<bool> {
    let mut tx = begin_write(db).await?;
    let claimed = sqlx::query(
        "UPDATE squads SET visibility = 'unlisted', invite_token = ?
         WHERE id = ? AND visibility = 'open'",
    )
    .bind(invite_token())
    .bind(squad_id)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        == 1;
    if claimed {
        sqlx::query(
            "INSERT INTO squad_members (squad_id, user_id, role, joined_at) VALUES (?, ?, 'owner', ?)",
        )
        .bind(squad_id)
        .bind(user_id)
        .bind(now())
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(claimed)
}

/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn set_visibility(
    db: &SqlitePool,
    squad_id: &str,
    visibility: Visibility,
) -> anyhow::Result<()> {
    sqlx::query("UPDATE squads SET visibility = ? WHERE id = ?")
        .bind(visibility.as_str())
        .bind(squad_id)
        .execute(db)
        .await?;
    Ok(())
}

/// Gives a squad a new invite token; the old one stops working.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn reset_invite(db: &SqlitePool, squad_id: &str) -> anyhow::Result<()> {
    sqlx::query("UPDATE squads SET invite_token = ? WHERE id = ?")
        .bind(invite_token())
        .bind(squad_id)
        .execute(db)
        .await?;
    Ok(())
}

/// `user_id`'s role in a squad; `None` when they aren't in it.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn role(db: &SqlitePool, squad_id: &str, user_id: i64) -> anyhow::Result<Option<Role>> {
    let role: Option<String> =
        sqlx::query_scalar("SELECT role FROM squad_members WHERE squad_id = ? AND user_id = ?")
            .bind(squad_id)
            .bind(user_id)
            .fetch_optional(db)
            .await?;
    Ok(role.map(Role::try_from).transpose()?)
}

/// Someone logged in.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct User {
    pub id: i64,
    pub battletag: String,
}

/// Stores who Battle.net says someone is (a new user, or a new BattleTag) and returns them.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn upsert_user(
    db: &SqlitePool,
    identity: &zesquad_core::account::Identity,
) -> anyhow::Result<User> {
    let now = now();
    Ok(sqlx::query_as(
        "INSERT INTO users (bnet_id, battletag, created_at, seen_at) VALUES (?, ?, ?, ?)
         ON CONFLICT (bnet_id) DO UPDATE SET battletag = excluded.battletag, seen_at = excluded.seen_at
         RETURNING id, battletag",
    )
    .bind(&identity.id)
    .bind(&identity.battletag)
    .bind(now)
    .bind(now)
    .fetch_one(db)
    .await?)
}

/// Starts a session, and clears out expired ones while at it.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn create_session(
    db: &SqlitePool,
    user_id: i64,
    token_hash: &str,
    expires_at: i64,
) -> anyhow::Result<()> {
    let now = now();
    sqlx::query("DELETE FROM sessions WHERE expires_at <= ?")
        .bind(now)
        .execute(db)
        .await?;
    sqlx::query(
        "INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES (?, ?, ?, ?)",
    )
    .bind(token_hash)
    .bind(user_id)
    .bind(now)
    .bind(expires_at)
    .execute(db)
    .await?;
    Ok(())
}

/// The user of a session that hasn't expired, and when it expires.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn session_user(
    db: &SqlitePool,
    token_hash: &str,
) -> anyhow::Result<Option<(User, i64)>> {
    let row: Option<(i64, String, i64)> = sqlx::query_as(
        "SELECT u.id, u.battletag, s.expires_at FROM sessions s JOIN users u ON u.id = s.user_id
         WHERE s.token_hash = ? AND s.expires_at > ?",
    )
    .bind(token_hash)
    .bind(now())
    .fetch_optional(db)
    .await?;
    Ok(row.map(|(id, battletag, expires)| (User { id, battletag }, expires)))
}

/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn extend_session(
    db: &SqlitePool,
    token_hash: &str,
    expires_at: i64,
) -> anyhow::Result<()> {
    sqlx::query("UPDATE sessions SET expires_at = ? WHERE token_hash = ?")
        .bind(expires_at)
        .bind(token_hash)
        .execute(db)
        .await?;
    Ok(())
}

/// When `user_id` first logged in.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn user_created(db: &SqlitePool, user_id: i64) -> anyhow::Result<i64> {
    Ok(
        sqlx::query_scalar("SELECT created_at FROM users WHERE id = ?")
            .bind(user_id)
            .fetch_one(db)
            .await?,
    )
}

/// Ends every session of `user_id`.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn delete_sessions(db: &SqlitePool, user_id: i64) -> anyhow::Result<()> {
    sqlx::query("DELETE FROM sessions WHERE user_id = ?")
        .bind(user_id)
        .execute(db)
        .await?;
    Ok(())
}

/// A squad someone owns, and who gets it when they delete their account.
#[derive(Debug, sqlx::FromRow)]
pub struct Inheritance {
    pub squad_id: String,
    pub name: String,
    /// The member who's been in longest; `None`: nobody else, so the squad goes too.
    pub heir: Option<i64>,
    pub heir_battletag: Option<String>,
}

/// What happens to the squads `user_id` owns when they delete their account.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn inheritances<'e>(
    db: impl sqlx::SqliteExecutor<'e>,
    user_id: i64,
) -> anyhow::Result<Vec<Inheritance>> {
    Ok(sqlx::query_as(
        "SELECT s.id AS squad_id, s.name,
                h.user_id AS heir, (SELECT battletag FROM users WHERE id = h.user_id) AS heir_battletag
         FROM squad_members o JOIN squads s ON s.id = o.squad_id
         LEFT JOIN squad_members h ON h.rowid = (
             SELECT rowid FROM squad_members
             WHERE squad_id = o.squad_id AND user_id != o.user_id
             ORDER BY joined_at, rowid LIMIT 1)
         WHERE o.user_id = ? AND o.role = 'owner'
         ORDER BY s.name",
    )
    .bind(user_id)
    .fetch_all(db)
    .await?)
}

/// Deletes a user and, through the foreign keys, everything that hangs off them. Squads they
/// own go to the member who's been in longest; squads with nobody else in them are deleted.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn delete_user(db: &SqlitePool, user_id: i64) -> anyhow::Result<()> {
    let mut tx = begin_write(db).await?;
    let owned = inheritances(&mut *tx, user_id).await?;
    // Out of every squad first, so each can have its new owner.
    sqlx::query("DELETE FROM squad_members WHERE user_id = ?")
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    for squad in owned {
        if let Some(heir) = squad.heir {
            sqlx::query(
                "UPDATE squad_members SET role = 'owner' WHERE squad_id = ? AND user_id = ?",
            )
            .bind(&squad.squad_id)
            .bind(heir)
            .execute(&mut *tx)
            .await?;
        } else {
            sqlx::query("DELETE FROM squads WHERE id = ?")
                .bind(&squad.squad_id)
                .execute(&mut *tx)
                .await?;
        }
    }
    sqlx::query("DELETE FROM users WHERE id = ?")
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// Someone in a squad, as the members list shows them.
#[derive(Debug, sqlx::FromRow)]
pub struct SquadMember {
    pub user_id: i64,
    pub battletag: String,
    #[sqlx(try_from = "String")]
    pub role: Role,
    pub joined_at: i64,
}

/// A squad's members: the owner, then the rest in the order they joined.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn squad_members(db: &SqlitePool, squad_id: &str) -> anyhow::Result<Vec<SquadMember>> {
    Ok(sqlx::query_as(
        "SELECT m.user_id, u.battletag, m.role, m.joined_at
         FROM squad_members m JOIN users u ON u.id = m.user_id
         WHERE m.squad_id = ? ORDER BY m.role = 'owner' DESC, m.joined_at, m.rowid",
    )
    .bind(squad_id)
    .fetch_all(db)
    .await?)
}

/// A member (never the owner) leaves a squad.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn leave(db: &SqlitePool, squad_id: &str, user_id: i64) -> anyhow::Result<()> {
    sqlx::query("DELETE FROM squad_members WHERE squad_id = ? AND user_id = ? AND role = 'member'")
        .bind(squad_id)
        .bind(user_id)
        .execute(db)
        .await?;
    Ok(())
}

/// Takes a member (never the owner) out of a squad, and gives the squad a new invite token:
/// they saw the old one as a member, and could otherwise just join again.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn remove_member(db: &SqlitePool, squad_id: &str, user_id: i64) -> anyhow::Result<()> {
    let mut tx = begin_write(db).await?;
    let removed = sqlx::query(
        "DELETE FROM squad_members WHERE squad_id = ? AND user_id = ? AND role = 'member'",
    )
    .bind(squad_id)
    .bind(user_id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if removed > 0 {
        sqlx::query("UPDATE squads SET invite_token = ? WHERE id = ?")
            .bind(invite_token())
            .bind(squad_id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Deletes a squad and, through the foreign keys, its characters, tags, colours and members.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn delete_squad(db: &SqlitePool, squad_id: &str) -> anyhow::Result<()> {
    sqlx::query("DELETE FROM squads WHERE id = ?")
        .bind(squad_id)
        .execute(db)
        .await?;
    Ok(())
}

/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn delete_session(db: &SqlitePool, token_hash: &str) -> anyhow::Result<()> {
    sqlx::query("DELETE FROM sessions WHERE token_hash = ?")
        .bind(token_hash)
        .execute(db)
        .await?;
    Ok(())
}

/// A squad as listed on the front page.
#[derive(Debug, sqlx::FromRow)]
pub struct SquadSummary {
    pub id: String,
    pub name: String,
    pub characters: i64,
    #[sqlx(try_from = "String")]
    pub visibility: Visibility,
    /// Your role in it, for the squads you're in.
    #[sqlx(default)]
    pub role: Option<String>,
}

impl SquadSummary {
    #[must_use]
    pub fn is_owner(&self) -> bool {
        self.role.as_deref() == Some(Role::Owner.as_str())
    }
}

/// A squad on the public list.
#[derive(Debug, sqlx::FromRow)]
pub struct PublicSquad {
    pub id: String,
    pub name: String,
    #[sqlx(try_from = "String")]
    pub region: Region,
    pub characters: i64,
}

/// Public squads whose name contains `search` (as tidied by `zesquad_core::items::search`),
/// any case, or all of them without one: `limit` of them by name, after skipping `offset`, and
/// how many there are in all.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn public_squads(
    db: &SqlitePool,
    search: Option<&str>,
    limit: u32,
    offset: u64,
) -> anyhow::Result<(Vec<PublicSquad>, u64)> {
    let pattern = search.map_or_else(|| "%".to_owned(), zesquad_core::items::contains_pattern);
    let total: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM squads WHERE visibility = 'public' AND name LIKE ? ESCAPE '\\'",
    )
    .bind(&pattern)
    .fetch_one(db)
    .await?;
    let squads = sqlx::query_as(
        "SELECT s.id, s.name, s.region,
                (SELECT COUNT(*) FROM characters c WHERE c.squad_id = s.id) AS characters
         FROM squads s WHERE s.visibility = 'public' AND s.name LIKE ? ESCAPE '\\'
         ORDER BY s.name COLLATE NOCASE, s.id LIMIT ? OFFSET ?",
    )
    .bind(&pattern)
    .bind(limit)
    .bind(i64::try_from(offset).unwrap_or(i64::MAX))
    .fetch_all(db)
    .await?;
    Ok((squads, uint(total)))
}

/// The squads `user_id` is in, the latest joined first.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn member_squads(db: &SqlitePool, user_id: i64) -> anyhow::Result<Vec<SquadSummary>> {
    Ok(sqlx::query_as(
        "SELECT s.id, s.name, s.visibility, m.role,
                (SELECT COUNT(*) FROM characters c WHERE c.squad_id = s.id) AS characters
         FROM squad_members m JOIN squads s ON s.id = m.squad_id
         WHERE m.user_id = ? ORDER BY m.joined_at DESC, s.name",
    )
    .bind(user_id)
    .fetch_all(db)
    .await?)
}

/// The squads with these ids that exist, in the order given.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn squad_summaries(db: &SqlitePool, ids: &[String]) -> anyhow::Result<Vec<SquadSummary>> {
    let mut found: Vec<SquadSummary> = sqlx::query_as(
        "SELECT s.id, s.name, s.visibility,
                (SELECT COUNT(*) FROM characters c WHERE c.squad_id = s.id) AS characters
         FROM squads s WHERE s.id IN (SELECT value FROM json_each(?))",
    )
    .bind(serde_json::to_string(ids)?)
    .fetch_all(db)
    .await?;
    found.sort_by_key(|s| ids.iter().position(|id| *id == s.id));
    Ok(found)
}

/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn rename_squad(db: &SqlitePool, id: &str, name: &SquadName) -> anyhow::Result<()> {
    sqlx::query("UPDATE squads SET name = ? WHERE id = ?")
        .bind(name.as_str())
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

/// Adds a character to a squad and queues its Armory fetch. `false` if it's already there.
///
/// # Errors
///
/// On database errors, and for more than [`MAX_TAGS`] tags, which `parse_tags` never gives.
#[tracing::instrument(skip_all, fields(%region))]
pub async fn add_character(
    db: &SqlitePool,
    squad_id: &str,
    region: Region,
    character: &CharacterName,
    tags: &[Tag],
    announce: bool,
) -> anyhow::Result<bool> {
    anyhow::ensure!(tags.len() <= MAX_TAGS, "too many tags");
    let mut tx = begin_write(db).await?;
    let inserted = sqlx::query(
        "INSERT INTO characters
             (squad_id, region, name, surname, char_key, added_at, announce_join, page_id)
         VALUES (?, ?, ?, ?, ?, ?, ?, lower(hex(randomblob(8)))) ON CONFLICT DO NOTHING",
    )
    .bind(squad_id)
    .bind(region.as_str())
    .bind(character.name())
    .bind(character.surname())
    .bind(character.key())
    .bind(now())
    .bind(announce)
    .execute(&mut *tx)
    .await?;
    if inserted.rows_affected() == 0 {
        return Ok(false);
    }
    let id = inserted.last_insert_rowid();
    for tag in tags {
        insert_tag(&mut tx, id, tag).await?;
    }
    follow(&mut tx, id).await?;
    tx.commit().await?;
    Ok(true)
}

/// Queues a character that was just added, or got another name, for the Armory. If no other
/// squad has it, what's stored is from whenever one last had: that's forgotten, so the first
/// answer isn't taken for news (the snapshots stay). Until there is that answer nothing says
/// how the character is now, so the squad's history of it starts there too.
async fn follow(tx: &mut sqlx::SqliteConnection, character_id: i64) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO armory (region, char_key)
         SELECT region, char_key FROM characters WHERE id = ?1
         ON CONFLICT DO UPDATE SET
             status = 'pending', fetched_at = NULL, answered_at = NULL, error = NULL
         WHERE NOT EXISTS (SELECT 1 FROM characters c
             WHERE (c.region, c.char_key) = (armory.region, armory.char_key) AND c.id != ?1)",
    )
    .bind(character_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "DELETE FROM armory_documents WHERE (region, char_key) =
             (SELECT a.region, a.char_key FROM armory a JOIN characters c USING (region, char_key)
              WHERE c.id = ? AND a.fetched_at IS NULL)",
    )
    .bind(character_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE characters SET history_from = (SELECT characters.added_at FROM armory a
             WHERE (a.region, a.char_key) = (characters.region, characters.char_key)
               AND a.answered_at IS NULL)
         WHERE id = ?",
    )
    .bind(character_id)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// Gives a squad's character another name, keeping its tags and page, and queues the new name
/// for the Armory; it counts as added now. `false` when the squad already has a character by
/// that name.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn rename_character(
    db: &SqlitePool,
    squad_id: &str,
    id: i64,
    character: &CharacterName,
) -> anyhow::Result<bool> {
    let mut tx = begin_write(db).await?;
    let before: Option<String> =
        sqlx::query_scalar("SELECT char_key FROM characters WHERE squad_id = ? AND id = ?")
            .bind(squad_id)
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    let renamed = sqlx::query(
        "UPDATE characters SET name = ?, surname = ?, char_key = ?, added_at = ?
         WHERE squad_id = ? AND id = ?",
    )
    .bind(character.name())
    .bind(character.surname())
    .bind(character.key())
    .bind(now())
    .bind(squad_id)
    .bind(id)
    .execute(&mut *tx)
    .await;
    match renamed {
        Err(sqlx::Error::Database(e)) if e.is_unique_violation() => return Ok(false),
        other => other?,
    };
    // Only spelled in other capitals, it's the same character.
    if before.is_some_and(|key| key != character.key()) {
        follow(&mut tx, id).await?;
    }
    tx.commit().await?;
    Ok(true)
}

/// Tags a character. `false` when that would be new tags beyond [`MAX_TAGS`]: roll back then.
/// One that has more from before there was a limit keeps them.
async fn insert_tags(
    tx: &mut sqlx::SqliteConnection,
    character_id: i64,
    tags: &[Tag],
) -> anyhow::Result<bool> {
    let mut added = false;
    for tag in tags {
        added |= insert_tag(tx, character_id, tag).await?;
    }
    if !added {
        return Ok(true);
    }
    let total: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM character_tags WHERE character_id = ?")
            .bind(character_id)
            .fetch_one(tx)
            .await?;
    Ok(usize::try_from(total)? <= MAX_TAGS)
}

/// `false` when the character has the tag already.
async fn insert_tag(
    tx: &mut sqlx::SqliteConnection,
    character_id: i64,
    tag: &Tag,
) -> anyhow::Result<bool> {
    // A tag the squad already has keeps the spelling it was first given, everywhere.
    let inserted = sqlx::query(
        "INSERT INTO character_tags (character_id, tag_key, label)
         VALUES (?1, ?2, COALESCE(
             (SELECT t.label FROM character_tags t JOIN characters c ON c.id = t.character_id
              WHERE t.tag_key = ?2
                AND c.squad_id = (SELECT squad_id FROM characters WHERE id = ?1)
              ORDER BY t.rowid LIMIT 1),
             ?3))
         ON CONFLICT DO NOTHING",
    )
    .bind(character_id)
    .bind(tag.key())
    .bind(tag.label())
    .execute(tx)
    .await?;
    Ok(inserted.rows_affected() > 0)
}

/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn remove_character(db: &SqlitePool, squad_id: &str, id: i64) -> anyhow::Result<()> {
    sqlx::query("DELETE FROM characters WHERE squad_id = ? AND id = ?")
        .bind(squad_id)
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

/// Tags a character, if it's in the squad. `false`, and none added, when it would then have
/// more than [`MAX_TAGS`].
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn add_tags(
    db: &SqlitePool,
    squad_id: &str,
    id: i64,
    tags: &[Tag],
) -> anyhow::Result<bool> {
    let mut tx = begin_write(db).await?;
    let in_squad: Option<i64> =
        sqlx::query_scalar("SELECT id FROM characters WHERE squad_id = ? AND id = ?")
            .bind(squad_id)
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    if in_squad.is_some() && !insert_tags(&mut tx, id, tags).await? {
        return Ok(false);
    }
    tx.commit().await?;
    Ok(true)
}

/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn remove_tag(
    db: &SqlitePool,
    squad_id: &str,
    id: i64,
    tag_key: &str,
) -> anyhow::Result<()> {
    sqlx::query(
        "DELETE FROM character_tags WHERE tag_key = ? AND character_id =
           (SELECT id FROM characters WHERE squad_id = ? AND id = ?)",
    )
    .bind(tag_key)
    .bind(squad_id)
    .bind(id)
    .execute(db)
    .await?;
    Ok(())
}

/// Marks a squad member's Armory data for fetching as soon as possible.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn request_refresh(db: &SqlitePool, squad_id: &str, id: i64) -> anyhow::Result<()> {
    sqlx::query(
        "UPDATE armory SET status = 'pending' WHERE (region, char_key) =
           (SELECT region, char_key FROM characters WHERE squad_id = ? AND id = ?)",
    )
    .bind(squad_id)
    .bind(id)
    .execute(db)
    .await?;
    Ok(())
}

/// A squad member with tags and whatever the Armory said.
#[derive(Debug)]
pub struct Member {
    pub id: i64,
    /// The id in its page's URL (see [`character_by_page`]).
    pub page_id: String,
    pub name: String,
    pub surname: String,
    /// `(label, key)`.
    pub tags: Vec<(String, String)>,
    pub status: Status,
    /// When the Armory was last asked, and when it last sent the details in `armory`.
    pub fetched_at: Option<i64>,
    pub answered_at: Option<i64>,
    pub armory: Armory,
}

/// What the stored Armory documents of a character add up to. Cheap to clone.
#[derive(Debug, Default, Clone)]
pub struct Armory {
    pub profile: Arc<Profile>,
    /// The Armory has answered for this character (kept when it later fails or says 404).
    pub answered: bool,
}

/// Parsed documents by `(region, key)`, with the `fetched_at` and status they were parsed
/// for, so a render (every 3s while polling) only reads and parses documents stored since the
/// last one.
pub struct Cache<T>(Mutex<HashMap<(String, String), (Version, T)>>);

impl<T> Default for Cache<T> {
    fn default() -> Self {
        Self(Mutex::default())
    }
}

/// Parsed Armory documents by character. One entry per character ever shown; a character is
/// a few KB parsed.
pub type ArmoryCache = Cache<Armory>;

/// `fetched_at`, in seconds, the status and, for a character, `answered_at`: that one goes when
/// its data expires, which is no fetch.
type Version = (i64, Option<String>, Option<i64>);

impl<T: Clone> Cache<T> {
    fn get(&self, key: &(String, String), version: &Version) -> Option<T> {
        let cache = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cache
            .get(key)
            .filter(|(v, _)| v == version)
            .map(|(_, armory)| armory.clone())
    }

    /// Keeps what was parsed, for a page asked for at `asked`. Not while the second of the
    /// fetch isn't over: another one in it would have the same version, and never show.
    fn put(&self, key: (String, String), version: Version, asked: i64, value: T) {
        if version.0 >= asked {
            return;
        }
        let mut cache = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cache.insert(key, (version, value));
    }
}

#[derive(sqlx::FromRow)]
struct MemberRow {
    id: i64,
    page_id: Option<String>,
    name: String,
    surname: String,
    region: String,
    char_key: String,
    status: Option<String>,
    fetched_at: Option<i64>,
    answered_at: Option<i64>,
}

/// The squad's members in the order they were added. Filtering by tag happens after, since
/// some tags come from the Armory data.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn members(
    db: &SqlitePool,
    cache: &ArmoryCache,
    squad_id: &str,
) -> anyhow::Result<Vec<Member>> {
    let asked = now();
    let rows: Vec<MemberRow> = sqlx::query_as(
        "SELECT c.id, c.page_id, c.name, c.surname, c.region, c.char_key, a.status, a.fetched_at,
                a.answered_at
         FROM characters c LEFT JOIN armory a USING (region, char_key)
         WHERE c.squad_id = ? ORDER BY c.added_at, c.id",
    )
    .bind(squad_id)
    .fetch_all(db)
    .await?;

    let tags: Vec<(i64, String, String)> = sqlx::query_as(
        "SELECT t.character_id, t.label, t.tag_key FROM character_tags t
         JOIN characters c ON c.id = t.character_id WHERE c.squad_id = ? ORDER BY t.tag_key",
    )
    .bind(squad_id)
    .fetch_all(db)
    .await?;
    let mut tags_by_member: BTreeMap<i64, Vec<(String, String)>> = BTreeMap::new();
    for (id, label, key) in tags {
        tags_by_member.entry(id).or_default().push((label, key));
    }

    let mut members = Vec::with_capacity(rows.len());
    for r in rows {
        let armory = match r.fetched_at {
            // Never fetched, so nothing stored.
            None => Armory::default(),
            Some(at) => {
                let key = (r.region, r.char_key);
                let version = (at, r.status.clone(), r.answered_at);
                if let Some(armory) = cache.get(&key, &version) {
                    armory
                } else {
                    let armory = load_armory(db, &key.0, &key.1).await?;
                    cache.put(key, version, asked, armory.clone());
                    armory
                }
            }
        };
        members.push(Member {
            tags: tags_by_member.remove(&r.id).unwrap_or_default(),
            armory,
            status: Status::parse(r.status.as_deref().unwrap_or_default()),
            id: r.id,
            page_id: r.page_id.unwrap_or_default(),
            name: r.name,
            surname: r.surname,
            fetched_at: r.fetched_at,
            answered_at: r.answered_at,
        });
    }
    Ok(members)
}

/// The level each of a squad's characters had at `since`, or when the squad added it if
/// that's later, by character id: from the last summary snapshot before then, else the first
/// from then on (seconds are coarse: a refresh in the second it was added comes after).
/// Snapshots from before its history starts don't count (see [`CharacterRef::history_from`]).
/// Characters without a level snapshot are left out.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn levels_since(
    db: &SqlitePool,
    squad_id: &str,
    since: i64,
) -> anyhow::Result<HashMap<i64, u64>> {
    let rows: Vec<(i64, Option<i64>)> = sqlx::query_as(
        "SELECT c.id, COALESCE(
             (SELECT json_extract(s.body, '$.level') FROM armory_snapshots s
              WHERE s.region = c.region AND s.char_key = c.char_key AND s.endpoint = ?2
                AND s.fetched_at < max(?3, c.added_at)
                AND s.fetched_at >= COALESCE(c.history_from, 0)
              ORDER BY s.id DESC LIMIT 1),
             (SELECT json_extract(s.body, '$.level') FROM armory_snapshots s
              WHERE s.region = c.region AND s.char_key = c.char_key AND s.endpoint = ?2
                AND s.fetched_at >= max(?3, c.added_at)
              ORDER BY s.id LIMIT 1))
         FROM characters c WHERE c.squad_id = ?1",
    )
    .bind(squad_id)
    .bind(Endpoint::Summary.as_str())
    .bind(since)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|(id, level)| Some((id, u64::try_from(level?).ok()?)))
        .collect())
}

/// One of a character's stored Armory documents, parsed; nothing if there's none or it
/// doesn't parse.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region))]
pub async fn armory_document(
    db: &SqlitePool,
    region: Region,
    key: &str,
    endpoint: Endpoint,
) -> anyhow::Result<Option<Value>> {
    let body: Option<String> = sqlx::query_scalar(
        "SELECT body FROM armory_documents WHERE region = ? AND char_key = ? AND endpoint = ?",
    )
    .bind(region.as_str())
    .bind(key)
    .bind(endpoint.as_str())
    .fetch_optional(db)
    .await?;
    Ok(body.and_then(|b| serde_json::from_str(&b).ok()))
}

/// Reads and parses one character's stored Armory documents.
async fn load_armory(db: &SqlitePool, region: &str, key: &str) -> anyhow::Result<Armory> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT endpoint, body FROM armory_documents WHERE region = ? AND char_key = ?",
    )
    .bind(region)
    .bind(key)
    .fetch_all(db)
    .await?;
    let mut docs = Documents::default();
    for (endpoint, body) in rows {
        if let (Some(endpoint), Ok(body)) =
            (Endpoint::parse(&endpoint), serde_json::from_str(&body))
        {
            docs.set(endpoint, body);
        }
    }
    Ok(Armory {
        profile: Arc::new(Profile::from_documents(&docs)),
        answered: docs.summary.is_some(),
    })
}

/// The colours picked for the squad's tags, by tag key. Rows that don't parse (there are none
/// unless someone edited the database) are left out.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn tag_colours(
    db: &SqlitePool,
    squad_id: &str,
) -> anyhow::Result<HashMap<String, Colour>> {
    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT tag_key, colour FROM tag_colours WHERE squad_id = ?")
            .bind(squad_id)
            .fetch_all(db)
            .await?;
    Ok(rows
        .into_iter()
        .filter_map(|(key, colour)| Some((key, Colour::parse(&colour).ok()?)))
        .collect())
}

/// Picks a tag's colour in a squad, or with `None` goes back to its default.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn set_tag_colour(
    db: &SqlitePool,
    squad_id: &str,
    tag: &Tag,
    colour: Option<&Colour>,
) -> anyhow::Result<()> {
    if let Some(colour) = colour {
        sqlx::query(
            "INSERT INTO tag_colours (squad_id, tag_key, colour) VALUES (?, ?, ?)
             ON CONFLICT (squad_id, tag_key) DO UPDATE SET colour = excluded.colour",
        )
        .bind(squad_id)
        .bind(tag.key())
        .bind(colour.as_str())
        .execute(db)
        .await?;
    } else {
        sqlx::query("DELETE FROM tag_colours WHERE squad_id = ? AND tag_key = ?")
            .bind(squad_id)
            .bind(tag.key())
            .execute(db)
            .await?;
    }
    Ok(())
}

/// Characters (`region`, `char_key`) in at least one squad whose Armory data is due. Rows with
/// a region this version doesn't know are skipped.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn due(
    db: &SqlitePool,
    now: i64,
    interval_secs: i64,
) -> anyhow::Result<Vec<(Region, String)>> {
    let rows: Vec<(String, String, String, Option<i64>)> = sqlx::query_as(
        "SELECT a.region, a.char_key, a.status, a.fetched_at FROM armory a
         WHERE EXISTS (SELECT 1 FROM characters c WHERE (c.region, c.char_key) = (a.region, a.char_key))
         ORDER BY a.fetched_at IS NOT NULL, a.fetched_at",
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .filter(|(_, _, status, fetched_at)| {
            is_due(Status::parse(status), *fetched_at, now, interval_secs)
        })
        .filter_map(|(region, key, _, _)| Some((Region::try_from(region).ok()?, key)))
        .collect())
}

/// The outcome of fetching one character (or, with guild endpoints, one guild).
pub enum Fetched<E = Endpoint> {
    Found(Vec<(E, Value)>),
    NotFound,
    Failed(String),
}

/// Records a fetch. Only a good one replaces the documents: a 404 doesn't say the character is
/// gone, so like a failure it keeps what the last good fetch had, and `answered_at` says when
/// that was. A good one also adds a snapshot of each document that differs from its last one,
/// or of each when it's the first since the character is followed: histories start there.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn store(
    db: &SqlitePool,
    region: &str,
    key: &str,
    fetched: Fetched,
) -> anyhow::Result<()> {
    let mut tx = begin_write(db).await?;
    let at = now();
    let (status, error) = match &fetched {
        Fetched::Found(_) => (Status::Found, None),
        Fetched::NotFound => (Status::NotFound, None),
        Fetched::Failed(e) => (Status::Failed, Some(e.as_str())),
    };
    let first: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM armory
             WHERE region = ? AND char_key = ? AND answered_at IS NULL)",
    )
    .bind(region)
    .bind(key)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE armory SET status = ?, fetched_at = ?, error = ?,
                answered_at = COALESCE(?, answered_at)
         WHERE region = ? AND char_key = ?",
    )
    .bind(status.as_str())
    .bind(at)
    .bind(error)
    .bind((status == Status::Found).then_some(at))
    .bind(region)
    .bind(key)
    .execute(&mut *tx)
    .await?;
    if let Fetched::Found(docs) = fetched {
        sqlx::query("DELETE FROM armory_documents WHERE region = ? AND char_key = ?")
            .bind(region)
            .bind(key)
            .execute(&mut *tx)
            .await?;
        for (endpoint, body) in docs {
            let body = body.to_string();
            sqlx::query("INSERT INTO armory_documents (region, char_key, endpoint, body) VALUES (?, ?, ?, ?)")
                .bind(region)
                .bind(key)
                .bind(endpoint.as_str())
                .bind(&body)
                .execute(&mut *tx)
                .await?;
            sqlx::query(
                "INSERT INTO armory_snapshots (region, char_key, endpoint, fetched_at, body)
                 SELECT ?1, ?2, ?3, ?4, ?5
                 WHERE ?6 OR ?5 IS NOT (
                     SELECT body FROM armory_snapshots
                     WHERE region = ?1 AND char_key = ?2 AND endpoint = ?3
                     ORDER BY id DESC LIMIT 1
                 )",
            )
            .bind(region)
            .bind(key)
            .bind(endpoint.as_str())
            .bind(at)
            .bind(&body)
            .bind(first)
            .execute(&mut *tx)
            .await?;
            // Worn items get a row like auctioned ones, so the item sync finds their icons.
            if endpoint == Endpoint::Equipment {
                sqlx::query(
                    "INSERT OR IGNORE INTO items (id)
                     SELECT json_extract(i.value, '$.item.id')
                     FROM json_each(?, '$.equipped_items') i
                     WHERE json_type(i.value, '$.item.id') = 'integer'",
                )
                .bind(&body)
                .execute(&mut *tx)
                .await?;
            }
        }
    }
    tx.commit().await?;
    Ok(())
}

/// Deletes what the Armory said about each character it last gave details for before `before`:
/// the documents, every snapshot and look, and the Discord cards waiting for one. A squad's
/// character stays, with its name and tags, as if it had never been answered for; one no squad
/// has goes altogether. Returns how many characters that was.
///
/// Without an `answered_at` (the last try failed when that column came, or a squad has just
/// added the character again) the newest snapshot says when that was.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn expire_armory(db: &SqlitePool, before: i64) -> anyhow::Result<usize> {
    let mut tx = begin_write(db).await?;
    let expired: Vec<(String, String)> = sqlx::query_as(
        "SELECT region, char_key FROM armory a
         WHERE COALESCE(answered_at,
             (SELECT MAX(s.fetched_at) FROM armory_snapshots s
              WHERE s.region = a.region AND s.char_key = a.char_key)) < ?",
    )
    .bind(before)
    .fetch_all(&mut *tx)
    .await?;
    for (region, key) in &expired {
        for delete in [
            "DELETE FROM armory_documents WHERE region = ? AND char_key = ?",
            "DELETE FROM armory_snapshots WHERE region = ? AND char_key = ?",
            "DELETE FROM armory_renders WHERE region = ? AND char_key = ?",
            "DELETE FROM render_waits WHERE region = ? AND char_key = ?",
            "DELETE FROM stale_cards WHERE region = ? AND char_key = ?",
            "UPDATE armory SET answered_at = NULL WHERE region = ? AND char_key = ?",
            "DELETE FROM armory WHERE region = ? AND char_key = ?
             AND NOT EXISTS (SELECT 1 FROM characters c
                 WHERE (c.region, c.char_key) = (armory.region, armory.char_key))",
        ] {
            sqlx::query(delete)
                .bind(region)
                .bind(key)
                .execute(&mut *tx)
                .await?;
        }
    }
    tx.commit().await?;
    Ok(expired.len())
}

// ---- guilds ----

/// A guild page's guild: where its fetching stands and what its documents say.
#[derive(Debug, Clone)]
pub struct GuildPage {
    pub status: Status,
    pub fetched_at: Option<i64>,
    pub data: Arc<GuildData>,
}

/// What a guild's stored documents add up to. Parsed once per fetch; a big roster is a few
/// hundred KB.
#[derive(Debug, Default)]
pub struct GuildData {
    pub guild: Guild,
    pub members: Vec<GuildMember>,
    /// The Armory has answered for this guild (kept when it later fails or says 404).
    pub answered: bool,
}

/// Parsed guild documents by guild.
pub type GuildCache = Cache<Arc<GuildData>>;

/// A guild as stored, if anyone opened its page before.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region))]
pub async fn guild(
    db: &SqlitePool,
    cache: &GuildCache,
    region: Region,
    slug: &Slug,
) -> anyhow::Result<Option<GuildPage>> {
    let asked = now();
    let row: Option<(String, Option<i64>)> =
        sqlx::query_as("SELECT status, fetched_at FROM guilds WHERE region = ? AND slug = ?")
            .bind(region.as_str())
            .bind(slug.as_str())
            .fetch_optional(db)
            .await?;
    let Some((status, fetched_at)) = row else {
        return Ok(None);
    };
    let data = match fetched_at {
        None => Arc::default(),
        Some(at) => {
            let key = (region.as_str().to_owned(), slug.as_str().to_owned());
            let version = (at, Some(status.clone()), None);
            if let Some(data) = cache.get(&key, &version) {
                data
            } else {
                let data = Arc::new(load_guild(db, region, slug).await?);
                cache.put(key, version, asked, data.clone());
                data
            }
        }
    };
    Ok(Some(GuildPage {
        status: Status::parse(&status),
        fetched_at,
        data,
    }))
}

/// Reads and parses a guild's stored documents. The roster is parsed off the async threads:
/// a big one is most of a megabyte.
async fn load_guild(db: &SqlitePool, region: Region, slug: &Slug) -> anyhow::Result<GuildData> {
    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT endpoint, body FROM guild_documents WHERE region = ? AND slug = ?")
            .bind(region.as_str())
            .bind(slug.as_str())
            .fetch_all(db)
            .await?;
    let data = tokio::task::spawn_blocking(move || {
        let mut data = GuildData::default();
        for (endpoint, body) in rows {
            let Ok(doc) = serde_json::from_str::<Value>(&body) else {
                continue;
            };
            match guild::Endpoint::parse(&endpoint) {
                Some(guild::Endpoint::Guild) => {
                    data.guild = Guild::parse(&doc);
                    data.answered = true;
                }
                Some(guild::Endpoint::Roster) => data.members = guild::roster(&doc),
                None => {}
            }
        }
        data
    })
    .await?;
    Ok(data)
}

/// Starts following a guild: its first fetch is due at once. `false` when it was already
/// followed.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region))]
pub async fn add_guild(db: &SqlitePool, region: Region, slug: &Slug) -> anyhow::Result<bool> {
    let added = sqlx::query(
        "INSERT INTO guilds (region, slug, viewed_at) VALUES (?, ?, ?) ON CONFLICT DO NOTHING",
    )
    .bind(region.as_str())
    .bind(slug.as_str())
    .bind(now())
    .execute(db)
    .await?;
    Ok(added.rows_affected() > 0)
}

/// Notes that someone opened the guild's page, which keeps it refreshed. Written at most
/// hourly, so polling and paging don't write on every request.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region))]
pub async fn viewed_guild(db: &SqlitePool, region: Region, slug: &Slug) -> anyhow::Result<()> {
    let now = now();
    sqlx::query("UPDATE guilds SET viewed_at = ? WHERE region = ? AND slug = ? AND viewed_at <= ?")
        .bind(now)
        .bind(region.as_str())
        .bind(slug.as_str())
        .bind(now - 3600)
        .execute(db)
        .await?;
    Ok(())
}

/// Guilds whose documents are due, among those viewed since `viewed_since`, oldest first.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn due_guilds(
    db: &SqlitePool,
    now: i64,
    interval_secs: i64,
    viewed_since: i64,
) -> anyhow::Result<Vec<(Region, Slug)>> {
    let rows: Vec<(String, String, String, Option<i64>)> = sqlx::query_as(
        "SELECT region, slug, status, fetched_at FROM guilds WHERE viewed_at >= ?
         ORDER BY fetched_at IS NOT NULL, fetched_at",
    )
    .bind(viewed_since)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .filter(|(_, _, status, fetched_at)| {
            is_due(Status::parse(status), *fetched_at, now, interval_secs)
        })
        .filter_map(|(region, slug, _, _)| {
            Some((Region::try_from(region).ok()?, Slug::parse(&slug).ok()?))
        })
        .collect())
}

/// Records a guild fetch. A failure or a 404 keeps the documents from the last good fetch.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region))]
pub async fn store_guild(
    db: &SqlitePool,
    region: Region,
    slug: &Slug,
    fetched: Fetched<guild::Endpoint>,
) -> anyhow::Result<()> {
    let mut tx = begin_write(db).await?;
    let (status, error) = match &fetched {
        Fetched::Found(_) => (Status::Found, None),
        Fetched::NotFound => (Status::NotFound, None),
        Fetched::Failed(e) => (Status::Failed, Some(e.as_str())),
    };
    sqlx::query(
        "UPDATE guilds SET status = ?, fetched_at = ?, error = ? WHERE region = ? AND slug = ?",
    )
    .bind(status.as_str())
    .bind(now())
    .bind(error)
    .bind(region.as_str())
    .bind(slug.as_str())
    .execute(&mut *tx)
    .await?;
    if let Fetched::Found(docs) = fetched {
        sqlx::query("DELETE FROM guild_documents WHERE region = ? AND slug = ?")
            .bind(region.as_str())
            .bind(slug.as_str())
            .execute(&mut *tx)
            .await?;
        for (endpoint, body) in docs {
            sqlx::query(
                "INSERT INTO guild_documents (region, slug, endpoint, body) VALUES (?, ?, ?, ?)",
            )
            .bind(region.as_str())
            .bind(slug.as_str())
            .bind(endpoint.as_str())
            .bind(body.to_string())
            .execute(&mut *tx)
            .await?;
        }
    }
    tx.commit().await?;
    Ok(())
}

// ---- auctions ----

/// Copper and counts are `u64` in core; SQLite stores `i64`.
fn int(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn uint(n: i64) -> u64 {
    u64::try_from(n).unwrap_or(0)
}

/// When a house was last asked for; `None` if never.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region, house))]
pub async fn auctions_checked_at(
    db: &SqlitePool,
    region: Region,
    house: u32,
) -> anyhow::Result<Option<i64>> {
    let at: Option<(Option<i64>,)> =
        sqlx::query_as("SELECT checked_at FROM auction_houses WHERE region = ? AND house = ?")
            .bind(region.as_str())
            .bind(house)
            .fetch_optional(db)
            .await?;
    Ok(at.and_then(|(at,)| at))
}

/// Stores a house's snapshot taken at `at`, unless it has the same auctions as the last one
/// stored (Battle.net hasn't updated the dump yet). `true` when stored.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region, house))]
pub async fn store_auctions(
    db: &SqlitePool,
    region: Region,
    house: u32,
    at: i64,
    snapshot: &auctions::Snapshot,
) -> anyhow::Result<bool> {
    store_auctions_with(db, region, house, at, snapshot, None).await
}

/// What a snapshot's dumps add for estimating sales (see [`zesquad_core::sales`]).
#[derive(Debug)]
pub struct Turnover<'a> {
    /// When Battle.net made the dumps.
    pub taken: i64,
    /// Their listings, encoded and compressed, to compare the next dumps with.
    pub listings: &'a [u8],
    /// What sold since the snapshot before, when the two could be compared.
    pub sales: Option<&'a sales::Sales>,
}

/// Like [`store_auctions`], and with `turnover` keeps the listings for next time and stores
/// the sales, if the snapshot is stored.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region, house))]
pub async fn store_auctions_with(
    db: &SqlitePool,
    region: Region,
    house: u32,
    at: i64,
    snapshot: &auctions::Snapshot,
    turnover: Option<&Turnover<'_>>,
) -> anyhow::Result<bool> {
    let fingerprint = format!("{:016x}", snapshot.fingerprint);
    let mut tx = begin_write(db).await?;
    let last: Option<(Option<String>,)> =
        sqlx::query_as("SELECT fingerprint FROM auction_houses WHERE region = ? AND house = ?")
            .bind(region.as_str())
            .bind(house)
            .fetch_optional(&mut *tx)
            .await?;
    let changed = last.and_then(|(f,)| f).as_deref() != Some(fingerprint.as_str());
    if changed {
        for p in &snapshot.items {
            sqlx::query(
                "INSERT OR REPLACE INTO auction_snapshots
                 (region, house, at, item, min_price, median_price, quantity, auctions)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(region.as_str())
            .bind(house)
            .bind(at)
            .bind(p.item)
            .bind(int(p.min_price))
            .bind(int(p.median_price))
            .bind(int(p.quantity))
            .bind(int(p.auctions))
            .execute(&mut *tx)
            .await?;
        }
    }
    if changed {
        // New items get a row, for the item sync to fill in (see `items_due`).
        sqlx::query(
            "INSERT OR IGNORE INTO items (id)
             SELECT item FROM auction_snapshots WHERE region = ? AND house = ? AND at = ?",
        )
        .bind(region.as_str())
        .bind(house)
        .bind(at)
        .execute(&mut *tx)
        .await?;
        let sales = turnover.and_then(|t| t.sales);
        sqlx::query(
            "INSERT OR REPLACE INTO auction_snapshot_times
             (region, house, at, items, compared, sold)
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(region.as_str())
        .bind(house)
        .bind(at)
        .bind(i64::try_from(snapshot.items.len()).unwrap_or(i64::MAX))
        .bind(sales.map(|s| s.seconds))
        .bind(sales.map(|s| int(s.items.iter().map(|i| i.sold).sum())))
        .execute(&mut *tx)
        .await?;
        for s in sales.map_or(&[][..], |s| &s.items) {
            sqlx::query(
                "INSERT OR REPLACE INTO auction_sales (region, house, at, item, sold, value, high)
                 VALUES (?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(region.as_str())
            .bind(house)
            .bind(at)
            .bind(s.item)
            .bind(int(s.sold))
            .bind(int(s.value))
            .bind(int(s.high))
            .execute(&mut *tx)
            .await?;
        }
        if let Some(t) = turnover {
            sqlx::query(
                "INSERT OR REPLACE INTO auction_listings (region, house, taken, listings)
                 VALUES (?, ?, ?, ?)",
            )
            .bind(region.as_str())
            .bind(house)
            .bind(t.taken)
            .bind(t.listings)
            .execute(&mut *tx)
            .await?;
        }
    }
    sqlx::query(
        "INSERT INTO auction_houses (region, house, checked_at, fingerprint) VALUES (?, ?, ?, ?)
         ON CONFLICT (region, house) DO UPDATE
         SET checked_at = excluded.checked_at, fingerprint = excluded.fingerprint, error = NULL",
    )
    .bind(region.as_str())
    .bind(house)
    .bind(at)
    .bind(&fingerprint)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(changed)
}

/// The listings kept from a house's last stored snapshot (see [`Turnover`]): when Battle.net
/// made them, and their bytes.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region, house))]
pub async fn last_listings(
    db: &SqlitePool,
    region: Region,
    house: u32,
) -> anyhow::Result<Option<(i64, Vec<u8>)>> {
    Ok(sqlx::query_as(
        "SELECT taken, listings FROM auction_listings WHERE region = ? AND house = ?",
    )
    .bind(region.as_str())
    .bind(house)
    .fetch_optional(db)
    .await?)
}

/// What's on sale of `items` in a house's last stored dumps, and when Battle.net made them;
/// `None` without listings made at or after `since`, so an old dump never passes for now. The
/// listings are a whole house's, so they're unpacked off the async threads.
///
/// # Errors
///
/// On database errors, or listings that can't be unpacked.
#[tracing::instrument(skip_all, fields(%region, house))]
pub async fn on_sale(
    db: &SqlitePool,
    region: Region,
    house: u32,
    items: &[u32],
    since: i64,
) -> anyhow::Result<Option<(i64, zesquad_core::pricing::OnSale)>> {
    let Some((taken, packed)) = last_listings(db, region, house)
        .await?
        .filter(|&(taken, _)| taken >= since)
    else {
        return Ok(None);
    };
    let items = items.to_vec();
    let on_sale = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
        let bytes = zstd::stream::decode_all(packed.as_slice())?;
        let listings = sales::decode(&bytes)?;
        Ok(zesquad_core::pricing::OnSale::of(&listings, &items))
    })
    .await??;
    Ok(Some((taken, on_sale)))
}

/// The `Last-Modified` of a house's items and commodities dumps in its last stored snapshot.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DumpsModified {
    pub items: Option<String>,
    pub commodities: Option<String>,
}

/// See [`DumpsModified`]; both `None` for a house never stored.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region, house))]
pub async fn auctions_modified(
    db: &SqlitePool,
    region: Region,
    house: u32,
) -> anyhow::Result<DumpsModified> {
    let row: Option<(Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT items_modified, commodities_modified FROM auction_houses
         WHERE region = ? AND house = ?",
    )
    .bind(region.as_str())
    .bind(house)
    .fetch_optional(db)
    .await?;
    Ok(
        row.map_or_else(DumpsModified::default, |(items, commodities)| {
            DumpsModified { items, commodities }
        }),
    )
}

/// Remembers the `Last-Modified` of the dumps just stored (after [`store_auctions`]).
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region, house))]
pub async fn set_auctions_modified(
    db: &SqlitePool,
    region: Region,
    house: u32,
    modified: &DumpsModified,
) -> anyhow::Result<()> {
    sqlx::query(
        "UPDATE auction_houses SET items_modified = ?, commodities_modified = ?
         WHERE region = ? AND house = ?",
    )
    .bind(modified.items.as_deref())
    .bind(modified.commodities.as_deref())
    .bind(region.as_str())
    .bind(house)
    .execute(db)
    .await?;
    Ok(())
}

/// Records a check that found both dumps unchanged since the last snapshot (Battle.net answered
/// 304): nothing new to store.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region, house))]
pub async fn auctions_unchanged(
    db: &SqlitePool,
    region: Region,
    house: u32,
    at: i64,
) -> anyhow::Result<()> {
    sqlx::query(
        "UPDATE auction_houses SET checked_at = ?, error = NULL WHERE region = ? AND house = ?",
    )
    .bind(at)
    .bind(region.as_str())
    .bind(house)
    .execute(db)
    .await?;
    Ok(())
}

/// Records a failed check; the snapshots so far stay.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region, house))]
pub async fn auctions_failed(
    db: &SqlitePool,
    region: Region,
    house: u32,
    at: i64,
    error: &str,
) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO auction_houses (region, house, checked_at, error) VALUES (?, ?, ?, ?)
         ON CONFLICT (region, house) DO UPDATE
         SET checked_at = excluded.checked_at, error = excluded.error",
    )
    .bind(region.as_str())
    .bind(house)
    .bind(at)
    .bind(error)
    .execute(db)
    .await?;
    Ok(())
}

/// When the latest snapshot of a house with any items was taken.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region, house))]
pub async fn latest_snapshot_at(
    db: &SqlitePool,
    region: Region,
    house: u32,
) -> anyhow::Result<Option<i64>> {
    // From the snapshot list, not the snapshots: counting those reads every row of the house
    // (880k a week), where this is one row per snapshot.
    let at: Option<(i64,)> = sqlx::query_as(
        "SELECT MAX(at) FROM auction_snapshot_times
         WHERE region = ? AND house = ? AND items > 0 HAVING COUNT(*) > 0",
    )
    .bind(region.as_str())
    .bind(house)
    .fetch_optional(db)
    .await?;
    Ok(at.map(|(at,)| at))
}

/// The latest snapshot of a house: when it was taken and its prices by item.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region, house))]
pub async fn latest_auctions(
    db: &SqlitePool,
    region: Region,
    house: u32,
) -> anyhow::Result<Option<(i64, Vec<auctions::ItemPrices>)>> {
    let Some(at) = latest_snapshot_at(db, region, house).await? else {
        return Ok(None);
    };
    Ok(Some((at, snapshots(db, region, house, at, at + 1).await?)))
}

/// A region's stored market ranking (see `crate::ranking`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredRanking {
    /// The format and rules it was ranked with.
    pub version: i64,
    /// What it was ranked from: the houses and how far their data went.
    pub source: String,
    /// The ranking, JSON.
    pub ranked: String,
}

/// `region`'s stored market ranking, if any.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region))]
pub async fn ranking(db: &SqlitePool, region: Region) -> anyhow::Result<Option<StoredRanking>> {
    let row: Option<(i64, String, String)> =
        sqlx::query_as("SELECT version, source, ranked FROM auction_rankings WHERE region = ?")
            .bind(region.as_str())
            .fetch_optional(db)
            .await?;
    Ok(row.map(|(version, source, ranked)| StoredRanking {
        version,
        source,
        ranked,
    }))
}

/// Stores `region`'s market ranking, replacing the one before.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region))]
pub async fn store_ranking(
    db: &SqlitePool,
    region: Region,
    ranking: &StoredRanking,
    at: i64,
) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO auction_rankings (region, version, source, ranked, ranked_at)
         VALUES (?, ?, ?, ?, ?)
         ON CONFLICT (region) DO UPDATE SET version = excluded.version,
             source = excluded.source, ranked = excluded.ranked, ranked_at = excluded.ranked_at",
    )
    .bind(region.as_str())
    .bind(ranking.version)
    .bind(&ranking.source)
    .bind(&ranking.ranked)
    .bind(at)
    .execute(db)
    .await?;
    Ok(())
}

/// A house's item prices from snapshots in `[from, to)`, by item, then time.
async fn snapshots(
    db: &SqlitePool,
    region: Region,
    house: u32,
    from: i64,
    to: i64,
) -> anyhow::Result<Vec<auctions::ItemPrices>> {
    let rows: Vec<(u32, i64, i64, i64, i64)> = sqlx::query_as(
        "SELECT item, min_price, median_price, quantity, auctions FROM auction_snapshots
         WHERE region = ? AND house = ? AND at >= ? AND at < ? ORDER BY item, at",
    )
    .bind(region.as_str())
    .bind(house)
    .bind(from)
    .bind(to)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(
            |(item, min, median, quantity, auctions)| auctions::ItemPrices {
                item,
                min_price: uint(min),
                median_price: uint(median),
                quantity: uint(quantity),
                auctions: uint(auctions),
            },
        )
        .collect())
}

/// A condensed day's row: item, lowest listing, median, lowest median (`None` before it was
/// kept), highest median, units, snapshots, auctions (`None` before it was kept).
type DailyRow = (u32, i64, i64, Option<i64>, i64, i64, i64, Option<i64>);

/// A house's daily prices for `day` (days since the epoch, UTC), by item.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region, house))]
pub async fn daily_auctions(
    db: &SqlitePool,
    region: Region,
    house: u32,
    day: i64,
) -> anyhow::Result<Vec<auctions::DailyPrices>> {
    let rows: Vec<DailyRow> = sqlx::query_as(
        "SELECT item, min_price, median_price, low_price, max_price, quantity, snapshots, auctions
         FROM auction_daily WHERE region = ? AND house = ? AND day = ? ORDER BY item",
    )
    .bind(region.as_str())
    .bind(house)
    .bind(day)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(
            |(item, min, median, low, max, quantity, snapshots, auctions)| auctions::DailyPrices {
                item,
                min_price: uint(min),
                median_price: uint(median),
                // Not known for days condensed before it was kept.
                low_price: uint(low.unwrap_or(median)),
                max_price: uint(max),
                quantity: uint(quantity),
                snapshots: uint(snapshots),
                auctions: uint(auctions.unwrap_or(0)),
            },
        )
        .collect())
}

/// Condenses a house's finished days (before `now`'s, UTC) into daily prices, then deletes
/// snapshots older than `keep_days` whole days. Snapshots are only deleted once their day is
/// condensed, so a long pause loses nothing.
///
/// # Errors
///
/// On database errors.
pub async fn condense_auctions(
    db: &SqlitePool,
    region: Region,
    house: u32,
    now: i64,
    keep_days: i64,
) -> anyhow::Result<()> {
    let today = auctions::day(now);
    let mut through = condensed_through(db, region, house).await?;
    let from = through.map_or(i64::MIN, |t| (t + 1) * auctions::DAY);
    let first: (Option<i64>,) = sqlx::query_as(
        "SELECT MIN(at) FROM auction_snapshots WHERE region = ? AND house = ? AND at >= ?",
    )
    .bind(region.as_str())
    .bind(house)
    .bind(from)
    .fetch_one(db)
    .await?;
    let days = first
        .0
        .map_or(today..today, |first| auctions::day(first)..today);
    // Traced only when a day is finished, not every minute. The span's target is outside this
    // module so the export filter keeps it (see `telemetry`), and with it the database spans
    // inside: condensing each day and pruning.
    let span = if days.is_empty() {
        tracing::Span::none()
    } else {
        tracing::info_span!(
            target: "zesquad::auctions",
            "condense auctions",
            %region,
            house,
            days = days.end - days.start,
        )
    };
    async {
        for day in days {
            condense_day(db, region, house, day).await?;
            through = Some(day);
        }
        if let Some(through) = through {
            let keep_from = (today - keep_days).min(through + 1) * auctions::DAY;
            prune_auctions(db, region, house, keep_from)
                .instrument(tracing::info_span!("prune auctions", %region, house))
                .await?;
        }
        Ok(())
    }
    .instrument(span)
    .await
}

/// Condenses a house's `day` into daily prices and sales, in one transaction.
#[tracing::instrument(name = "condense day", skip(db), fields(%region))]
async fn condense_day(db: &SqlitePool, region: Region, house: u32, day: i64) -> anyhow::Result<()> {
    let start = day * auctions::DAY;
    let rows = snapshots(db, region, house, start, start + auctions::DAY).await?;
    let mut tx = begin_write(db).await?;
    for item_rows in rows.chunk_by(|a, b| a.item == b.item) {
        let Some(d) = auctions::daily(item_rows[0].item, item_rows) else {
            continue;
        };
        sqlx::query(
            "INSERT OR REPLACE INTO auction_daily
             (region, house, day, item, min_price, median_price, low_price, max_price,
              quantity, snapshots, auctions)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(region.as_str())
        .bind(house)
        .bind(day)
        .bind(d.item)
        .bind(int(d.min_price))
        .bind(int(d.median_price))
        .bind(int(d.low_price))
        .bind(int(d.max_price))
        .bind(int(d.quantity))
        .bind(int(d.snapshots))
        .bind(int(d.auctions))
        .execute(&mut *tx)
        .await?;
    }
    condense_sales(&mut tx, region, house, day).await?;
    sqlx::query("UPDATE auction_houses SET condensed_through = ? WHERE region = ? AND house = ?")
        .bind(day)
        .bind(region.as_str())
        .bind(house)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// Deletes a house's snapshots, their times and sales from before `keep_from`.
async fn prune_auctions(
    db: &SqlitePool,
    region: Region,
    house: u32,
    keep_from: i64,
) -> anyhow::Result<()> {
    sqlx::query("DELETE FROM auction_snapshots WHERE region = ? AND house = ? AND at < ?")
        .bind(region.as_str())
        .bind(house)
        .bind(keep_from)
        .execute(db)
        .await?;
    sqlx::query("DELETE FROM auction_snapshot_times WHERE region = ? AND house = ? AND at < ?")
        .bind(region.as_str())
        .bind(house)
        .bind(keep_from)
        .execute(db)
        .await?;
    sqlx::query("DELETE FROM auction_sales WHERE region = ? AND house = ? AND at < ?")
        .bind(region.as_str())
        .bind(house)
        .bind(keep_from)
        .execute(db)
        .await?;
    Ok(())
}

/// Condenses a house's sales on `day` into `auction_daily_sales`, and how much of the day was
/// compared into `auction_days`.
async fn condense_sales(
    tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
    region: Region,
    house: u32,
    day: i64,
) -> sqlx::Result<()> {
    let start = day * auctions::DAY;
    sqlx::query(
        "INSERT OR REPLACE INTO auction_daily_sales (region, house, day, item, sold, value)
         SELECT region, house, ?, item, SUM(sold), SUM(value) FROM auction_sales
         WHERE region = ? AND house = ? AND at >= ? AND at < ?
         GROUP BY item",
    )
    .bind(day)
    .bind(region.as_str())
    .bind(house)
    .bind(start)
    .bind(start + auctions::DAY)
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "INSERT OR REPLACE INTO auction_days (region, house, day, compared)
         SELECT ?, ?, ?, SUM(compared) FROM auction_snapshot_times
         WHERE region = ? AND house = ? AND at >= ? AND at < ?
         HAVING SUM(compared) > 0",
    )
    .bind(region.as_str())
    .bind(house)
    .bind(day)
    .bind(region.as_str())
    .bind(house)
    .bind(start)
    .bind(start + auctions::DAY)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// A house's sales since `since`, of `items` or (with `None`) every item, by item; `seconds`
/// is how much of that time was compared.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region, house))]
pub async fn sales_since(
    db: &SqlitePool,
    region: Region,
    house: u32,
    items: Option<&[u32]>,
    since: i64,
) -> anyhow::Result<sales::Sales> {
    let (seconds,): (i64,) = sqlx::query_as(
        "SELECT COALESCE(SUM(compared), 0) FROM auction_snapshot_times
         WHERE region = ? AND house = ? AND at >= ?",
    )
    .bind(region.as_str())
    .bind(house)
    .bind(since)
    .fetch_one(db)
    .await?;
    // A few items are looked up by key in each snapshot, like [`price_series`]: reading every
    // item's sales to pick theirs takes far longer. CROSS JOIN, as SQLite would start with the
    // sales otherwise.
    let query = match items {
        Some(items) => sqlx::query_as(
            "SELECT x.item, SUM(x.sold), SUM(x.value)
             FROM auction_snapshot_times t
             CROSS JOIN auction_sales x
               ON x.region = t.region AND x.house = t.house AND x.at = t.at
              AND x.item IN (SELECT value FROM json_each(?4))
             WHERE t.region = ?1 AND t.house = ?2 AND t.at >= ?3
             GROUP BY x.item ORDER BY x.item",
        )
        .bind(region.as_str())
        .bind(house)
        .bind(since)
        .bind(serde_json::to_string(items)?),
        None => sqlx::query_as(
            "SELECT item, SUM(sold), SUM(value) FROM auction_sales
             WHERE region = ?1 AND house = ?2 AND at >= ?3
             GROUP BY item ORDER BY item",
        )
        .bind(region.as_str())
        .bind(house)
        .bind(since),
    };
    let rows: Vec<(u32, i64, i64)> = query.fetch_all(db).await?;
    Ok(sales::Sales {
        seconds,
        items: rows
            .into_iter()
            .map(|(item, sold, value)| sales::ItemSales {
                item,
                sold: uint(sold),
                value: uint(value),
                // Summed over many comparisons: not kept.
                high: 0,
            })
            .collect(),
    })
}

/// How collecting a house's prices is going.
#[derive(Debug, Default)]
pub struct HouseStatus {
    /// Last time it was asked for.
    pub checked_at: Option<i64>,
    /// Why the last check failed.
    pub error: Option<String>,
    /// Snapshots kept (about a week's).
    pub snapshots: i64,
    pub first_at: Option<i64>,
    pub last_at: Option<i64>,
    /// Items in the latest snapshot.
    pub last_items: i64,
}

/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region, house))]
pub async fn house_status(
    db: &SqlitePool,
    region: Region,
    house: u32,
) -> anyhow::Result<HouseStatus> {
    let checked: Option<(Option<i64>, Option<String>)> = sqlx::query_as(
        "SELECT checked_at, error FROM auction_houses WHERE region = ? AND house = ?",
    )
    .bind(region.as_str())
    .bind(house)
    .fetch_optional(db)
    .await?;
    let (snapshots, first_at, last_at): (i64, Option<i64>, Option<i64>) = sqlx::query_as(
        "SELECT COUNT(*), MIN(at), MAX(at) FROM auction_snapshot_times WHERE region = ? AND house = ?",
    )
    .bind(region.as_str())
    .bind(house)
    .fetch_one(db)
    .await?;
    let last_items: Option<(i64,)> = sqlx::query_as(
        "SELECT items FROM auction_snapshot_times WHERE region = ? AND house = ? AND at = ?",
    )
    .bind(region.as_str())
    .bind(house)
    .bind(last_at)
    .fetch_optional(db)
    .await?;
    let (checked_at, error) = checked.unwrap_or_default();
    Ok(HouseStatus {
        checked_at,
        error,
        snapshots,
        first_at,
        last_at,
        last_items: last_items.map_or(0, |(n,)| n),
    })
}

/// One snapshot's typical price (median) of an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PricePoint {
    pub item: u32,
    pub at: i64,
    pub median: u64,
}

/// The median price of `items` in each of a house's snapshots since `since`, by item, then
/// time, for the items that were on sale. Looks each item up in each snapshot by key, so it
/// stays quick with a week of data.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region, house))]
pub async fn price_series(
    db: &SqlitePool,
    region: Region,
    house: u32,
    items: &[u32],
    since: i64,
) -> anyhow::Result<Vec<PricePoint>> {
    if items.is_empty() {
        return Ok(Vec::new());
    }
    let items = serde_json::to_string(items)?;
    let rows: Vec<(u32, i64, i64)> = sqlx::query_as(
        "SELECT s.item, s.at, s.median_price
         FROM auction_snapshot_times t
         JOIN auction_snapshots s
           ON s.region = t.region AND s.house = t.house AND s.at = t.at
          AND s.item IN (SELECT value FROM json_each(?))
         WHERE t.region = ? AND t.house = ? AND t.at >= ?
         ORDER BY s.item, s.at",
    )
    .bind(items)
    .bind(region.as_str())
    .bind(house)
    .bind(since)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(item, at, median)| PricePoint {
            item,
            at,
            median: uint(median),
        })
        .collect())
}

// ---- one item's history ----

/// A reading's row: time, median, lowest and highest median (`None` for a day condensed
/// before its lowest was kept), lowest listing, units on sale, units sold (`None` when not
/// compared, or for a snapshot, whose sales are read on their own).
type ReadingRow = (i64, i64, Option<i64>, Option<i64>, i64, i64, Option<i64>);

/// One item's prices and sales in a house since `since`, for its chart.
#[derive(Debug, Default)]
pub struct ItemHistory {
    /// Each condensed day, then each snapshot after them, oldest first.
    pub readings: Vec<zesquad_core::candles::Reading>,
    /// Units sold: each condensed day's at its start, then each snapshot's.
    pub sales: Vec<(i64, u64)>,
}

/// `item`'s history in a house since `since`: snapshots as far back as they're kept,
/// condensed days before that. Looks the item up by key in each day and each snapshot, like
/// [`price_series`], rather than scanning every item.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region, house))]
pub async fn item_history(
    db: &SqlitePool,
    region: Region,
    house: u32,
    item: u32,
    since: i64,
) -> anyhow::Result<ItemHistory> {
    use zesquad_core::candles::Reading;
    let (first_snapshot,): (Option<i64>,) = sqlx::query_as(
        "SELECT MIN(at) FROM auction_snapshot_times WHERE region = ? AND house = ? AND at >= ?",
    )
    .bind(region.as_str())
    .bind(house)
    .bind(since)
    .fetch_one(db)
    .await?;
    // Days before the first snapshot's come condensed; that day itself may be partly pruned,
    // but its snapshots are the finer record.
    let last_day = first_snapshot.map_or(i64::MAX, |at| auctions::day(at) - 1);
    let last_day = condensed_through(db, region, house)
        .await?
        .map_or(i64::MIN, |t| t.min(last_day));
    let first_day = auctions::day(since);
    let mut history = ItemHistory::default();
    let mut push = |(at, median, low, high, lowest, quantity, sold): ReadingRow| {
        // A day condensed before its lowest median was kept has neither end: a wick only up
        // would read as never lower.
        let (low, high) = match (low, high) {
            (Some(low), Some(high)) => (low, high),
            _ => (median, median),
        };
        history.readings.push(Reading {
            at,
            median: uint(median),
            low: uint(low),
            high: uint(high),
            lowest: uint(lowest),
            quantity: uint(quantity),
        });
        if let Some(sold) = sold {
            history.sales.push((at, uint(sold)));
        }
    };
    if last_day >= first_day {
        let rows: Vec<ReadingRow> = sqlx::query_as(
            "WITH RECURSIVE days(day) AS (SELECT ?1 UNION ALL SELECT day + 1 FROM days WHERE day < ?2)
             SELECT d.day * 86400, d.median_price, d.low_price, d.max_price, d.min_price,
                    d.quantity, s.sold
             FROM days
             JOIN auction_daily d ON d.region = ?3 AND d.house = ?4 AND d.day = days.day AND d.item = ?5
             LEFT JOIN auction_daily_sales s
               ON s.region = d.region AND s.house = d.house AND s.day = d.day AND s.item = d.item
             ORDER BY d.day",
        )
        .bind(first_day)
        .bind(last_day)
        .bind(region.as_str())
        .bind(house)
        .bind(item)
        .fetch_all(db)
        .await?;
        rows.into_iter().for_each(&mut push);
    }
    if let Some(from) = first_snapshot {
        let rows: Vec<ReadingRow> = sqlx::query_as(
            "SELECT t.at, s.median_price, s.median_price, s.median_price, s.min_price,
                    s.quantity, NULL
             FROM auction_snapshot_times t
             JOIN auction_snapshots s
               ON s.region = t.region AND s.house = t.house AND s.at = t.at AND s.item = ?1
             WHERE t.region = ?2 AND t.house = ?3 AND t.at >= ?4
             ORDER BY t.at",
        )
        .bind(item)
        .bind(region.as_str())
        .bind(house)
        .bind(from)
        .fetch_all(db)
        .await?;
        rows.into_iter().for_each(&mut push);
        // On their own: once an item sells out, its last sales come with a snapshot it isn't in.
        let sales: Vec<(i64, i64)> = sqlx::query_as(
            "SELECT t.at, x.sold
             FROM auction_snapshot_times t
             JOIN auction_sales x
               ON x.region = t.region AND x.house = t.house AND x.at = t.at AND x.item = ?1
             WHERE t.region = ?2 AND t.house = ?3 AND t.at >= ?4
             ORDER BY t.at",
        )
        .bind(item)
        .bind(region.as_str())
        .bind(house)
        .bind(from)
        .fetch_all(db)
        .await?;
        history
            .sales
            .extend(sales.into_iter().map(|(at, sold)| (at, uint(sold))));
    }
    Ok(history)
}

/// One item's snapshots in a house since `since`, and every compared snapshot with the
/// item's and the whole house's units sold, for its hours of the day
/// ([`zesquad_core::time_of_day`]). Only snapshots: condensed days have no hours.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region, house))]
pub async fn item_hours(
    db: &SqlitePool,
    region: Region,
    house: u32,
    item: u32,
    since: i64,
) -> anyhow::Result<(
    Vec<zesquad_core::time_of_day::Point>,
    Vec<zesquad_core::time_of_day::Compared>,
)> {
    use zesquad_core::time_of_day::{Compared, Point};
    let points: Vec<(i64, i64, i64, i64)> = sqlx::query_as(
        "SELECT t.at, s.min_price, s.median_price, s.quantity
         FROM auction_snapshot_times t
         JOIN auction_snapshots s
           ON s.region = t.region AND s.house = t.house AND s.at = t.at AND s.item = ?1
         WHERE t.region = ?2 AND t.house = ?3 AND t.at >= ?4
         ORDER BY t.at",
    )
    .bind(item)
    .bind(region.as_str())
    .bind(house)
    .bind(since)
    .fetch_all(db)
    .await?;
    let compared: Vec<(i64, i64, Option<i64>, Option<i64>)> = sqlx::query_as(
        "SELECT t.at, t.compared, x.sold, t.sold
         FROM auction_snapshot_times t
         LEFT JOIN auction_sales x
           ON x.region = t.region AND x.house = t.house AND x.at = t.at AND x.item = ?1
         WHERE t.region = ?2 AND t.house = ?3 AND t.at >= ?4 AND t.compared IS NOT NULL
         ORDER BY t.at",
    )
    .bind(item)
    .bind(region.as_str())
    .bind(house)
    .bind(since)
    .fetch_all(db)
    .await?;
    Ok((
        points
            .into_iter()
            .map(|(at, lowest, median, quantity)| Point {
                at,
                lowest: uint(lowest),
                median: uint(median),
                quantity: uint(quantity),
            })
            .collect(),
        compared
            .into_iter()
            .map(|(at, seconds, sold, house_sold)| Compared {
                at,
                seconds,
                sold: sold.map_or(0, uint),
                house_sold: house_sold.map_or(0, uint),
            })
            .collect(),
    ))
}

/// The dearest unit of `item` sold in each comparison since `since`, in a house: how far up
/// its listings buying reached, an hour at a time.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region, house))]
pub async fn item_reach(
    db: &SqlitePool,
    region: Region,
    house: u32,
    item: u32,
    since: i64,
) -> anyhow::Result<Vec<u64>> {
    // Looked up by key in each snapshot, like the item's history: a few hundred lookups. CROSS
    // JOIN, as SQLite would read every item's sales first otherwise.
    let rows: Vec<(i64,)> = sqlx::query_as(
        "SELECT x.high
         FROM auction_snapshot_times t
         CROSS JOIN auction_sales x
           ON x.region = t.region AND x.house = t.house AND x.at = t.at AND x.item = ?1
         WHERE t.region = ?2 AND t.house = ?3 AND t.at >= ?4 AND x.high > 0",
    )
    .bind(item)
    .bind(region.as_str())
    .bind(house)
    .bind(since)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|(h,)| uint(h)).collect())
}

/// `item`'s prices in a house's latest snapshot, and when that was; `None` when it isn't on
/// sale there now (or nothing was collected).
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region, house))]
pub async fn item_now(
    db: &SqlitePool,
    region: Region,
    house: u32,
    item: u32,
) -> anyhow::Result<Option<(i64, auctions::ItemPrices)>> {
    let Some(at) = latest_snapshot_at(db, region, house).await? else {
        return Ok(None);
    };
    let row: Option<(i64, i64, i64, i64)> = sqlx::query_as(
        "SELECT min_price, median_price, quantity, auctions FROM auction_snapshots
         WHERE region = ? AND house = ? AND at = ? AND item = ?",
    )
    .bind(region.as_str())
    .bind(house)
    .bind(at)
    .bind(item)
    .fetch_optional(db)
    .await?;
    Ok(row.map(|(min, median, quantity, n)| {
        (
            at,
            auctions::ItemPrices {
                item,
                min_price: uint(min),
                median_price: uint(median),
                quantity: uint(quantity),
                auctions: uint(n),
            },
        )
    }))
}

/// `items`' prices in a house's latest snapshot taken at or after `since`, and when it was
/// taken; `None` without one that recent, so an old snapshot never passes for now. Looks each
/// item up by key, like [`item_now`].
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region, house))]
pub async fn items_now(
    db: &SqlitePool,
    region: Region,
    house: u32,
    items: &[u32],
    since: i64,
) -> anyhow::Result<Option<(i64, Vec<auctions::ItemPrices>)>> {
    let Some(at) = latest_snapshot_at(db, region, house)
        .await?
        .filter(|&at| at >= since)
    else {
        return Ok(None);
    };
    let rows: Vec<(u32, i64, i64, i64, i64)> = sqlx::query_as(
        "SELECT item, min_price, median_price, quantity, auctions FROM auction_snapshots
         WHERE region = ? AND house = ? AND at = ?
           AND item IN (SELECT value FROM json_each(?))",
    )
    .bind(region.as_str())
    .bind(house)
    .bind(at)
    .bind(serde_json::to_string(items)?)
    .fetch_all(db)
    .await?;
    let prices = rows
        .into_iter()
        .map(|(item, min, median, quantity, n)| auctions::ItemPrices {
            item,
            min_price: uint(min),
            median_price: uint(median),
            quantity: uint(quantity),
            auctions: uint(n),
        })
        .collect();
    Ok(Some((at, prices)))
}

/// Adds `ids` to the items whose details are looked up, as seeing them at a house does: for
/// items priced without being sold there, such as a vendor's reagents.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn want_items(db: &SqlitePool, ids: &[u32]) -> anyhow::Result<()> {
    sqlx::query("INSERT OR IGNORE INTO items (id) SELECT value FROM json_each(?)")
        .bind(serde_json::to_string(ids)?)
        .execute(db)
        .await?;
    Ok(())
}

/// Whether `item` was ever seen at an auction house (every item seen gets a row).
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn item_seen(db: &SqlitePool, item: u32) -> anyhow::Result<bool> {
    let row: Option<(i64,)> = sqlx::query_as("SELECT 1 FROM items WHERE id = ?")
        .bind(item)
        .fetch_optional(db)
        .await?;
    Ok(row.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use zesquad_core::auctions::{DAY, ItemPrices, Snapshot};

    /// Sales without a dearest unit, as summed.
    fn sold(item: u32, sold: u64, value: u64) -> zesquad_core::sales::ItemSales {
        zesquad_core::sales::ItemSales {
            item,
            sold,
            value,
            high: 0,
        }
    }

    async fn temp_db() -> (tempfile::TempDir, SqlitePool) {
        let dir = tempfile::tempdir().unwrap();
        let db = open(&dir.path().join("test.db"), Region::Eu).await.unwrap();
        (dir, db)
    }

    fn snapshot(fingerprint: u64, median: u64) -> Snapshot {
        Snapshot {
            items: vec![ItemPrices {
                item: 2589,
                min_price: median / 2,
                median_price: median,
                quantity: 10,
                auctions: 2,
            }],
            fingerprint,
        }
    }

    #[tokio::test]
    async fn fetches_in_the_same_second_each_show() {
        let (_dir, db) = temp_db().await;
        sqlx::query("INSERT INTO squads (id, name, created_at, region) VALUES ('s', 'S', 0, 'eu')")
            .execute(&db)
            .await
            .unwrap();
        let name = CharacterName::new("Aldric", "Thornwood").unwrap();
        add_character(&db, "s", Region::Eu, &name, &[], false)
            .await
            .unwrap();
        let cache = ArmoryCache::default();
        // Far quicker than a second each.
        for level in 1..=20 {
            let summary = serde_json::json!({ "level": level });
            let fetched = Fetched::Found(vec![(Endpoint::Summary, summary)]);
            store(&db, "eu", &name.key(), fetched).await.unwrap();
            let shown = members(&db, &cache, "s").await.unwrap();
            assert_eq!(shown[0].armory.profile.level, Some(level));
        }
    }

    #[tokio::test]
    async fn unchanged_dumps_are_not_stored_twice() {
        let (_dir, db) = temp_db().await;
        assert!(
            store_auctions(&db, Region::Eu, 110, 100, &snapshot(1, 10))
                .await
                .unwrap()
        );
        assert!(
            !store_auctions(&db, Region::Eu, 110, 200, &snapshot(1, 10))
                .await
                .unwrap()
        );
        assert_eq!(
            auctions_checked_at(&db, Region::Eu, 110).await.unwrap(),
            Some(200)
        );
        let (at, _) = latest_auctions(&db, Region::Eu, 110)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(at, 100, "the repeat isn't a new snapshot");
        assert!(
            store_auctions(&db, Region::Eu, 110, 300, &snapshot(2, 10))
                .await
                .unwrap()
        );
        // Same auctions in another house or region are that house's own.
        assert!(
            store_auctions(&db, Region::Us, 110, 300, &snapshot(2, 10))
                .await
                .unwrap()
        );
        assert_eq!(latest_auctions(&db, Region::Eu, 111).await.unwrap(), None);
    }

    #[tokio::test]
    async fn failures_keep_the_snapshots() {
        let (_dir, db) = temp_db().await;
        store_auctions(&db, Region::Eu, 110, 100, &snapshot(1, 10))
            .await
            .unwrap();
        auctions_failed(&db, Region::Eu, 110, 200, "503")
            .await
            .unwrap();
        assert_eq!(
            auctions_checked_at(&db, Region::Eu, 110).await.unwrap(),
            Some(200)
        );
        assert!(
            latest_auctions(&db, Region::Eu, 110)
                .await
                .unwrap()
                .is_some()
        );
        // The fingerprint survives a failure, so the same dump afterwards isn't stored again.
        assert!(
            !store_auctions(&db, Region::Eu, 110, 300, &snapshot(1, 10))
                .await
                .unwrap()
        );
    }

    #[tokio::test]
    async fn finished_days_are_condensed_and_old_snapshots_pruned() {
        let (_dir, db) = temp_db().await;
        let first_day = 20_000 * DAY;
        // Day 0: three snapshots; day 1: one.
        for (i, (at, median)) in [
            (first_day, 100),
            (first_day + 3600, 140),
            (first_day + 7200, 120),
            (first_day + DAY, 90),
        ]
        .into_iter()
        .enumerate()
        {
            store_auctions(&db, Region::Eu, 110, at, &snapshot(i as u64, median))
                .await
                .unwrap();
        }

        // During day 1, only day 0 is finished.
        condense_auctions(&db, Region::Eu, 110, first_day + DAY + 60, 7)
            .await
            .unwrap();
        let days = daily_auctions(&db, Region::Eu, 110, 20_000).await.unwrap();
        assert_eq!(days.len(), 1);
        assert_eq!(
            (
                days[0].min_price,
                days[0].median_price,
                days[0].max_price,
                days[0].snapshots,
                days[0].auctions
            ),
            (50, 120, 140, 3, 2)
        );
        assert_eq!(
            daily_auctions(&db, Region::Eu, 110, 20_001).await.unwrap(),
            []
        );

        // A week on, day 0's snapshots go; day 1 is condensed on the way, and its snapshots
        // stay while they're within the week.
        condense_auctions(&db, Region::Eu, 110, first_day + 8 * DAY, 7)
            .await
            .unwrap();
        assert_eq!(
            daily_auctions(&db, Region::Eu, 110, 20_001)
                .await
                .unwrap()
                .len(),
            1
        );
        let left: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM auction_snapshots")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(left.0, 1);
        let times: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM auction_snapshot_times")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(times.0, 1, "snapshot times are pruned with the snapshots");
        assert_eq!(
            daily_auctions(&db, Region::Eu, 110, 20_000)
                .await
                .unwrap()
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn sales_are_kept_with_their_snapshot_then_condensed() {
        use zesquad_core::sales::Sales;

        let (_dir, db) = temp_db().await;
        let first_day = 20_000 * DAY;
        // Day 0: the first snapshot (nothing to compare), then two compared an hour apart;
        // day 1: one more.
        let rounds = [
            (first_day, None),
            (first_day + 3_600, Some(vec![sold(2589, 4, 40)])),
            (
                first_day + 7_200,
                Some(vec![sold(2589, 2, 30), sold(4306, 1, 150)]),
            ),
            (first_day + DAY, Some(vec![sold(2589, 1, 10)])),
        ];
        for (i, (at, items)) in rounds.into_iter().enumerate() {
            let sales = items.map(|items| Sales {
                seconds: 3_600,
                items,
            });
            let listings = [u8::try_from(i).unwrap()];
            let turnover = Turnover {
                taken: at - 60,
                listings: &listings,
                sales: sales.as_ref(),
            };
            let snapshot = snapshot(i as u64, 10);
            store_auctions_with(&db, Region::Eu, 110, at, &snapshot, Some(&turnover))
                .await
                .unwrap();
        }
        // The last listings are kept for the next dumps.
        assert_eq!(
            last_listings(&db, Region::Eu, 110).await.unwrap(),
            Some((first_day + DAY - 60, vec![3]))
        );
        // A repeat of the last auctions keeps nothing new.
        let turnover = Turnover {
            taken: first_day + DAY + 3_540,
            listings: &[9],
            sales: Some(&Sales {
                seconds: 3_600,
                items: vec![sold(2589, 99, 990)],
            }),
        };
        let repeat = snapshot(3, 10);
        let stored = store_auctions_with(
            &db,
            Region::Eu,
            110,
            first_day + DAY + 3_600,
            &repeat,
            Some(&turnover),
        )
        .await
        .unwrap();
        assert!(!stored);
        assert_eq!(
            last_listings(&db, Region::Eu, 110).await.unwrap(),
            Some((first_day + DAY - 60, vec![3]))
        );

        // Day 0's sales, summed, over the two hours compared; other houses have none.
        let first = sales_since(&db, Region::Eu, 110, None, first_day)
            .await
            .unwrap();
        assert_eq!(first.seconds, 3 * 3_600);
        assert_eq!(first.items, [sold(2589, 7, 80), sold(4306, 1, 150)]);
        let only = sales_since(&db, Region::Eu, 110, Some(&[4306]), first_day)
            .await
            .unwrap();
        assert_eq!(only.items, [sold(4306, 1, 150)]);
        assert_eq!(
            sales_since(&db, Region::Eu, 111, None, first_day)
                .await
                .unwrap(),
            Sales::default()
        );

        // Condensed by day, and pruned with the snapshots a week on.
        condense_auctions(&db, Region::Eu, 110, first_day + 8 * DAY, 7)
            .await
            .unwrap();
        let daily: Vec<(i64, u32, i64, i64)> = sqlx::query_as(
            "SELECT day, item, sold, value FROM auction_daily_sales ORDER BY day, item",
        )
        .fetch_all(&db)
        .await
        .unwrap();
        assert_eq!(
            daily,
            [
                (20_000, 2589, 6, 70),
                (20_000, 4306, 1, 150),
                (20_001, 2589, 1, 10)
            ]
        );
        let days: Vec<(i64, i64)> =
            sqlx::query_as("SELECT day, compared FROM auction_days ORDER BY day")
                .fetch_all(&db)
                .await
                .unwrap();
        assert_eq!(days, [(20_000, 7_200), (20_001, 3_600)]);
        let left: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM auction_sales")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(left.0, 1, "day 1's stay within the week");
    }

    #[tokio::test]
    async fn sales_of_a_few_items_are_the_same_as_picked_from_every_items() {
        use zesquad_core::sales::Sales;

        let (_dir, db) = temp_db().await;
        // Two days of hourly snapshots in three houses: item n sells about every n hours, and
        // every seventh snapshot wasn't compared.
        for (region, house) in [(Region::Eu, 110), (Region::Eu, 113), (Region::Us, 110)] {
            for hour in 0..48_i64 {
                let n = u64::try_from(hour).unwrap() + u64::from(house);
                let items = (1..=12)
                    .filter(|&item| n.is_multiple_of(u64::from(item)))
                    .map(|item| sold(item, 1 + n % 7, n * u64::from(item)))
                    .collect();
                let sales = Sales {
                    seconds: 3_600,
                    items,
                };
                let at = hour * 3_600;
                let turnover = Turnover {
                    taken: at,
                    listings: &[],
                    sales: (hour % 7 != 0).then_some(&sales),
                };
                store_auctions_with(&db, region, house, at, &snapshot(n, 10), Some(&turnover))
                    .await
                    .unwrap();
            }
        }
        for (region, house, since) in [
            (Region::Eu, 110, 0),
            (Region::Eu, 113, 86_400),
            (Region::Eu, 113, 86_401),
            (Region::Us, 110, 47 * 3_600),
            (Region::Us, 110, 48 * 3_600),
            (Region::Us, 113, 0),
        ] {
            let every = sales_since(&db, region, house, None, since).await.unwrap();
            // None, one, one twice, some never sold, and all of them.
            let all: Vec<u32> = (1..=12).collect();
            for items in [&[][..], &[1], &[7, 7], &[3, 99, 12, 5], &all] {
                let few = sales_since(&db, region, house, Some(items), since)
                    .await
                    .unwrap();
                let mut picked = every.clone();
                picked.items.retain(|s| items.contains(&s.item));
                assert_eq!(few, picked, "{region} {house} since {since}: {items:?}");
            }
        }
        let sales = sales_since(&db, Region::Eu, 110, None, 0).await.unwrap();
        assert_eq!((sales.seconds, sales.items.len()), (41 * 3_600, 12));
    }

    #[tokio::test]
    async fn price_series_and_status_over_the_snapshots_kept() {
        let (_dir, db) = temp_db().await;
        assert_eq!(
            house_status(&db, Region::Eu, 110).await.unwrap().snapshots,
            0
        );
        for (i, (at, median)) in [(100, 10), (200, 30), (300, 23)].into_iter().enumerate() {
            store_auctions(&db, Region::Eu, 110, at, &snapshot(i as u64, median))
                .await
                .unwrap();
        }
        let series = price_series(&db, Region::Eu, 110, &[2589, 999], 200)
            .await
            .unwrap();
        assert_eq!(
            series,
            [
                PricePoint {
                    item: 2589,
                    at: 200,
                    median: 30
                },
                PricePoint {
                    item: 2589,
                    at: 300,
                    median: 23
                },
            ],
            "items not on sale are left out"
        );
        assert_eq!(
            price_series(&db, Region::Eu, 110, &[2589], 0)
                .await
                .unwrap()
                .len(),
            3
        );
        assert_eq!(
            price_series(&db, Region::Eu, 111, &[2589], 0)
                .await
                .unwrap(),
            []
        );

        let status = house_status(&db, Region::Eu, 110).await.unwrap();
        assert_eq!(
            (
                status.snapshots,
                status.first_at,
                status.last_at,
                status.last_items
            ),
            (3, Some(100), Some(300), 1)
        );
        assert_eq!(status.checked_at, Some(300));
    }

    #[tokio::test]
    async fn snapshots_are_only_pruned_once_condensed() {
        let (_dir, db) = temp_db().await;
        let first_day = 20_000 * DAY;
        store_auctions(&db, Region::Eu, 110, first_day, &snapshot(1, 10))
            .await
            .unwrap();
        // Nothing condensed for this house yet and today is day 0: nothing goes.
        condense_auctions(&db, Region::Eu, 110, first_day + 60, 0)
            .await
            .unwrap();
        assert!(
            latest_auctions(&db, Region::Eu, 110)
                .await
                .unwrap()
                .is_some()
        );
    }
}

// ---- item details ----

/// Items to ask Battle.net about next, at most `limit`: those never asked about first, then
/// those it didn't have before `missing_before`, then those whose ask failed before
/// `failed_before`.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn items_due(
    db: &SqlitePool,
    missing_before: i64,
    failed_before: i64,
    limit: u32,
) -> anyhow::Result<Vec<u32>> {
    let rows: Vec<(u32,)> = sqlx::query_as(
        "SELECT id FROM items
         WHERE fetched_at IS NULL
            OR (name IS NULL AND error IS NULL AND fetched_at < ?)
            OR (name IS NULL AND error IS NOT NULL AND fetched_at < ?)
         ORDER BY fetched_at, id
         LIMIT ?",
    )
    .bind(missing_before)
    .bind(failed_before)
    .bind(limit)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|(id,)| id).collect())
}

/// What asking Battle.net about an item came to.
pub enum ItemFetch<'a> {
    Found {
        item: &'a zesquad_core::items::Item,
        source: zesquad_core::items::Source,
        json: &'a str,
    },
    /// No item data has it.
    Missing,
    Failed(&'a str),
}

/// Stores what asking about an item came to. A failure keeps details found before.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn store_item(
    db: &SqlitePool,
    id: u32,
    at: i64,
    fetch: ItemFetch<'_>,
) -> anyhow::Result<()> {
    let query = match fetch {
        ItemFetch::Found { item, source, json } => sqlx::query(
            "INSERT INTO items
                (id, fetched_at, source, name, quality, class_id, subclass_id, sell_price, json, error)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, NULL)
             ON CONFLICT (id) DO UPDATE SET fetched_at = excluded.fetched_at,
                source = excluded.source, name = excluded.name, quality = excluded.quality,
                class_id = excluded.class_id, subclass_id = excluded.subclass_id,
                sell_price = excluded.sell_price, json = excluded.json, error = NULL",
        )
        .bind(id)
        .bind(at)
        .bind(source.as_str())
        .bind(&item.name)
        .bind(&item.quality)
        .bind(item.class_id)
        .bind(item.subclass_id)
        .bind(item.sell_price.map(int))
        .bind(json),
        ItemFetch::Missing => sqlx::query(
            "INSERT INTO items (id, fetched_at) VALUES (?, ?)
             ON CONFLICT (id) DO UPDATE SET fetched_at = excluded.fetched_at,
                source = NULL, name = NULL, quality = NULL, class_id = NULL,
                subclass_id = NULL, sell_price = NULL, json = NULL, error = NULL",
        )
        .bind(id)
        .bind(at),
        ItemFetch::Failed(error) => sqlx::query(
            "INSERT INTO items (id, fetched_at, error) VALUES (?, ?, ?)
             ON CONFLICT (id) DO UPDATE SET fetched_at = excluded.fetched_at, error = excluded.error",
        )
        .bind(id)
        .bind(at)
        .bind(error),
    };
    query.execute(db).await?;
    Ok(())
}

/// Items whose icon to ask Battle.net about next, at most `limit`: never asked first, then
/// those without one before `missing_before`, then failed asks before `failed_before`.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn icons_due(
    db: &SqlitePool,
    missing_before: i64,
    failed_before: i64,
    limit: u32,
) -> anyhow::Result<Vec<u32>> {
    let rows: Vec<(u32,)> = sqlx::query_as(
        "SELECT id FROM items
         WHERE icon_fetched_at IS NULL
            OR (icon IS NULL AND icon_error IS NULL AND icon_fetched_at < ?)
            OR (icon IS NULL AND icon_error IS NOT NULL AND icon_fetched_at < ?)
         ORDER BY icon_fetched_at, id
         LIMIT ?",
    )
    .bind(missing_before)
    .bind(failed_before)
    .bind(limit)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|(id,)| id).collect())
}

/// What asking for an item's icon came to.
pub enum IconFetch<'a> {
    Found(u32),
    /// The item has no icon, or Battle.net has no media for it.
    Missing,
    Failed(&'a str),
}

/// Stores what asking for an item's icon came to. A failure keeps an icon found before.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn store_icon(
    db: &SqlitePool,
    id: u32,
    at: i64,
    fetch: IconFetch<'_>,
) -> anyhow::Result<()> {
    let query = match fetch {
        IconFetch::Found(icon) => sqlx::query(
            "UPDATE items SET icon = ?, icon_fetched_at = ?, icon_error = NULL WHERE id = ?",
        )
        .bind(icon)
        .bind(at)
        .bind(id),
        IconFetch::Missing => sqlx::query(
            "UPDATE items SET icon = NULL, icon_fetched_at = ?, icon_error = NULL WHERE id = ?",
        )
        .bind(at)
        .bind(id),
        IconFetch::Failed(error) => {
            sqlx::query("UPDATE items SET icon_fetched_at = ?, icon_error = ? WHERE id = ?")
                .bind(at)
                .bind(error)
                .bind(id)
        }
    };
    query.execute(db).await?;
    Ok(())
}

/// How far the item details have got.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ItemCounts {
    /// Items seen at the auction houses.
    pub seen: i64,
    /// With details from Forever's item data, and from Classic's.
    pub forever: i64,
    pub classic: i64,
    /// Asked about, but no item data has them.
    pub missing: i64,
    /// Whose last ask failed.
    pub failed: i64,
    /// With an icon.
    pub icons: i64,
}

/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn item_counts(db: &SqlitePool) -> anyhow::Result<ItemCounts> {
    let (seen, forever, classic, missing, failed, icons): (i64, i64, i64, i64, i64, i64) =
        sqlx::query_as(
            "SELECT COUNT(*),
                COALESCE(SUM(source = 'forever'), 0),
                COALESCE(SUM(source = 'classic'), 0),
                COALESCE(SUM(fetched_at IS NOT NULL AND name IS NULL AND error IS NULL), 0),
                COALESCE(SUM(name IS NULL AND error IS NOT NULL), 0),
                COUNT(icon)
         FROM items",
        )
        .fetch_one(db)
        .await?;
    Ok(ItemCounts {
        seen,
        forever,
        classic,
        missing,
        failed,
        icons,
    })
}

/// An item's name, if known.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn item_name(db: &SqlitePool, id: u32) -> anyhow::Result<Option<String>> {
    let row: Option<(Option<String>,)> = sqlx::query_as("SELECT name FROM items WHERE id = ?")
        .bind(id)
        .fetch_optional(db)
        .await?;
    Ok(row.and_then(|(name,)| name))
}

/// An item found by name.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct FoundItem {
    pub id: u32,
    pub name: String,
    pub quality: String,
    pub icon: Option<u32>,
    /// What a vendor pays for one, copper; `None` when it can't be sold or isn't known.
    pub sell_price: Option<i64>,
}

impl FoundItem {
    /// What a vendor pays for one, copper, if it can be sold.
    #[must_use]
    pub fn vendor(&self) -> Option<u64> {
        self.sell_price.map(uint)
    }
}

/// Items whose name contains `search` (as tidied by `zesquad_core::items::search`), any case:
/// names starting with it first, then shorter names, then by name. At most `limit`, and
/// whether there were more.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn search_items(
    db: &SqlitePool,
    search: &str,
    limit: u32,
) -> anyhow::Result<(Vec<FoundItem>, bool)> {
    use zesquad_core::items::{contains_pattern, prefix_pattern};
    let mut found: Vec<FoundItem> = sqlx::query_as(
        "SELECT id, name, COALESCE(quality, '') AS quality, icon, sell_price FROM items
         WHERE name LIKE ? ESCAPE '\\'
         ORDER BY name LIKE ? ESCAPE '\\' DESC, length(name), name, id
         LIMIT ?",
    )
    .bind(contains_pattern(search))
    .bind(prefix_pattern(search))
    .bind(limit + 1)
    .fetch_all(db)
    .await?;
    let more = found.len() > limit as usize;
    found.truncate(limit as usize);
    Ok((found, more))
}

/// The trade goods of `subclass` (see `zesquad_core::items::Material`) ever seen at a house,
/// by item level, then name: cloth from Linen to Felcloth.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn trade_goods(db: &SqlitePool, subclass: u32) -> anyhow::Result<Vec<FoundItem>> {
    Ok(sqlx::query_as(
        "SELECT id, name, COALESCE(quality, '') AS quality, icon, sell_price FROM items
         WHERE class_id = ? AND subclass_id = ? AND name IS NOT NULL
         ORDER BY COALESCE(json_extract(json, '$.level'), 0), name, id",
    )
    .bind(zesquad_core::items::TRADE_GOODS)
    .bind(subclass)
    .fetch_all(db)
    .await?)
}

/// The known items among `ids`, in no particular order.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn items_by_id(db: &SqlitePool, ids: &[u32]) -> anyhow::Result<Vec<FoundItem>> {
    Ok(sqlx::query_as(
        "SELECT id, name, COALESCE(quality, '') AS quality, icon, sell_price FROM items
         WHERE id IN (SELECT value FROM json_each(?)) AND name IS NOT NULL",
    )
    .bind(serde_json::to_string(ids)?)
    .fetch_all(db)
    .await?)
}

/// The icons known for `ids`, by item id; items without one are left out.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn item_icons(db: &SqlitePool, ids: &[u64]) -> anyhow::Result<HashMap<u64, u32>> {
    let rows: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT id, icon FROM items
         WHERE id IN (SELECT value FROM json_each(?)) AND icon IS NOT NULL",
    )
    .bind(serde_json::to_string(ids)?)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|(id, icon)| Some((u64::try_from(id).ok()?, u32::try_from(icon).ok()?)))
        .collect())
}

/// What vendors charge for one of each of `ids` that has a price, copper: the item data's
/// `purchase_price` for its `purchase_quantity`. Only meaningful for items vendors sell; the
/// data has a price for most items whether or not any vendor does.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn buy_prices(db: &SqlitePool, ids: &[u32]) -> anyhow::Result<HashMap<u32, u64>> {
    let rows: Vec<(u32, i64)> = sqlx::query_as(
        "SELECT id, json_extract(json, '$.purchase_price')
                    / MAX(COALESCE(json_extract(json, '$.purchase_quantity'), 1), 1)
         FROM items
         WHERE id IN (SELECT value FROM json_each(?))
           AND json_extract(json, '$.purchase_price') > 0",
    )
    .bind(serde_json::to_string(ids)?)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|(id, p)| (id, uint(p))).collect())
}

// ---- auction overview ----

/// What a vendor pays for each item that can be sold, by item.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn vendor_prices(db: &SqlitePool) -> anyhow::Result<HashMap<u32, u64>> {
    let rows: Vec<(u32, i64)> =
        sqlx::query_as("SELECT id, sell_price FROM items WHERE sell_price IS NOT NULL")
            .fetch_all(db)
            .await?;
    Ok(rows.into_iter().map(|(id, p)| (id, uint(p))).collect())
}

/// When vendor prices were last stored and how many were then, as a round of lookups stores its
/// items one by one under one time; `None` before any were. Items without a price don't count.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all)]
pub async fn vendor_prices_changed(db: &SqlitePool) -> anyhow::Result<Option<(i64, i64)>> {
    // Read off the index on `fetched_at` from its end, so only the latest items are looked at.
    Ok(sqlx::query_as(
        "SELECT fetched_at, COUNT(*) FROM items
         WHERE sell_price IS NOT NULL AND fetched_at IS NOT NULL
         GROUP BY fetched_at ORDER BY fetched_at DESC LIMIT 1",
    )
    .fetch_optional(db)
    .await?)
}

/// The last finished day condensed for a house (days since the epoch, UTC), if any.
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region, house))]
pub async fn condensed_through(
    db: &SqlitePool,
    region: Region,
    house: u32,
) -> anyhow::Result<Option<i64>> {
    let row: Option<(Option<i64>,)> = sqlx::query_as(
        "SELECT condensed_through FROM auction_houses WHERE region = ? AND house = ?",
    )
    .bind(region.as_str())
    .bind(house)
    .fetch_optional(db)
    .await?;
    Ok(row.and_then(|(day,)| day))
}

/// A house's typical price of every item on a finished day, with its auctions and units sold
/// (0 for a day condensed before auctions were kept, so it doesn't count as a market).
///
/// # Errors
///
/// On database errors.
#[tracing::instrument(skip_all, fields(%region, house))]
pub async fn day_prices(
    db: &SqlitePool,
    region: Region,
    house: u32,
    day: i64,
) -> anyhow::Result<Vec<zesquad_core::market::DayPrice>> {
    let rows: Vec<(u32, i64, i64, i64, i64, i64)> = sqlx::query_as(
        "SELECT d.item, d.median_price, d.quantity, d.snapshots, COALESCE(d.auctions, 0),
                COALESCE(s.sold, 0)
         FROM auction_daily d
         LEFT JOIN auction_daily_sales s
           ON s.region = d.region AND s.house = d.house AND s.day = d.day AND s.item = d.item
         WHERE d.region = ? AND d.house = ? AND d.day = ?",
    )
    .bind(region.as_str())
    .bind(house)
    .bind(day)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(
            |(item, median, quantity, snapshots, auctions, sold)| zesquad_core::market::DayPrice {
                item,
                median: uint(median),
                quantity: uint(quantity),
                snapshots: uint(snapshots),
                auctions: uint(auctions),
                sold: uint(sold),
            },
        )
        .collect())
}
