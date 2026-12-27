use std::collections::HashSet;
use std::sync::Arc;

use laravel::db;
use laravel::model::{
    BelongsToMany, Faker, HasMany, HasOne, IntoCreate, Relation, create, factory, model, row,
    update,
};
use laravel::time::Timestamp;
use serde_json::Value;
use zesquad_core::armory::{Documents, Endpoint, Item as Worn, Profession, Profile};
use zesquad_core::refresh::{Status, is_due};
use zesquad_core::{CharacterName, Region};

use super::{
    ArmoryDocument, ArmoryLevel, ArmoryRender, ArmorySnapshot, Character, Item, RenderWait,
    StaleCard, Text,
};

/// A character as Battle.net knows it: what the Armory said about it, kept once for every squad
/// that has it.
#[model]
pub struct ArmoryCharacter {
    pub id: i64,
    pub region: Text<Region>,
    /// Lower-case name-surname, see `CharacterName::key`.
    pub key: String,
    /// Where looking it up stands.
    #[default]
    pub status: Text<Status>,
    pub fetched_at: Option<Timestamp>,
    /// Why the last fetch failed.
    pub error: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[has_many]
    pub characters: HasMany<Character>,
    #[has_many]
    pub documents: HasMany<ArmoryDocument>,
    #[has_many]
    pub snapshots: HasMany<ArmorySnapshot>,
    #[has_many]
    pub levels: HasMany<ArmoryLevel>,
    /// Everything it was ever seen wearing.
    #[belongs_to_many]
    pub worn_items: BelongsToMany<Item>,
    #[has_many]
    pub renders: HasMany<ArmoryRender>,
    #[has_one(latest_of_many)]
    pub latest_render: HasOne<Option<ArmoryRender>>,
    #[has_one]
    pub render_wait: HasOne<Option<RenderWait>>,
    #[has_many]
    pub stale_cards: HasMany<StaleCard>,
}

/// Makes characters that wait for their first lookup, in Europe.
#[must_use = "a factory makes nothing before `create`"]
#[factory(ArmoryCharacter)]
pub struct ArmoryCharacterFactory;

impl ArmoryCharacterFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<ArmoryCharacter> {
        create!(ArmoryCharacter {
            region: Text(Region::Eu),
            key: fake.unique().slug(),
        })
    }

    pub fn keyed(self, key: String) -> Self {
        self.state(move |character, _| character.key(&key))
    }

    /// Found at `level`.
    pub fn found(self, level: u64) -> Self {
        self.state(|character, _| {
            character
                .status(Text(Status::Found))
                .fetched_at(laravel::now())
        })
        .has(
            ArmoryCharacter::documents,
            ArmoryDocument::factory().with_level(level),
        )
    }
}

/// What the stored Armory documents of a character add up to. Cheap to clone.
#[derive(Debug, Default, Clone)]
pub struct Armory {
    pub profile: Arc<Profile>,
    /// The Armory has answered for this character (kept through a failed refresh).
    pub answered: bool,
}

/// What a character was seen with over time, each oldest first with when it was fetched.
pub struct History {
    pub levels: Vec<(i64, u64)>,
    pub equipment: Vec<(i64, Vec<Worn>)>,
    pub professions: Vec<(i64, Vec<Profession>)>,
}

impl Armory {
    pub fn parse(documents: impl IntoIterator<Item = (Endpoint, Value)>) -> Self {
        let mut parsed = Documents::default();
        for (endpoint, body) in documents {
            parsed.set(endpoint, body);
        }

        Self {
            profile: Arc::new(Profile::from_documents(&parsed)),
            answered: parsed.summary.is_some(),
        }
    }
}

impl ArmoryCharacter {
    /// The character called `name`; one nobody had before is due for its first fetch.
    pub async fn named(region: Region, name: &CharacterName) -> laravel::Result<Self> {
        Self::first_or_create(
            Self::region.eq(Text(region)) & Self::key.eq(name.key()),
            create!(ArmoryCharacter { .. }),
        )
        .await
    }

