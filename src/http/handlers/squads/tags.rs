//! The colours a squad picked for its tags.

use laravel::prelude::*;
use laravel::validation::invalid;
use serde::Deserialize;
use zesquad_core::Tag;
use zesquad_core::tags::Colour;

use super::settings;
use crate::models::{self, Squad};
use crate::policies::SquadPolicy;

/// A tag's key. Tags characters get from the Armory have no row until they have a colour.
#[derive(Deserialize)]
pub struct TagParam {
    tag: String,
}

#[laravel::input]
#[validate(authorize(SquadPolicy::edit, route))]
pub struct PickColour {
    #[serde(default)]
    colour: String,
    /// Set by the reset button: back to the default colour.
    reset: Option<String>,
}

/// Picks or resets one, then goes back to the colours on the settings page; htmx follows the
/// redirect and swaps them in.
pub async fn update(
    squad: Squad,
    Params(TagParam { tag }): Params<TagParam>,
    Valid(form): Valid<PickColour>,
) -> laravel::Result<Redirect> {
    let tag = match Tag::new(&tag) {
        Ok(tag) => tag.ok_or_else(|| laravel::abort(404))?,
        Err(error) => invalid!(colour => error.to_string()),
    };
    if form.reset.is_some() {
        models::Tag::reset(&squad, &tag).await?;
    } else {
        match Colour::parse(&form.colour) {
            Ok(colour) => models::Tag::pick(&squad, &tag, colour).await?,
            Err(error) => invalid!(colour => error.to_string()),
        }
    }

    Ok(redirect!(settings::edit, &squad).with_fragment("tag-colours"))
}
