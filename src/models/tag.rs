use laravel::model::{
    BelongsTo, BelongsToMany, Faker, IntoCreate, create, factory, model, row, update,
};
use laravel::time::Timestamp;
use zesquad_core::tags::Colour;

use super::{Character, Squad, Text};

/// A tag of a squad: one people typed on its characters, spelled as it was first typed there, or
/// one characters get from the Armory that someone picked a colour for.
#[model(route_key = "key")]
pub struct Tag {
    pub id: i64,
    pub squad_id: String,
    /// The label in lower case, for comparing.
    pub key: String,
    pub label: String,
    /// The picked colour, if anyone picked one.
    pub colour: Option<Text<Colour>>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub squad: BelongsTo<Squad>,
    #[belongs_to_many]
    pub characters: BelongsToMany<Character>,
}

/// Makes tags without a colour. `recycle` the squad of the characters they're for.
#[must_use = "a factory makes nothing before `create`"]
#[factory(Tag)]
pub struct TagFactory;

impl TagFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Tag> {
        let label = fake.unique().word();

        create!(Tag {
            squad: Squad::factory(),
            key: label.to_lowercase(),
            label,
        })
    }
}

impl Tag {
    /// The squad's tag for what someone typed. A new one is spelled that way, and so is one that
    /// only has a colour so far.
    pub async fn typed(squad_id: &str, typed: &zesquad_core::Tag) -> laravel::Result<Self> {
        let label = typed.label();
        let mut tag = Self::first_or_create(
            Self::squad_id.eq(squad_id) & Self::key.eq(typed.key()),
            create!(Tag { label, .. }),
        )
        .await?;
        if tag.label != label && !tag.characters().query().exists().await? {
            update!(tag { label }).await?;
        }

        Ok(tag)
    }

    /// Picks a tag's colour in a squad.
    pub async fn pick(
        squad: &Squad,
        tag: &zesquad_core::Tag,
        colour: Colour,
    ) -> laravel::Result<()> {
        let tag = row!(Tag {
            squad_id: &squad.id,
            key: tag.key(),
            label: tag.label(),
            colour: Text(colour),
        });

        Self::upsert([tag], [Self::squad_id, Self::key], [Self::colour])
            .await
            .map(drop)
    }

    /// Goes back to a tag's default colour.
    pub async fn reset(squad: &Squad, tag: &zesquad_core::Tag) -> laravel::Result<()> {
        update!(squad.tags().filter(Self::key.eq(tag.key())) { colour: None }).await?;

        Self::forget_unused(&squad.id).await
    }

    /// Forgets the squad's tags that no character has (any more). Ones with a picked colour stay.
    pub async fn forget_unused(squad_id: &str) -> laravel::Result<()> {
        Self::query()
            .filter(Self::squad_id.eq(squad_id) & Self::colour.is_null())
            .doesnt_have(Self::characters)
            .delete()
            .await
            .map(drop)
    }
}
