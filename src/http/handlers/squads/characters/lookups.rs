//! Asking the Armory about a character again.

use laravel::auth::Auth;
use laravel::model::update;
use laravel::prelude::*;
use zesquad_core::refresh::Status;

use crate::models::{Character, Squad, Text, User};
use crate::policies::SquadPolicy;
use crate::services::armory::look_up_soon;

pub async fn store(
    auth: Auth<User>,
    squad: Squad,
    mut character: Character,
) -> laravel::Result<Redirect> {
    auth.authorize(SquadPolicy::edit, &squad).await?;

    update!(character.armory() { status: Text(Status::Pending) }).await?;
    look_up_soon(&mut character).await?;

    Ok(Redirect::back())
}
