//! A squad's invite link. What it leads to is in `handlers/invites.rs`.

use laravel::auth::Auth;
use laravel::prelude::*;

use super::settings;
use crate::models::{Squad, User};
use crate::policies::SquadPolicy;

/// Makes a new link; the old one stops working.
pub async fn update(auth: Auth<User>, mut squad: Squad) -> laravel::Result<Redirect> {
    auth.authorize(SquadPolicy::own, &squad).await?;

    squad.reset_invite().await?;

    Ok(redirect!(settings::edit, &squad))
}
