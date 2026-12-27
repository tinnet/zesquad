//! A squad's invite link: joining with it, and making a new one.

use laravel::auth::Auth;
use laravel::config::Section;
use laravel::prelude::*;
use zesquad_core::access::Role;

use crate::config::services::BattleNet;
use crate::links;
use crate::models::{Squad, SquadMember, User};
use crate::policies::SquadPolicy;

/// The squad behind an invite link, when logging in is on and the token is current.
async fn invited(config: &BattleNet, token: &str) -> laravel::Result<Squad> {
    laravel::abort_if(!config.has_login(), 404)?;

    Squad::first_where(Squad::invite_token.eq(token))
        .await?
        .ok_or_else(|| laravel::abort(404))
}

/// Log in first, then a page asking to join. Opening it never joins, so a chat app previewing
/// the link can't join anyone.
pub async fn show(
    auth: Auth<User>,
    config: Section<BattleNet>,
    Params(token): Params<String>,
) -> laravel::Result<Response> {
    let squad = invited(&config, &token).await?;
    let Some(user) = auth.user().await? else {
        return Ok(Redirect::to(links::login(&links::join(&token))).into_response());
    };
    if SquadMember::role(&squad, &user).await?.is_some() {
        return Ok(Redirect::to(links::squad(&squad.id)).into_response());
    }

    Ok(view("join", data! { squad, token }).into_response())
}

pub async fn store(
    auth: Auth<User>,
    config: Section<BattleNet>,
    Params(token): Params<String>,
) -> laravel::Result<Redirect> {
    let squad = invited(&config, &token).await?;
    let Some(user) = auth.user().await? else {
        return Ok(Redirect::to(links::login(&links::join(&token))));
    };

    SquadMember::add(&squad.id, user.id, Role::Member).await?;
    // The framework names the path in every log line, and this one's is a working invite.
    tracing::debug!(user = user.id, squad = squad.id, "joined a squad");

    Ok(Redirect::to(links::squad(&squad.id)))
}

/// Makes a new link; the old one stops working.
pub async fn update(auth: Auth<User>, mut squad: Squad) -> laravel::Result<Redirect> {
    auth.authorize(SquadPolicy::own, &squad).await?;

    squad.reset_invite().await?;

    Ok(Redirect::to(links::settings(&squad.id)))
}