    /// Characters in at least one squad whose data is older than `interval` seconds, never
    /// fetched ones first. Ones in a region this version doesn't know are skipped.
    pub async fn due(interval: i64) -> laravel::Result<Vec<Self>> {
        let now = laravel::now().timestamp().as_second();
        let mut characters = Self::query()
            .filter(Self::region.is_in(Region::ALL.map(Text)))
            .has(Self::characters)
            .order_by(Self::fetched_at)
            .get()
            .await?;
        characters.retain(|character| {
            let fetched_at = character.fetched_at.map(Timestamp::as_second);

            is_due(*character.status, fetched_at, now, interval)
        });

        Ok(characters)
    }

    /// Reads and parses its stored documents; empty when it was never found.
    pub async fn read(&self) -> laravel::Result<Armory> {
        let documents = self.documents().get().await?;

        Ok(Armory::parse(
            documents.into_iter().map(|d| (d.endpoint.0, d.body)),
        ))
    }

    /// One of its stored documents.
    pub async fn document(&self, endpoint: Endpoint) -> laravel::Result<Option<Value>> {
        self.documents()
            .filter(ArmoryDocument::endpoint.eq(Text(endpoint)))
            .value(ArmoryDocument::body)
            .await
    }

    /// Records what the Armory said, which `profile` was read from: each document, a snapshot of
    /// those that differ from their last one, and what they say of its level and items.
    pub async fn found(
        &mut self,
        documents: Vec<(Endpoint, Value)>,
        profile: &Profile,
    ) -> laravel::Result<()> {
        db::transaction(async |_| {
            self.fetched(Status::Found, None).await?;
            for (endpoint, body) in &documents {
                self.keep_snapshot(*endpoint, body).await?;
            }
            self.documents().delete().await?;
            ArmoryDocument::insert(documents.into_iter().map(|(endpoint, body)| {
                row!(ArmoryDocument {
                    armory_character_id: self.id,
                    endpoint: Text(endpoint),
                    body,
                })
            }))
            .await?;
            self.keep_level(profile).await?;

            self.keep_worn_items(profile).await
        })
        .await
    }

    /// Records that the Armory doesn't know it.
    pub async fn not_found(&mut self) -> laravel::Result<()> {
        db::transaction(async |_| {
            self.fetched(Status::NotFound, None).await?;

            self.documents().delete().await.map(drop)
        })
        .await
    }

    /// Records that asking failed; the documents from the last good fetch stay.
    pub async fn failed(&mut self, error: &str) -> laravel::Result<()> {
        self.fetched(Status::Failed, Some(error)).await
    }

    async fn fetched(&mut self, status: Status, error: Option<&str>) -> laravel::Result<()> {
        update!(self {
            status: Text(status),
            fetched_at: laravel::now(),
            error,
        })
        .await
        .map(drop)
    }

    async fn keep_snapshot(&self, endpoint: Endpoint, body: &Value) -> laravel::Result<()> {
        let last = self
            .snapshots()
            .filter(ArmorySnapshot::endpoint.eq(Text(endpoint)))
            .order_by(ArmorySnapshot::id.desc())
            .value(ArmorySnapshot::body)
            .await?;
        if last.as_ref() != Some(body) {
            create!(self.snapshots() {
                endpoint: Text(endpoint),
                body,
                fetched_at: laravel::now(),
            })
            .await?;
        }

        Ok(())
    }

    async fn keep_level(&self, profile: &Profile) -> laravel::Result<()> {
        let last = self
            .levels()
            .order_by(ArmoryLevel::id.desc())
            .value(ArmoryLevel::level)
            .await?;
        if let Some(level) = profile.level.filter(|level| last != Some(*level)) {
            create!(self.levels() { level, seen_at: laravel::now() }).await?;
        }

        Ok(())
    }

