//! A squad's roster on its own, for htmx: polling for lookups, and what a form changed.

use laravel::auth::Auth;
use laravel::http::StatusCode;
use laravel::prelude::*;
use laravel::view::View;

use super::squads::{self, RosterQuery};
use crate::http::presenters::{Outcome, Roster, RosterView};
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
    let roster = Roster::of(&squad, access.edit, query.view(), Outcome::default()).await?;

    Ok(view("roster", data! { roster }))
}

/// The filter and sort a roster form was posted from, to come back to.
#[laravel::input]
struct PostedFrom {
    filter: Option<String>,
    sort: Option<String>,
}

/// After a change: htmx gets the new roster, a plain form post a redirect back to the page, or
/// the page saying what went wrong.
pub async fn changed(
    request: &Request,
    auth: &Auth<User>,
    mut squad: Squad,
    outcome: Outcome,
) -> laravel::Result<Response> {
    let from: PostedFrom = request.parse()?;
    let look = RosterView::new(from.filter.as_deref(), from.sort.as_deref());
    let htmx = request.header("hx-request").is_some();
    if !htmx && !outcome.failed() {
        return Ok(Redirect::to(look.link(&squad)).into_response());
    }

    let access = SquadAccess::of(auth.user().await?.as_ref(), &squad).await?;
    squad.load_roster().await?;
    let roster = Roster::of(&squad, access.edit, look, outcome).await?;
    if htmx {
        return Ok(view("roster", data! { roster }).into_response());
    }

    Ok((
        StatusCode::UNPROCESSABLE_ENTITY,
        squads::page(&squad, access, &roster),
    )
        .into_response())
}
