use laravel::db::{self, Condition};
use laravel::model::{HasMany, create, model, row, update};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;
use zesquad_core::Region;
use zesquad_core::guild::{Endpoint, Slug};
use zesquad_core::refresh::{self, Status};

use super::{GuildDocument, Text};

/// A guild someone opened the page of, and where fetching it stands.
#[model]
pub struct Guild {
    pub id: i64,
    pub region: Text<Region>,
    pub slug: Text<Slug>,
    #[default]
    pub status: Text<Status>,
    /// Last time the Armory was asked about it, successfully or not.
    pub fetched_at: Option<Timestamp>,
    /// Why the last fetch failed.
    pub error: Option<String>,
    /// Last time someone opened its page, to the hour.
    pub viewed_at: Timestamp,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[has_many]
    pub documents: HasMany<GuildDocument>,
}

impl Guild {
    /// The guild with this address.
    pub fn at(region: Region, slug: &Slug) -> Condition {
        Self::region.eq(Text(region)) & Self::slug.eq(Text(slug.clone()))
    }

    /// Guilds whose page someone opened lately. The others aren't refreshed.
    pub fn is_followed() -> Condition {
        Self::viewed_at.ge(laravel::now().minus(7.days()))
    }

    /// The guild with this address, if anyone opened its page before. The throttle and the page
    /// share one look-up.
    #[laravel::once]
    pub async fn opened(region: Region, slug: Slug) -> laravel::Result<Option<Self>> {
        Self::first_where(Self::at(region, &slug)).await
    }

    /// Starts following a guild: its first fetch is due at once.
    pub async fn follow(region: Region, slug: &Slug) -> laravel::Result<Self> {
        Self::first_or_create(
            Self::at(region, slug),
            create!(Self {
                viewed_at: laravel::now(),
                ..
            }),
        )
        .await
    }

    /// Notes that someone opened the guild's page, which keeps it refreshed. Written at most
    /// hourly, so polling and paging don't write on every request.
    pub async fn viewed(&mut self) -> laravel::Result<()> {
        let now = laravel::now();
        if self.viewed_at > now.minus(1.hours()).timestamp() {
            return Ok(());
        }

        update!(self { viewed_at: now }).await
    }

    /// Whether what's known of it is older than `interval` seconds.
    pub fn is_due(&self, interval: i64) -> bool {
        let now = laravel::now().timestamp().as_second();

        refresh::is_due(
            *self.status,
            self.fetched_at.map(Timestamp::as_second),
            now,
            interval,
        )
    }

    /// Records what the Armory said about it.
    pub async fn found(&mut self, documents: Vec<(Endpoint, Value)>) -> laravel::Result<()> {
        db::transaction(async |_| {
            self.fetched(Status::Found).await?;
            self.documents().delete().await?;
            let guild = &*self;
            GuildDocument::insert(documents.into_iter().map(|(endpoint, body)| {
                row!(GuildDocument {
                    guild,
                    endpoint: Text(endpoint),
                    body
                })
            }))
            .await?;

            Ok(())
        })
        .await
    }

    /// Records that the Armory doesn't know it.
    pub async fn not_found(&mut self) -> laravel::Result<()> {
        db::transaction(async |_| {
            self.fetched(Status::NotFound).await?;
            self.documents().delete().await?;

            Ok(())
        })
        .await
    }

    /// Records that asking failed; the documents from the last good fetch stay.
    pub async fn failed(&mut self, error: &laravel::Error) -> laravel::Result<()> {
        update!(self {
            status: Text(Status::Failed),
            fetched_at: laravel::now(),
            error: error.to_string(),
        })
        .await
    }

    async fn fetched(&mut self, status: Status) -> laravel::Result<()> {
        update!(self {
            status: Text(status),
            fetched_at: laravel::now(),
            error: None::<String>,
        })
        .await
    }
}