    /// Worn items get a row like auctioned ones, so the item sync finds their icons.
    async fn keep_worn_items(&self, profile: &Profile) -> laravel::Result<()> {
        let worn: Vec<u32> = profile
            .gear
            .iter()
            .filter_map(|item| item.id?.try_into().ok())
            .collect();
        if worn.is_empty() {
            return Ok(());
        }

        Item::want(worn.iter().copied()).await?;
        self.worn_items().attach_missing(worn).await.map(drop)
    }

    /// The ids of everything it was ever seen wearing.
    pub async fn worn_item_ids(&self) -> laravel::Result<HashSet<u64>> {
        let ids = self.worn_items().query().pluck(Item::id).await?;

        Ok(ids.into_iter().map(u64::from).collect())
    }

    /// The level it had at `at`: the last one seen before then, or else the first seen from then
    /// on (a character is added before its first fetch). Its `levels` have to be loaded, oldest
    /// first.
    pub fn level_at(&self, at: Timestamp) -> Option<u64> {
        let before = self.levels.iter().rfind(|level| level.seen_at < at);

        before.or(self.levels.first()).map(|level| level.level)
    }

    /// What it was seen with over time. Its `levels` have to be loaded, oldest first.
    pub async fn history(&self) -> laravel::Result<History> {
        let kept = self
            .snapshots()
            .filter(
                ArmorySnapshot::endpoint
                    .is_in([Text(Endpoint::Equipment), Text(Endpoint::Professions)]),
            )
            .order_by(ArmorySnapshot::id)
            .get()
            .await?;
        let mut history = History {
            levels: self
                .levels
                .iter()
                .map(|level| (level.seen_at.as_second(), level.level))
                .collect(),
            equipment: Vec::new(),
            professions: Vec::new(),
        };
        for snapshot in kept {
            let (endpoint, at) = (snapshot.endpoint.0, snapshot.fetched_at.as_second());
            let mut document = Documents::default();
            document.set(endpoint, snapshot.body);
            let profile = Profile::from_documents(&document);
            if endpoint == Endpoint::Equipment {
                history.equipment.push((at, profile.gear));
            } else {
                history.professions.push((at, profile.professions));
            }
        }

        Ok(history)
    }

    /// Loads its newest render with the picture, and whether it's behind.
    pub async fn load_look(&mut self) -> laravel::Result<()> {
        self.load((
            Self::latest_render.with(ArmoryRender::picture),
            Self::render_wait,
        ))
        .await
    }

    /// Keeps its render (cropped) unless it's the same as the last one kept.
    pub async fn keep_render(&self, level: Option<u64>, png: &[u8]) -> laravel::Result<()> {
        let last = self
            .latest_render()
            .with(ArmoryRender::picture)
            .first()
            .await?;
        if last.is_some_and(|last| last.picture.png == png) {
            return Ok(());
        }

        db::transaction(async |_| {
            let render = create!(self.renders() { level, fetched_at: laravel::now() }).await?;

            create!(render.picture() { png: png.to_vec() })
                .await
                .map(drop)
        })
        .await
    }

    /// Starts or updates its wait for a render drawn since `since`.
    pub async fn wait_for_render(
        &self,
        since: Timestamp,
        until: Timestamp,
        last_modified: Option<&str>,
    ) -> laravel::Result<()> {
        RenderWait::update_or_create(
            RenderWait::armory_character_id.eq(self.id),
            create!(RenderWait {
                since,
                until,
                last_modified,
                ..
            }),
        )
        .await
        .map(drop)
    }

    /// Ends its wait for its render, handing back the cards to edit (all of them when the
    /// render came, to be dropped when it gave up).
    pub async fn end_render_wait(&self) -> laravel::Result<Vec<StaleCard>> {
        db::transaction(async |_| {
            self.render_wait().delete().await?;
            let cards = self.stale_cards().get().await?;
            self.stale_cards().delete().await?;

            Ok(cards)
        })
        .await
    }
}
