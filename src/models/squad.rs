use std::future::ready;

use laravel::db::{self, Condition};
use laravel::model::{
    BelongsToMany, Draft, Faker, HasMany, Hooks, IntoCreate, Joined, Relation, create, factory,
    joined, model, update,
};
use laravel::str;
use laravel::time::Timestamp;
use zesquad_core::access::{Role, Visibility};
use zesquad_core::discord::Webhook;
use zesquad_core::{Region, SquadName, squad_id};

use super::{ArmoryCharacter, ArmoryLevel, Character, Membership, Tag, Text, User};

/// A named list of characters, reached by its random id.
#[model(hooks)]
pub struct Squad {
    pub id: String,
    pub name: String,
    pub region: Text<Region>,
    pub visibility: Text<Visibility>,
    /// The secret in its `/join/<token>` link; `None` for squads nobody owns yet.
    #[serde(skip)]
    pub invite_token: Option<String>,
    /// The path of the Discord webhook its news goes to.
    #[serde(skip)]
    pub discord_webhook: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[has_many]
    pub characters: HasMany<Character>,
    #[has_many]
    pub tags: HasMany<Tag>,
    /// The tags someone picked a colour for.
    #[has_many(filter = Tag::colour.is_not_null())]
    pub coloured_tags: HasMany<Tag>,
    #[belongs_to_many]
    pub members: BelongsToMany<User, Membership>,
    /// The members but for the owner.
    #[belongs_to_many(filter = Membership::role.eq(Text(Role::Member)))]
    pub joiners: BelongsToMany<User, Membership>,
}

/// Makes unlisted squads, with nobody in them.
#[must_use = "a factory makes nothing before `create`"]
#[factory(Squad)]
pub struct SquadFactory;

impl SquadFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Squad> {
        create!(Squad {
            name: fake.words(2),
            region: Text(Region::Eu),
            visibility: Text(Visibility::Unlisted),
            invite_token: invite_token(),
        })
    }

    pub fn named(self, name: &str) -> Self {
        let name = name.to_owned();

        self.state(move |squad, _| squad.name(&name))
    }

    pub fn owned_by(self, owner: &User) -> Self {
        let owns = joined!(Membership {
            role: Text(Role::Owner)
        });

        self.has(Squad::members, (owner, owns))
    }

    /// As squads were before accounts: nobody's, for anyone to edit.
    pub fn open(self) -> Self {
        self.visible(Visibility::Open)
            .state(|squad, _| squad.invite_token(None::<String>))
    }

    pub fn visible(self, visibility: Visibility) -> Self {
        self.state(move |squad, _| squad.visibility(Text(visibility)))
    }
}

impl Hooks for Squad {
    /// A squad's id is its link, so it's one nobody can guess.
    fn creating(squad: &mut Draft<Self>) -> impl Future<Output = laravel::Result<()>> {
        if squad.get(Self::id).is_none() {
            squad.set(Self::id, squad_id::encode(str::uuid().as_u128()));
        }

        ready(Ok(()))
    }
}

impl Squad {
    /// Starts a squad. With an `owner` (accounts on), it's theirs, unlisted, with an invite
    /// link; without, it's `open` as squads were before accounts.
    pub async fn start(
        name: &SquadName,
        region: Region,
        owner: Option<&User>,
    ) -> laravel::Result<Self> {
        let visibility = if owner.is_some() {
            Visibility::Unlisted
        } else {
            Visibility::Open
        };

        db::transaction(async |_| {
            let squad = create!(Squad {
                name: name.as_str(),
                region: Text(region),
                visibility: Text(visibility),
                invite_token: owner.map(|_| invite_token()),
            })
            .await?;
            if let Some(owner) = owner {
                squad.set_owner(owner).await?;
            }

            Ok(squad)
        })
        .await
    }

