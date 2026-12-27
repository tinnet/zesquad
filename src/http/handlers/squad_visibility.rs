//! Who can see a squad.

use laravel::auth::Auth;
use laravel::prelude::*;
use zesquad_core::access::Visibility;

use crate::links;
use crate::models::{Squad, Text, User};
use crate::policies::SquadPolicy;

#[laravel::input]
pub struct PickVisibility {
    visibility: Option<String>,
}

/// One of [`Visibility::CHOICES`]; anything else (`open` included, which is only for squads from
/// before accounts) changes nothing.
pub async fn update(
    auth: Auth<User>,
    mut squad: Squad,
    request: Request,
) -> laravel::Result<Redirect> {
    auth.authorize(SquadPolicy::own, &squad).await?;

    let input: PickVisibility = request.parse()?;
    if let Ok(visibility) = input.visibility.unwrap_or_default().parse::<Visibility>()
        && Visibility::CHOICES.contains(&visibility)
    {
        laravel::model::update!(squad {
            visibility: Text(visibility)
        })
        .await?;
    }

    Ok(Redirect::to(links::settings(&squad.id)))
}
