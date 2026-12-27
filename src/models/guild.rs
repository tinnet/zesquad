use laravel::{db, task};
use serde::Deserialize;
use serde_json::Value;
use zesquad_core::Region;
use zesquad_core::guild::{self, Endpoint, Member, Slug};
use zesquad_core::refresh::{Status, is_due};

use super::UnixTime;

/// Guilds whose page nobody opened for this long aren't refreshed.
const INTEREST: i64 = 7 * 86_400;

/// Which guild: its region and slug, as in its page's address.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Deserialize)]
#[serde(try_from = "(String, String)")]
pub struct GuildKey {
    pub region: Region,
    pub slug: Slug,
}

impl TryFrom<(String, String)> for GuildKey {
    type Error = laravel::Error;

    fn try_from((region, slug): (String, String)) -> laravel::Result<Self> {
        Ok(Self {
            region: region.parse()?,
            slug: Slug::parse(&slug)?,
        })
    }
}

/// A guild someone opened the page of, and where fetching it stands.
#[derive(Clone, Debug, Default, db::FromRow)]
pub struct Guild {
    status: String,
    pub fetched_at: Option<UnixTime>,
}

/// What a guild's stored documents add up to.
#[derive(Debug, Default)]
pub struct GuildData {
    pub guild: guild::Guild,
    pub members: Vec<Member>,
    /// The Armory has answered for this guild (kept through a failed refresh).
    pub answered: bool,
}

#[derive(db::FromRow)]
struct Due {
    region: String,
    slug: String,
    status: String,
    fetched_at: Option<i64>,
}

#[derive(db::FromRow)]
struct Document {
    endpoint: String,
    body: String,
}

impl Guild {
    pub fn status(&self) -> Status {
        Status::parse(&self.status)
    }

    /// A guild as stored, if anyone opened its page before.
    pub async fn find(key: &GuildKey) -> laravel::Result<Option<Self>> {
        let (region, slug) = key.columns();

        db::query!(
            "SELECT status, fetched_at FROM guilds WHERE region = {region} AND slug = {slug}"
        )
        .select_one_as()
        .await
    }

    /// Starts following a guild: its first fetch is due at once.
    pub async fn follow(key: &GuildKey) -> laravel::Result<()> {
        let ((region, slug), now) = (key.columns(), UnixTime::now());

        db::query!(
            "INSERT INTO guilds (region, slug, viewed_at) VALUES ({region}, {slug}, {now})
             ON CONFLICT DO NOTHING"
        )
        .insert()
        .await
        .map(drop)
    }

    /// Notes that someone opened the guild's page, which keeps it refreshed. Written at most
    /// hourly, so polling and paging don't write on every request.
    pub async fn viewed(key: &GuildKey) -> laravel::Result<()> {
        let ((region, slug), now) = (key.columns(), UnixTime::now());
        let an_hour_ago = now.0 - 3600;

        db::query!(
            "UPDATE guilds SET viewed_at = {now}
             WHERE region = {region} AND slug = {slug} AND viewed_at <= {an_hour_ago}"
        )
        .update()
        .await
        .map(drop)
    }

    /// Guilds whose data is older than `interval` seconds, among those viewed lately, oldest
    /// first. Rows with a region this version doesn't know are skipped.
    pub async fn due(interval: i64) -> laravel::Result<Vec<GuildKey>> {
        let now = UnixTime::now().0;
        let viewed_since = now - INTEREST;
        let rows: Vec<Due> = db::query!(
            "SELECT region, slug, status, fetched_at FROM guilds
             WHERE viewed_at >= {viewed_since}
             ORDER BY fetched_at IS NOT NULL, fetched_at"
        )
        .select_as()
        .await?;

        Ok(rows
            .into_iter()
            .filter(|row| is_due(Status::parse(&row.status), row.fetched_at, now, interval))
            .filter_map(|row| (row.region, row.slug).try_into().ok())
            .collect())
    }

    /// Records what the Armory said about it.
    pub async fn found(key: &GuildKey, documents: &[(Endpoint, Value)]) -> laravel::Result<()> {
        let (region, slug) = key.columns();

        db::transaction(async |_| {
            Self::fetched(key, Status::Found, None).await?;
            Self::forget_documents(key).await?;
            for (endpoint, body) in documents {
                let (endpoint, body) = (endpoint.as_str(), body.to_string());
                db::query!(
                    "INSERT INTO guild_documents (region, slug, endpoint, body)
                     VALUES ({region}, {slug}, {endpoint}, {body})"
                )
                .insert()
                .await?;
            }

            Ok(())
        })
        .await
    }

    /// Records that the Armory doesn't know it.
    pub async fn not_found(key: &GuildKey) -> laravel::Result<()> {
        db::transaction(async |_| {
            Self::fetched(key, Status::NotFound, None).await?;

            Self::forget_documents(key).await
        })
        .await
    }

    /// Records that asking failed; the documents from the last good fetch stay.
    pub async fn failed(key: &GuildKey, error: &str) -> laravel::Result<()> {
        Self::fetched(key, Status::Failed, Some(error)).await
    }

    async fn fetched(key: &GuildKey, status: Status, error: Option<&str>) -> laravel::Result<()> {
        let ((region, slug), now) = (key.columns(), UnixTime::now());
        let status = status.as_str();

        db::query!(
            "UPDATE guilds SET status = {status}, fetched_at = {now}, error = {error}
             WHERE region = {region} AND slug = {slug}"
        )
        .update()
        .await
        .map(drop)
    }

    async fn forget_documents(key: &GuildKey) -> laravel::Result<()> {
        let (region, slug) = key.columns();

        db::query!("DELETE FROM guild_documents WHERE region = {region} AND slug = {slug}")
            .delete()
            .await
            .map(drop)
    }

    /// Reads and parses its stored documents, off the async threads: a big roster is most of a
    /// megabyte.
    pub async fn load(key: &GuildKey) -> laravel::Result<GuildData> {
        let (region, slug) = key.columns();
        let documents: Vec<Document> = db::query!(
            "SELECT endpoint, body FROM guild_documents WHERE region = {region} AND slug = {slug}"
        )
        .select_as()
        .await?;

        Ok(task::spawn_blocking(move || GuildData::parse(&documents)).await?)
    }
}

impl GuildKey {
    fn columns(&self) -> (&'static str, &str) {
        (self.region.as_str(), self.slug.as_str())
    }
}

impl GuildData {
    fn parse(documents: &[Document]) -> Self {
        let mut data = Self::default();
        for document in documents {
            let Ok(body) = serde_json::from_str::<Value>(&document.body) else {
                continue;
            };
            match Endpoint::parse(&document.endpoint) {
                Some(Endpoint::Guild) => {
                    data.guild = guild::Guild::parse(&body);
                    data.answered = true;
                }
                Some(Endpoint::Roster) => data.members = guild::roster(&body),
                None => {}
            }
        }

        data
    }
}
