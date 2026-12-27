//! The kept renders of a character, as PNGs. One never changes, so browsers keep it.

use laravel::auth::Auth;
use laravel::prelude::*;
use serde::Deserialize;

use crate::http::presenters::visible_renders;
use crate::models::{ArmoryCharacter, Character, Squad, User};
use crate::policies::SquadPolicy;

#[derive(Deserialize)]
pub struct LookParams {
    page: String,
    look: String,
}

pub async fn show(
    auth: Auth<User>,
    squad: Squad,
    Params(params): Params<LookParams>,
) -> laravel::Result<Response> {
    auth.authorize(SquadPolicy::view, &squad).await?;

    let character = Character::on_page(&squad, &params.page).await?;
    let known = ArmoryCharacter::from(&character);
    let look: Option<i64> = params
        .look
        .strip_suffix(".png")
        .and_then(|id| id.parse().ok());
    let visible = visible_renders(&known, character.added_at).await?;
    let render = visible
        .iter()
        .find(|render| Some(render.id) == look)
        .ok_or_else(|| laravel::abort(404))?;
    let png = known
        .render(render.id)
        .await?
        .ok_or_else(|| laravel::abort(404))?;

    Ok(png.with_headers([
        ("content-type", "image/png"),
        ("cache-control", "private, max-age=31536000, immutable"),
    ]))
}
