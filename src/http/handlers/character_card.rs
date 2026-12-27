//! A character's link-preview card: its newest render beside what it is.

use std::sync::Arc;

use laravel::auth::Auth;
use laravel::prelude::*;
use zesquad_core::card;

use super::characters::PageParam;
use super::site_card::CardQuery;
use crate::http::presenters::{Member, visible_renders};
use crate::links;
use crate::models::{ArmoryCharacter, Character, Squad, User};
use crate::policies::SquadPolicy;
use crate::services::cards::{self, Cards, png_size};

/// As with the page's previews, there's none for a private squad's.
pub async fn show(
    auth: Auth<User>,
    squad: Squad,
    Params(PageParam { page }): Params<PageParam>,
    Query(query): Query<CardQuery>,
    cards: Inject<Cards>,
) -> laravel::Result<Response> {
    auth.authorize(SquadPolicy::view, &squad).await?;
    laravel::abort_if(squad.is_private(), 404)?;

    let character = Character::on_page(&squad, &page).await?;
    let known = ArmoryCharacter::from(&character);
    let member = Member::of(&squad, &character).await?;
    let renders = visible_renders(&known, character.added_at).await?;
    let newest = renders.first().map(|render| render.id);
    let version = member.card_version(&squad.name, newest);
    if query.v.as_ref() != Some(&version) {
        let path = links::character(&squad.id, &page);
        return Ok(cards::moved(format!("{path}/card.png?v={version}")));
    }

    let picture = match newest {
        Some(id) => known.render(id).await?.map(Arc::new),
        None => None,
    };
    let size = picture.as_deref().and_then(|png| png_size(png));

    cards
        .respond(
            &format!("character/{}/{page}/{version}", squad.id),
            || card::character(&member.card(&squad.name, size)),
            picture,
        )
        .await
}
