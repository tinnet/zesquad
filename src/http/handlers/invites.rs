//! Joining a squad with its invite link. Both take the squad before the user, so a link that
//! doesn't work is a 404 and not a login.

use laravel::auth::Authenticated;
use laravel::prelude::*;

use super::squads;
use crate::models::{Squad, User};

/// Log in first, then a page asking to join. Opening it never joins, so a chat app previewing
/// the link can't join anyone.
pub async fn show(squad: Squad, user: Authenticated<User>) -> laravel::Result<Response> {
    if squad.role_of(&user).await?.is_some() {
        return Ok(redirect!(squads::show, &squad).into_response());
    }

    Ok(view("join", data! { squad, token => squad.invite_token }).into_response())
}

pub async fn store(squad: Squad, user: Authenticated<User>) -> laravel::Result<Redirect> {
    if squad.admit(&user).await? {
        // The framework names the path in every log line, and this one's is a working invite.
        tracing::debug!(user = user.id, "joined a squad");
    }

    Ok(redirect!(squads::show, &squad))
}
