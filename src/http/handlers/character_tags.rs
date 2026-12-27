//! The tags people type on a squad's characters.

use laravel::auth::Auth;
use laravel::prelude::*;
use serde::Deserialize;
use zesquad_core::{MAX_TAG, split_tags};

use super::characters::CharacterParam;
use super::rosters;
use crate::http::presenters::{Outcome, RowError};
use crate::models::{Character, Squad, User};
use crate::policies::SquadPolicy;

#[derive(Deserialize)]
pub struct TagParams {
    character: i64,
    tag: String,
}

#[laravel::input]
pub struct NewTags {
    tags: Option<String>,
}

/// Adds the tags that are fine; the rest stay in the row's input to shorten.
pub async fn store(
    auth: Auth<User>,
    squad: Squad,
    Params(CharacterParam { character: id }): Params<CharacterParam>,
    request: Request,
) -> laravel::Result<Response> {
    auth.authorize(SquadPolicy::edit, &squad).await?;

    let input: NewTags = request.parse()?;
    let (tags, rejected) = split_tags(input.tags.as_deref().unwrap_or_default());
    if let Some(character) = Character::in_squad(&squad, id).await? {
        character.tag(&tags).await?;
    }
    let row_error = (!rejected.is_empty()).then(|| RowError {
        id,
        field: "tags",
        message: format!(
            "Not added: tags are at most {MAX_TAG} characters.{}",
            if tags.is_empty() {
                ""
            } else {
                " The others were."
            }
        ),
        input: rejected.join(", "),
    });
    let outcome = Outcome {
        row_error,
        ..Outcome::default()
    };

    rosters::changed(&request, &auth, &squad, outcome).await
}

pub async fn destroy(
    auth: Auth<User>,
    squad: Squad,
    Params(TagParams { character, tag }): Params<TagParams>,
    request: Request,
) -> laravel::Result<Response> {
    auth.authorize(SquadPolicy::edit, &squad).await?;

    if let Some(character) = Character::in_squad(&squad, character).await? {
        character.untag(&tag).await?;
    }

    rosters::changed(&request, &auth, &squad, Outcome::default()).await
}
