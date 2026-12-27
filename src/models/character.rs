use std::collections::HashMap;

use laravel::db;
use laravel::model::{Faker, IntoCreate, create, factory, model, update};
use laravel::str;
use zesquad_core::refresh::Status;
use zesquad_core::{CharacterName, Region, Tag};

use super::{Squad, Text, UnixTime};

/// A character in a squad. What the Armory says about it is kept once for every squad that has
/// it, by its region and key.
#[model]
pub struct Character {
    pub id: i64,
    /// The id in its page's URL.
    pub page_id: Option<String>,
    pub squad_id: String,
    pub region: Text<Region>,
    pub name: String,
    pub surname: String,
    pub char_key: String,
    /// When the squad added it; its page shows nothing from before.
    pub added_at: UnixTime,
    /// Its joining still has to be posted to Discord.
    pub announce_join: bool,
}

/// Makes characters that wait for their Armory lookup. They need a squad: see
/// [`CharacterFactory::in_squad`].
#[must_use = "a factory makes nothing before `create`"]
#[factory(Character)]
pub struct CharacterFactory;

impl CharacterFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Character> {
        let (name, surname) = (fake.unique().first_name(), fake.last_name());

        create!(Character {
            page_id: format!("{:016x}", str::uuid().as_u64_pair().1),
            squad_id: "",
            region: Text(Region::Eu),
            char_key: format!("{name}-{surname}").to_lowercase(),
            name: name,
            surname: surname,
            added_at: UnixTime::now(),
            announce_join: false,
        })
    }

    pub fn in_squad(self, squad: &Squad) -> Self {
        let (id, region) = (squad.id.clone(), squad.region);

        self.state(move |character, _| character.squad_id(&id).region(region))
            .after_creating(|character| async move { character.queue_lookup().await })
    }

    pub fn named(self, name: &CharacterName) -> Self {
        let name = name.clone();

        self.state(move |character, _| {
            character
                .name(name.name())
                .surname(name.surname())
                .char_key(name.key())
        })
    }
}

/// Where a character's Armory lookup stands.
#[derive(Debug, db::FromRow)]
pub struct Lookup {
    pub character_id: i64,
    pub status: Option<String>,
    pub fetched_at: Option<UnixTime>,
}

impl Lookup {
    pub fn status(&self) -> Status {
        Status::parse(self.status.as_deref().unwrap_or_default())
    }
}

/// A tag as someone typed it on a character.
#[derive(Debug, db::FromRow)]
struct TagRow {
    character_id: i64,
    label: String,
    tag_key: String,
}

impl Character {
    /// Adds a character to a squad and queues its Armory lookup. `false` if it's already there.
    pub async fn add(
        squad: &Squad,
        name: &CharacterName,
        tags: &[Tag],
        announce_join: bool,
    ) -> laravel::Result<bool> {
        db::transaction(async |_| {
            let added = create!(Character {
                page_id: format!("{:016x}", str::uuid().as_u64_pair().1),
                squad_id: &squad.id,
                region: squad.region,
                name: name.name(),
                surname: name.surname(),
                char_key: name.key(),
                added_at: UnixTime::now(),
                announce_join: announce_join,
            })
            .await;
            let character = match added {
                Err(error) if db::is_unique_violation(&error) => return Ok(false),
                added => added?,
            };
            character.tag(tags).await?;
            character.queue_lookup().await?;

            Ok(true)
        })
        .await
    }

    /// The squad's character with this id; one of another squad is a 404 like none at all.
    pub async fn in_squad(squad: &Squad, id: i64) -> laravel::Result<Option<Self>> {
        Self::first_where(Self::squad_id.eq(&squad.id) & Self::id.eq(id)).await
    }

    /// The squad's character on page `page`, or a 404.
    pub async fn on_page(squad: &Squad, page: &str) -> laravel::Result<Self> {
        Self::first_where(Self::squad_id.eq(&squad.id) & Self::page_id.eq(page))
            .await?
            .ok_or_else(|| laravel::abort(404))
    }

