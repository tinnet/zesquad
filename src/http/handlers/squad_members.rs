//! A squad's members, as its owner manages them.

use laravel::auth::Auth;
use laravel::db;
use laravel::prelude::*;
use serde::Deserialize;

use crate::links;
use crate::models::{Squad, SquadMember, User};
use crate::policies::SquadPolicy;

#[derive(Deserialize)]
pub struct Member {
    member: i64,
}

/// Takes a member out of the squad; the owner stays. The invite link changes: they saw the old
/// one as a member, and could otherwise just join again.
pub async fn destroy(
    auth: Auth<User>,
    mut squad: Squad,
    Params(Member { member }): Params<Member>,
) -> laravel::Result<Redirect> {
    auth.authorize(SquadPolicy::own, &squad).await?;

    db::transaction(async |_| {
        if SquadMember::remove(&squad, member).await? {
            squad.reset_invite().await?;
        }

        Ok(())
    })
    .await?;

    Ok(Redirect::to(links::settings(&squad.id)))
}
