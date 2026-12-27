use std::future::ready;

use laravel::db::{self, Builder};
use laravel::model::{
    BelongsTo, BelongsToMany, Draft, Faker, HasMany, Hooks, IntoCreate, Relation, create, factory,
    model, update,
};
use laravel::str;
use laravel::time::Timestamp;
use zesquad_core::CharacterName;

use super::{ArmoryCharacter, ArmoryLevel, ArmoryRender, Squad, Tag};

/// A character in a squad. What the Armory says about it is kept once for every squad that has
/// it, in its [`ArmoryCharacter`].
#[model(hooks, route_key = "page_id")]
pub struct Character {
    pub id: i64,
    /// The id in its page's URL.
    pub page_id: String,
    pub squad_id: String,
    pub armory_character_id: i64,
    pub name: String,
    pub surname: String,
    /// When the squad added it, or gave it this name; its page shows nothing from before.
    pub added_at: Timestamp,
    /// Its joining still has to be posted to Discord.
    #[default]
    pub announce_join: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub squad: BelongsTo<Squad>,
    #[belongs_to(foreign_key = "armory_character_id")]
    pub armory: BelongsTo<ArmoryCharacter>,
    #[belongs_to_many]
    pub tags: BelongsToMany<Tag>,
    #[has_many(foreign_key = "armory_character_id", local_key = "armory_character_id")]
    pub renders: HasMany<ArmoryRender>,
}

/// Makes characters that wait for their Armory lookup, in a squad of their own.
#[must_use = "a factory makes nothing before `create`"]
#[factory(Character)]
pub struct CharacterFactory;

impl CharacterFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Character> {
        let (name, surname) = (fake.unique().first_name(), fake.last_name());
        let key = format!("{name}-{surname}").to_lowercase();

        create!(Character {
            squad: Squad::factory(),
            armory: ArmoryCharacter::factory().keyed(key),
            name,
            surname,
            added_at: laravel::now(),
        })
    }

    /// Called `name`, which nobody else is yet.
    pub fn named(self, name: &CharacterName) -> Self {
        let name = name.clone();

        self.state(move |character, _| {
            character
                .name(name.name())
                .surname(name.surname())
                .armory(ArmoryCharacter::factory().keyed(name.key()))
        })
    }

    /// Whose Armory lookup found them at `level`.
    pub fn found(self, level: u64) -> Self {
        self.state(move |character, _| character.armory(ArmoryCharacter::factory().found(level)))
    }
}

impl Hooks for Character {
    fn creating(character: &mut Draft<Self>) -> impl Future<Output = laravel::Result<()>> {
        if character.get(Self::page_id).is_none() {
            let page_id = format!("{:016x}", str::uuid().as_u64_pair().1);
            character.set(Self::page_id, page_id);
        }

        ready(Ok(()))
    }

    /// Its tags go with it, unless others have them.
    async fn deleting(&self) -> laravel::Result<()> {
        self.tags().sync(&[] as &[i64]).await?;

        Tag::forget_unused(&self.squad_id).await
    }
}

impl Character {
    /// Adds a character to a squad and queues its Armory lookup. `false` if it's already there.
    pub async fn add(
        squad: &Squad,
        name: &CharacterName,
        tags: &[zesquad_core::Tag],
        announce_join: bool,
    ) -> laravel::Result<bool> {
        db::transaction(async |_| {
            let armory = ArmoryCharacter::named(*squad.region, name).await?;
            let added = create!(Character {
                squad,
                armory: &armory,
                name: name.name(),
                surname: name.surname(),
                added_at: laravel::now(),
                announce_join,
            })
            .await;
            let character = match added {
                Err(error) if db::is_unique_violation(&error) => return Ok(false),
                added => added?,
            };
            Box::pin(character.tag(tags)).await?;

            Ok(true)
        })
        .await
    }

    /// Gives it another name, keeping its tags and page, and queues the new name for the
    /// Armory; it counts as added now. `false` when the squad already has one by that name.
    pub async fn rename(&mut self, squad: &Squad, name: &CharacterName) -> laravel::Result<bool> {
        db::transaction(async |_| {
            let armory = ArmoryCharacter::named(*squad.region, name).await?;
            let renamed = update!(self {
                armory: &armory,
                name: name.name(),
                surname: name.surname(),
                added_at: laravel::now(),
            })
            .await;

            match renamed {
                Err(error) if db::is_unique_violation(&error) => Ok(false),
                renamed => renamed.map(|()| true),
            }
        })
        .await
    }

    /// Adds tags. One the squad already has keeps the spelling it was first given, everywhere.
    pub async fn tag(&self, tags: &[zesquad_core::Tag]) -> laravel::Result<()> {
        db::transaction(async |_| {
            for tag in tags {
                let tag = Tag::typed(&self.squad_id, tag).await?;
                self.tags().attach_missing(&tag).await?;
            }

            Ok(())
        })
        .await
    }

    pub async fn untag(&self, key: &str) -> laravel::Result<()> {
        db::transaction(async |_| {
            if let Some(tag) = self.tags().query().filter(Tag::key.eq(key)).first().await? {
                self.tags().detach(&tag).await?;
            }

            Tag::forget_unused(&self.squad_id).await
        })
        .await
    }

    /// Loads what its page shows about it, as [`Squad::load_roster`] does for all of a squad's.
    pub async fn load_member(&mut self) -> laravel::Result<()> {
        self.load((
            Self::tags.query(|tags| tags.order_by(Tag::key)),
            Self::armory
                .with(ArmoryCharacter::levels.query(|levels| levels.order_by(ArmoryLevel::id))),
        ))
        .await
    }

    /// The renders the squad may see, newest first: the ones kept since it added the character,
    /// and the newest, which is how the character looks now.
    pub fn visible_renders(&self) -> Builder<ArmoryRender> {
        let newest = self.renders().select_column(ArmoryRender::id.max());

        self.renders()
            .filter(ArmoryRender::fetched_at.ge(self.added_at) | ArmoryRender::id.eq(newest))
            .order_by(ArmoryRender::id.desc())
    }

    /// As its squad shows it: "Name Surname".
    pub fn full_name(&self) -> String {
        format!("{} {}", self.name, self.surname)
    }
}