    /// A squad's characters in the order they were added.
    pub async fn of(squad: &Squad) -> laravel::Result<Vec<Self>> {
        Self::query()
            .filter(Self::squad_id.eq(&squad.id))
            .order_by(Self::added_at.asc())
            .order_by(Self::id.asc())
            .get()
            .await
    }

    /// Gives it another name, keeping its tags and page, and queues the new name for the
    /// Armory; it counts as added now. `false` when the squad already has one by that name.
    pub async fn rename(&mut self, name: &CharacterName) -> laravel::Result<bool> {
        db::transaction(async |_| {
            let renamed = update!(self {
                name: name.name(),
                surname: name.surname(),
                char_key: name.key(),
                added_at: UnixTime::now(),
            })
            .await;
            match renamed {
                Err(error) if db::is_unique_violation(&error) => return Ok(false),
                renamed => renamed?,
            }
            self.queue_lookup().await?;

            Ok(true)
        })
        .await
    }

    async fn queue_lookup(&self) -> laravel::Result<()> {
        db::query!(
            "INSERT INTO armory (region, char_key) VALUES ({self.region}, {self.char_key})
             ON CONFLICT DO NOTHING"
        )
        .insert()
        .await
        .map(drop)
    }

    /// Marks its Armory data for fetching as soon as possible.
    pub async fn request_refresh(&self) -> laravel::Result<()> {
        db::query!(
            "UPDATE armory SET status = 'pending'
             WHERE region = {self.region} AND char_key = {self.char_key}"
        )
        .update()
        .await
        .map(drop)
    }

    /// Its joining is posted to Discord, or there's nowhere to post it.
    pub async fn join_announced(&mut self) -> laravel::Result<()> {
        update!(self {
            announce_join: false
        })
        .await
        .map(drop)
    }

    /// Adds tags. One the squad already has keeps the spelling it was first given, everywhere.
    pub async fn tag(&self, tags: &[Tag]) -> laravel::Result<()> {
        db::transaction(async |_| {
            for tag in tags {
                let (key, label) = (tag.key(), tag.label());
                db::query!(
                    "INSERT INTO character_tags (character_id, tag_key, label)
                     VALUES ({self.id}, {key}, COALESCE(
                         (SELECT t.label FROM character_tags t
                          JOIN characters c ON c.id = t.character_id
                          WHERE t.tag_key = {key} AND c.squad_id = {self.squad_id}
                          ORDER BY t.rowid LIMIT 1),
                         {label}))
                     ON CONFLICT DO NOTHING"
                )
                .insert()
                .await?;
            }

            Ok(())
        })
        .await
    }

    pub async fn untag(&self, key: &str) -> laravel::Result<()> {
        db::query!("DELETE FROM character_tags WHERE character_id = {self.id} AND tag_key = {key}")
            .delete()
            .await
            .map(drop)
    }

    /// The tags typed on a squad's characters, `(label, key)`, by character id.
    pub async fn tags_in(squad: &Squad) -> laravel::Result<HashMap<i64, Vec<(String, String)>>> {
        let rows: Vec<TagRow> = db::query!(
            "SELECT t.character_id, t.label, t.tag_key FROM character_tags t
             JOIN characters c ON c.id = t.character_id
             WHERE c.squad_id = {squad.id} ORDER BY t.tag_key"
        )
        .select_as()
        .await?;
        let mut tags: HashMap<i64, Vec<(String, String)>> = HashMap::new();
        for row in rows {
            tags.entry(row.character_id)
                .or_default()
                .push((row.label, row.tag_key));
        }

        Ok(tags)
    }

    /// Where the Armory lookups of a squad's characters stand, by character id.
    pub async fn lookups_in(squad: &Squad) -> laravel::Result<HashMap<i64, Lookup>> {
        let rows: Vec<Lookup> = db::query!(
            "SELECT c.id AS character_id, a.status, a.fetched_at
             FROM characters c LEFT JOIN armory a USING (region, char_key)
             WHERE c.squad_id = {squad.id}"
        )
        .select_as()
        .await?;

        Ok(rows
            .into_iter()
            .map(|row| (row.character_id, row))
            .collect())
    }
}
