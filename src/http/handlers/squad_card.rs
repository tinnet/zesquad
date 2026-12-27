//! A squad's link-preview card.

use laravel::auth::Auth;
use laravel::prelude::*;
use zesquad_core::card;

use super::site_card::CardQuery;
use crate::http::presenters::{Outcome, Roster, RosterView};
use crate::links;
use crate::models::{Squad, User};
use crate::policies::SquadPolicy;
use crate::services::cards::{self, Cards};

/// As with the page's previews, there's none of a private squad.
pub async fn show(
    auth: Auth<User>,
    mut squad: Squad,
    Query(query): Query<CardQuery>,
    cards: Inject<Cards>,
) -> laravel::Result<Response> {
    auth.authorize(SquadPolicy::view, &squad).await?;
    laravel::abort_if(squad.is_private(), 404)?;

    squad.load_roster().await?;
    let roster = Roster::of(&squad, false, RosterView::default(), Outcome::default()).await?;
    let version = roster.card_version(&squad);
    if query.v.as_ref() != Some(&version) {
        return Ok(cards::moved(format!(
            "{}/card.png?v={version}",
            links::squad(&squad.id)
        )));
    }

    cards
        .respond(
            &format!("squad/{}/{version}", squad.id),
            || card::squad(&roster.card(&squad)),
            None,
        )
        .await
}
