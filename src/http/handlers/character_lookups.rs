//! Asking the Armory about a character again.

use laravel::auth::Auth;
use laravel::prelude::*;

use super::characters::CharacterParam;
use super::rosters;
use crate::http::presenters::Outcome;
use crate::models::{Character, Squad, User};
use crate::policies::SquadPolicy;
use crate::services::armory::look_up_soon;

pub async fn store(
    auth: Auth<User>,
    squad: Squad,
    Params(CharacterParam { character }): Params<CharacterParam>,
    request: Request,
) -> laravel::Result<Response> {
    auth.authorize(SquadPolicy::edit, &squad).await?;

    if let Some(character) = Character::in_squad(&squad, character).await? {
        character.request_refresh().await?;
        look_up_soon()?;
    }

    rosters::changed(&request, &auth, &squad, Outcome::default()).await
}
