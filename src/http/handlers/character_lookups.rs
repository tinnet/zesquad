//! Asking the Armory about a character again.

use laravel::auth::Auth;
use laravel::model::update;
use laravel::prelude::*;
use zesquad_core::refresh::Status;

use super::characters::CharacterParam;
use super::rosters;
use crate::http::presenters::Outcome;
use crate::models::{Squad, Text, User};
use crate::policies::SquadPolicy;
use crate::services::armory::look_up_soon;

pub async fn store(
    auth: Auth<User>,
    squad: Squad,
    Params(CharacterParam { character }): Params<CharacterParam>,
    request: Request,
) -> laravel::Result<Response> {
    auth.authorize(SquadPolicy::edit, &squad).await?;

    if let Some(character) = squad.characters().find(character).await? {
        update!(character.armory() { status: Text(Status::Pending) }).await?;
        look_up_soon()?;
    }

    rosters::changed(&request, &auth, squad, Outcome::default()).await
}
