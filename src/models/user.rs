use std::future::ready;

use laravel::auth::{Authenticatable, UserProvider};
use laravel::config::Section;
use laravel::container::singleton;
use laravel::db::{self, col};
use laravel::hash::PasswordHash;
use laravel::model::{
    BelongsToMany, Faker, IntoCreate, Joined, Relation, create, factory, joined, model,
};
use laravel::time::Timestamp;
use zesquad_core::access::Role;

use super::{Membership, Squad, Text};
use crate::config::services::BattleNet;

/// Someone who logged in with Battle.net.
#[model]
pub struct User {
    pub id: i64,
    /// Battle.net's account id.
    #[serde(skip)]
    pub bnet_id: String,
    /// As Battle.net last said it.
    pub battletag: String,
    #[serde(skip)]
    pub last_login_at: Timestamp,
    #[serde(skip)]
    pub created_at: Timestamp,
    #[serde(skip)]
    pub updated_at: Timestamp,

    #[belongs_to_many]
    pub squads: BelongsToMany<Squad, Membership>,
    #[belongs_to_many(filter = Membership::role.eq(Text(Role::Owner)))]
    pub owned_squads: BelongsToMany<Squad, Membership>,
}

#[must_use = "a factory makes nothing before `create`"]
#[factory(User)]
pub struct UserFactory;

impl UserFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<User> {
        create!(User {
            bnet_id: fake.unique().number(1..=999_999_999).to_string(),
            battletag: format!("{}#{}", fake.first_name(), fake.number(1_000..=9_999)),
            last_login_at: laravel::now(),
        })
    }

    pub fn battletag(self, battletag: &str) -> Self {
        let battletag = battletag.to_owned();

        self.state(move |user, _| user.battletag(&battletag))
    }
}

/// Battle.net vouches for people, so nobody has a password here.
impl Authenticatable for User {
    type Id = i64;

    fn auth_id(&self) -> i64 {
        self.id
    }

    fn auth_password(&self) -> Option<&PasswordHash> {
        None
    }

    fn remember_token(&self) -> Option<&str> {
        None
    }
}

impl User {
    /// The squads they're in with how many characters each has, the latest joined first.
    pub async fn joined_squads(&self) -> laravel::Result<Vec<Joined<Squad, Membership>>> {
        self.squads()
            .joined()
            .query(|squads| {
                squads
                    .with_count(Squad::characters)
                    .order_by(Membership::created_at.desc())
                    .order_by(Squad::name)
            })
            .get()
            .await
    }

    /// The squads they own, each with who'd get it if they left ([`Squad::heir`]).
    pub async fn estate(&self) -> laravel::Result<Vec<Squad>> {
        self.owned_squads()
            .query()
            .with(Squad::joiners.query(|joiners| {
                joiners
                    .order_by(Membership::created_at)
                    .order_by(Membership::id)
                    .limit(1)
            }))
            .order_by(Squad::name)
            .get()
            .await
    }

    /// Deletes the account and everything about it. The squads they own go to their heirs, or
    /// go too.
    pub async fn leave(self) -> laravel::Result<()> {
        db::transaction(async |_| {
            for squad in self.estate().await? {
                let Some(heir) = squad.heir() else {
                    squad.delete().await?;
                    continue;
                };
                // Out first: a squad has one owner at a time.
                squad.members().detach(&self).await?;
                squad
                    .members()
                    .update_join_row(
                        heir,
                        joined!(Membership {
                            role: Text(Role::Owner)
                        }),
                    )
                    .await?;
            }
            self.end_sessions().await?;

            self.clone().delete().await
        })
        .await
    }

    /// Ends every session they're logged in with.
    pub async fn end_sessions(&self) -> laravel::Result<()> {
        db::table("sessions")
            .filter(col("user_id").eq(self.id))
            .delete()
            .await
            .map(drop)
    }
}

/// Finds the logged-in user for the session. With logins off nobody is logged in, whatever
/// their session says: turning them off mustn't leave anyone a member of a squad.
pub struct Users {
    login: bool,
}

#[singleton]
async fn users(battlenet: Section<BattleNet>) -> laravel::Result<Users> {
    Ok(Users {
        login: battlenet.has_login(),
    })
}

impl UserProvider for Users {
    type User = User;

    async fn find(&self, id: &i64) -> laravel::Result<Option<User>> {
        if !self.login {
            return Ok(None);
        }

        User::find(*id).await
    }

    fn find_for_login(&self, _: &str) -> impl Future<Output = laravel::Result<Option<User>>> {
        ready(Ok(None))
    }

    fn update_password(
        &self,
        _: &User,
        _: &PasswordHash,
    ) -> impl Future<Output = laravel::Result<()>> {
        ready(Err(laravel::Error::msg("nobody has a password here")))
    }

    fn update_remember_token(
        &self,
        _: &User,
        _: &str,
    ) -> impl Future<Output = laravel::Result<()>> {
        ready(Err(laravel::Error::msg(
            "sessions last long enough without remember tokens",
        )))
    }
}
