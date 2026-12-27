use laravel::db;
use zesquad_core::access::Role;

use super::{Squad, Text, UnixTime, User};

/// Someone in a squad, with their BattleTag. The table's key is the squad and the user together.
#[derive(Clone, Debug, db::FromRow)]
pub struct SquadMember {
    pub user_id: i64,
    pub battletag: String,
    pub role: Text<Role>,
    pub joined_at: UnixTime,
}

impl SquadMember {
    /// A squad's members: the owner, then the rest in the order they joined.
    pub async fn of(squad: &Squad) -> laravel::Result<Vec<Self>> {
        db::query!(
            "SELECT m.user_id, u.battletag, m.role, m.joined_at
             FROM squad_members m JOIN users u ON u.id = m.user_id
             WHERE m.squad_id = {squad.id}
             ORDER BY m.role = 'owner' DESC, m.joined_at, m.rowid"
        )
        .select_as()
        .await
    }

    /// Somebody's role in a squad; `None` when they aren't in it.
    pub async fn role(squad: &Squad, user: &User) -> laravel::Result<Option<Role>> {
        let role: Option<Text<Role>> = db::query!(
            "SELECT role FROM squad_members WHERE squad_id = {squad.id} AND user_id = {user.id}"
        )
        .scalar()
        .await?;

        Ok(role.map(|role| role.0))
    }

    /// Puts someone in a squad; nothing changes if they're in it already.
    pub async fn add(squad_id: &str, user_id: i64, role: Role) -> laravel::Result<()> {
        let (role, now) = (Text(role), UnixTime::now());

        db::query!(
            "INSERT INTO squad_members (squad_id, user_id, role, joined_at)
             VALUES ({squad_id}, {user_id}, {role}, {now}) ON CONFLICT (squad_id, user_id) DO NOTHING"
        )
        .insert()
        .await
        .map(drop)
    }

    /// Takes a member (never the owner) out of a squad. `false` when there's no such member.
    pub async fn remove(squad: &Squad, user_id: i64) -> laravel::Result<bool> {
        let removed = db::query!(
            "DELETE FROM squad_members
             WHERE squad_id = {squad.id} AND user_id = {user_id} AND role = 'member'"
        )
        .delete()
        .await?;

        Ok(removed > 0)
    }
}