    /// Makes `user` the owner of an `open` squad (one from before accounts): it turns unlisted
    /// and gets an invite token. `false` when it isn't open (any more): someone was first.
    pub async fn claim(&self, user: &User) -> laravel::Result<bool> {
        let open = Self::query()
            .filter(Self::id.eq(&self.id) & Self::visibility.eq(Text(Visibility::Open)));

        db::transaction(async |_| {
            let claimed = update!(open {
                visibility: Text(Visibility::Unlisted),
                invite_token: invite_token(),
            })
            .await?
                == 1;
            if claimed {
                self.set_owner(user).await?;
            }

            Ok(claimed)
        })
        .await
    }

    async fn set_owner(&self, user: &User) -> laravel::Result<()> {
        self.members()
            .attach((
                user,
                joined!(Membership {
                    role: Text(Role::Owner)
                }),
            ))
            .await
    }

    /// Lets someone in as a member who has the invite token it was loaded with. `false` when
    /// nothing changed: they're in it already, or the token was reset since.
    pub async fn admit(&self, user: &User) -> laravel::Result<bool> {
        let invited = Self::query()
            .filter(Self::id.eq(&self.id) & Self::invite_token.eq(&self.invite_token))
            .lock_for_update();

        db::transaction(async |_| {
            if !invited.exists().await? {
                return Ok(false);
            }

            match self.joiners().attach(user).await {
                Err(error) if db::is_unique_violation(&error) => Ok(false),
                attached => attached.map(|()| true),
            }
        })
        .await
    }

    /// `user`'s place in it; `None` when they aren't in it. Asked once per request.
    pub async fn role_of(&self, user: &User) -> laravel::Result<Option<Role>> {
        laravel::once_for((self.id.clone(), user.id), async |(squad, user)| {
            let squad = Self::query()
                .filter(Self::id.eq(squad))
                .with(Self::members.query(|members| members.filter(User::id.eq(user))))
                .first()
                .await?;

            Ok(squad.and_then(|squad| Some(*squad.members.first()?.join.role)))
        })
        .await
    }

    /// Everyone in it: the owner, then the rest in the order they joined.
    pub async fn people(&self) -> laravel::Result<Vec<Joined<User, Membership>>> {
        self.members()
            .joined()
            .query(|members| {
                members
                    // "owner" comes after "member".
                    .order_by(Membership::role.desc())
                    .order_by(Membership::created_at)
                    .order_by(Membership::id)
            })
            .get()
            .await
    }

    /// Who'd get it if its owner left: whoever has been in it longest after them, or `None` when
    /// nobody else is in it. Only for squads loaded by [`User::estate`].
    pub fn heir(&self) -> Option<&Joined<User, Membership>> {
        self.joiners.first()
    }

    /// Gives the squad a new invite token; the old one stops working.
    pub async fn reset_invite(&mut self) -> laravel::Result<()> {
        update!(self {
            invite_token: invite_token()
        })
        .await
        .map(drop)
    }

    /// Loads what its roster shows: its characters in the order they were added, each with its
    /// tags and what's known about it, and the colours picked for tags.
    pub async fn load_roster(&mut self) -> laravel::Result<()> {
        self.load((
            Self::characters
                .query(|characters| {
                    characters
                        .order_by(Character::added_at)
                        .order_by(Character::id)
                })
                .with((
                    Character::tags.query(|tags| tags.order_by(Tag::key)),
                    Character::armory.with(
                        ArmoryCharacter::levels.query(|levels| levels.order_by(ArmoryLevel::id)),
                    ),
                )),
            Self::coloured_tags,
        ))
        .await
    }

    /// Where the squad's news goes on Discord, if anywhere.
    pub fn webhook(&self) -> Option<Webhook> {
        Webhook::from_path(self.discord_webhook.as_deref()?).ok()
    }

    /// From before accounts, and nobody's yet.
    pub fn is_open(&self) -> bool {
        *self.visibility == Visibility::Open
    }

    /// Link previews and titles may name it: not when it's private, in case one is ever made
    /// with a member's cookies.
    pub fn is_private(&self) -> bool {
        *self.visibility == Visibility::Private
    }

    /// The public squads with `search` in their name; all of them when it's empty.
    pub fn listed(search: &str) -> Condition {
        Self::visibility.eq(Text(Visibility::Public)) & Self::name.contains(search)
    }
}

/// As random as a session token, and as long.
fn invite_token() -> String {
    str::random(64)
}
