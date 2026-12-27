//! Your own place in a squad.

use laravel::auth::Auth;
use laravel::prelude::*;

use crate::models::{Squad, SquadMember, User};
use crate::policies::SquadPolicy;

/// A member leaves; the owner can't, only delete the squad.
pub async fn destroy(auth: Auth<User>, squad: Squad) -> laravel::Result<Redirect> {
    auth.authorize(SquadPolicy::leave, &squad).await?;

    if let Some(user) = auth.user().await? {
        SquadMember::remove(&squad, user.id).await?;
    }

    Ok(Redirect::to("/squads"))
}
