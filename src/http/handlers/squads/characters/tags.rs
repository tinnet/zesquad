//! The tags people type on a squad's characters.

use laravel::auth::Auth;
use laravel::prelude::*;
use laravel::validation::InvalidInput;
use zesquad_core::{MAX_TAG, split_tags};

use crate::models::{Character, Squad, Tag, User};
use crate::policies::SquadPolicy;

#[laravel::input]
#[validate(authorize(SquadPolicy::edit, route))]
pub struct NewTags {
    #[serde(default)]
    tags: String,
}

/// Adds the tags that are fine; the rest go back into the row's input to shorten.
pub async fn store(character: Character, Valid(form): Valid<NewTags>) -> laravel::Result<Redirect> {
    let (tags, rejected) = split_tags(&form.tags);
    character.tag(&tags).await?;
    if rejected.is_empty() {
        return Ok(Redirect::back());
    }

    let others = if tags.is_empty() {
        ""
    } else {
        " The others were."
    };
    let error = format!("Not added: tags are at most {MAX_TAG} characters.{others}");

    Ok(Redirect::back()
        .with_errors(InvalidInput::new().with("tags", error))
        .with("rejected_tags", rejected.join(", ")))
}

pub async fn destroy(
    auth: Auth<User>,
    squad: Squad,
    character: Character,
    tag: Tag,
) -> laravel::Result<Redirect> {
    auth.authorize(SquadPolicy::edit, &squad).await?;

    character.untag(&tag).await?;

    Ok(Redirect::back())
}
