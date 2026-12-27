//! A character's link-preview card: its newest render beside what it is.

use std::sync::Arc;

use laravel::auth::Auth;
use laravel::prelude::*;
use zesquad_core::card;

use crate::http::handlers::site_card::CardQuery;
use crate::http::presenters::Member;
use crate::links;
use crate::models::{Character, Squad, User};
use crate::policies::SquadPolicy;
use crate::services::cards::{self, Cards, png_size};

/// As with the page's previews, there's none for a private squad's.
pub async fn show(
    auth: Auth<User>,
    mut squad: Squad,
    mut character: Character,
    Query(query): Query<CardQuery>,
    cards: Inject<Cards>,
) -> laravel::Result<Response> {
    auth.authorize(SquadPolicy::view, &squad).await?;
    laravel::abort_if(squad.is_private(), 404)?;

    character.load_member().await?;
    squad.load(Squad::coloured_tags).await?;
    let member = Member::alone(&squad, &character).await?;
    let newest = character.visible_renders().first().await?;
    let version = member.card_version(&squad.name, newest.as_ref().map(|render| render.id));
    if query.v.as_ref() != Some(&version) {
        let path = links::character(&squad.id, &character.page_id);
        return Ok(cards::moved(format!("{path}/card.png?v={version}")));
    }

    let picture = match newest {
        Some(render) => render.png().await?.map(Arc::new),
        None => None,
    };
    let size = picture.as_deref().and_then(|png| png_size(png));

    cards
        .respond(
            &format!("character/{}/{}/{version}", squad.id, character.page_id),
            || card::character(&member.card(&squad.name, size)),
            picture,
        )
        .await
}
