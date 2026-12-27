//! A squad's roster on its own, for htmx to poll while lookups run.

use laravel::auth::Auth;
use laravel::prelude::*;
use laravel::view::View;

use super::RosterQuery;
use crate::http::presenters::Roster;
use crate::models::{Squad, User};
use crate::policies::{SquadAccess, SquadPolicy};

pub async fn show(
    auth: Auth<User>,
    mut squad: Squad,
    Query(query): Query<RosterQuery>,
) -> laravel::Result<View> {
    auth.authorize(SquadPolicy::view, &squad).await?;

    let access = SquadAccess::of(auth.user().await?.as_ref(), &squad).await?;
    squad.load_roster().await?;
    let roster = Roster::of(&squad, access.edit, query.view()).await?;

    Ok(view("roster", data! { roster }))
}
