//! The kept renders of a character, as PNGs. One never changes, so browsers keep it.

use laravel::auth::Auth;
use laravel::prelude::*;
use serde::Deserialize;

use crate::models::{Character, Squad, User};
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

    let on_page = squad
        .characters()
        .filter(Character::page_id.eq(&params.page));
    let character = on_page.first_or_fail().await?;
    let look: i64 = params
        .look
        .strip_suffix(".png")
        .and_then(|id| id.parse().ok())
        .ok_or_else(|| laravel::abort(404))?;
    let render = character.visible_renders().find_or_fail(look).await?;
    let png = render.png().await?.ok_or_else(|| laravel::abort(404))?;

    Ok(png.with_headers([
        ("content-type", "image/png"),
        ("cache-control", "private, max-age=31536000, immutable"),
    ]))
}
