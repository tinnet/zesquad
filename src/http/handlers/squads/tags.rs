//! The colours a squad picked for its tags.

use laravel::prelude::*;
use serde::{Deserialize, Deserializer, de};
use zesquad_core::Tag;
use zesquad_core::tags::Colour;

use super::settings;
use crate::http::rules::parsed_by;
use crate::models::{self, Squad};
use crate::policies::SquadPolicy;

/// A tag by its key; what can't be one is a 404. Tags characters get from the Armory have no row
/// until they have a colour.
#[derive(Deserialize)]
pub struct TagParam {
    #[serde(deserialize_with = "tag")]
    tag: Tag,
}

fn tag<'de, D: Deserializer<'de>>(key: D) -> Result<Tag, D::Error> {
    let tag = Tag::new(&String::deserialize(key)?).map_err(de::Error::custom)?;

    tag.ok_or_else(|| de::Error::custom("an empty tag"))
}

#[laravel::input]
#[validate(authorize(SquadPolicy::edit, route))]
pub struct PickColour {
    #[validate(
        required_without(reset).message("pick a colour like #3fc7eb"),
        parsed_by(Colour::parse).if_given()
    )]
    colour: Option<String>,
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
    match form.colour.filter(|_| form.reset.is_none()) {
        Some(colour) => models::Tag::pick(&squad, &tag, Colour::parse(&colour)?).await?,
        None => models::Tag::reset(&squad, &tag).await?,
    }

    Ok(redirect!(settings::edit, &squad).with_fragment("tag-colours"))
}
