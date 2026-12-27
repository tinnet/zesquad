//! Who can see a squad.

use laravel::model::update;
use laravel::prelude::*;
use zesquad_core::access::Visibility;

use super::settings;
use crate::http::rules::parsed_by;
use crate::models::{Squad, Text};
use crate::policies::SquadPolicy;

/// `open` isn't among the choices: it's only for squads from before accounts.
#[laravel::input]
#[validate(authorize(SquadPolicy::own, route))]
pub struct PickVisibility {
    #[validate(parsed_by(choice))]
    visibility: String,
}

fn choice(picked: &str) -> Result<Visibility, &'static str> {
    let picked = picked.parse().ok();

    picked
        .filter(|picked| Visibility::CHOICES.contains(picked))
        .ok_or("pick who can see the squad")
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
