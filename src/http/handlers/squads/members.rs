//! A squad's members, as its owner manages them.

use laravel::auth::Auth;
use laravel::db;
use laravel::prelude::*;

use super::settings;
use crate::models::{Squad, User};
use crate::policies::SquadPolicy;

/// Takes a member out of the squad; the owner stays. The invite link changes: they saw the old
/// one as a member, and could otherwise just join again.
pub async fn destroy(
    auth: Auth<User>,
    mut squad: Squad,
    member: User,
) -> laravel::Result<Redirect> {
    auth.authorize(SquadPolicy::own, &squad).await?;

    db::transaction(async |_| {
        if squad.joiners().detach(&member).await? > 0 {
            squad.reset_invite().await?;
        }

        Ok(())
    })
    .await?;

    Ok(redirect!(settings::edit, &squad))
}
