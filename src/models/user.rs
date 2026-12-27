use std::future::ready;

use laravel::auth::{Authenticatable, UserProvider};
use laravel::config::Section;
use laravel::container::singleton;
use laravel::db;
use laravel::hash::PasswordHash;
use laravel::model::{Faker, IntoCreate, create, factory, model};

use super::UnixTime;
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
    pub created_at: UnixTime,
    /// Their last login.
    #[serde(skip)]
    pub seen_at: UnixTime,
}

#[must_use = "a factory makes nothing before `create`"]
#[factory(User)]
pub struct UserFactory;

impl UserFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<User> {
        create!(User {
            bnet_id: fake.unique().number(1..=999_999_999).to_string(),
            battletag: format!("{}#{}", fake.first_name(), fake.number(1_000..=9_999)),
            created_at: UnixTime::now(),
            seen_at: UnixTime::now(),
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

/// A squad you own, and who'd get it if you left: whoever has been in it longest after you.
#[derive(Debug, db::FromRow, serde::Serialize)]
pub struct Inheritance {
    pub squad_id: String,
    pub name: String,
    /// `None` when nobody else is in it.
    pub heir: Option<i64>,
    pub heir_battletag: Option<String>,
}

impl User {
    pub async fn inheritances(&self) -> laravel::Result<Vec<Inheritance>> {
        db::query!(
            "SELECT s.id AS squad_id, s.name, h.user_id AS heir,
                    (SELECT battletag FROM users WHERE id = h.user_id) AS heir_battletag
             FROM squad_members o JOIN squads s ON s.id = o.squad_id
             LEFT JOIN squad_members h ON h.rowid = (
                 SELECT rowid FROM squad_members
                 WHERE squad_id = o.squad_id AND user_id != o.user_id
                 ORDER BY joined_at, rowid LIMIT 1
             )
             WHERE o.user_id = {self.id} AND o.role = 'owner' ORDER BY s.name"
        )
        .select_as()
        .await
    }

    /// Deletes the account and everything about it. The squads they own go to their heirs, or
    /// go too.
    pub async fn leave(&self) -> laravel::Result<()> {
        db::transaction(async |_| {
            let owned = self.inheritances().await?;
            db::query!("DELETE FROM squad_members WHERE user_id = {self.id}")
                .delete()
                .await?;
            for squad in owned {
                if let Some(heir) = squad.heir {
                    db::query!(
                        "UPDATE squad_members SET role = 'owner'
                         WHERE squad_id = {squad.squad_id} AND user_id = {heir}"
                    )
                    .update()
                    .await?;
                } else {
                    db::query!("DELETE FROM squads WHERE id = {squad.squad_id}")
                        .delete()
                        .await?;
                }
            }
            self.end_sessions().await?;
            db::query!("DELETE FROM users WHERE id = {self.id}")
                .delete()
                .await?;

            Ok(())
        })
        .await
    }

    /// Ends every session they're logged in with.
    pub async fn end_sessions(&self) -> laravel::Result<()> {
        db::query!("DELETE FROM sessions WHERE user_id = {self.id}")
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
