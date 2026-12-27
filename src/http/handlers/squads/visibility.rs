//! Who can see a squad.

use laravel::model::update;
use laravel::prelude::*;

use super::settings;
use crate::models::{Squad, Text};
use crate::policies::SquadPolicy;

/// The choices are `Visibility::CHOICES`; `open` is only for squads from before accounts.
#[laravel::input]
#[validate(authorize(SquadPolicy::own, route))]
pub struct PickVisibility {
    #[validate(one_of(["private", "unlisted", "public"]))]
    visibility: String,
}

pub async fn update(
    mut squad: Squad,
    Valid(form): Valid<PickVisibility>,
) -> laravel::Result<Redirect> {
    update!(squad {
        visibility: Text(form.visibility.parse()?)
    })
    .await?;

    Ok(redirect!(settings::edit, &squad))
}
