//! The colours a squad picked for its tags.

use laravel::auth::Auth;
use laravel::http::StatusCode;
use laravel::prelude::*;
use serde::Deserialize;
use zesquad_core::Tag;
use zesquad_core::tags::Colour;

use super::squad_settings::{self, Problems};
use crate::links;
use crate::models::{Squad, TagColour, User};
use crate::policies::SquadPolicy;

#[derive(Deserialize)]
pub struct TagParam {
    tag: String,
}

#[laravel::input]
pub struct PickColour {
    colour: Option<String>,
    /// Set by the reset button: back to the default colour.
    reset: Option<String>,
}

pub async fn update(
    auth: Auth<User>,
    squad: Squad,
    Params(TagParam { tag }): Params<TagParam>,
    request: Request,
) -> laravel::Result<Response> {
    auth.authorize(SquadPolicy::edit, &squad).await?;

    let input: PickColour = request.parse()?;
    let error = match Tag::new(&tag) {
        Ok(None) => return Err(laravel::abort(404)),
        Err(error) => error.to_string(),
        Ok(Some(tag)) => {
            let colour = Colour::parse(&input.colour.unwrap_or_default());
            match (input.reset, colour) {
                (Some(_), _) => TagColour::reset(&squad, &tag).await?,
                (None, Ok(colour)) => TagColour::pick(&squad, &tag, &colour).await?,
                (None, Err(error)) => {
                    return refused(&auth, &squad, &request, error.to_string()).await;
                }
            }

            // Back to the colours on the settings page; htmx follows the redirect and swaps
            // them in.
            let colours = format!("{}#tag-colours", links::settings(&squad.id));
            return Ok(Redirect::to(colours).into_response());
        }
    };

    refused(&auth, &squad, &request, error).await
}

async fn refused(
    auth: &Auth<User>,
    squad: &Squad,
    request: &Request,
    error: String,
) -> laravel::Result<Response> {
    let problems = Problems {
        colour: Some(error),
        ..Problems::default()
    };
    let page = squad_settings::page(auth, squad, problems).await?;
    // htmx swaps only successful responses in.
    let status = if request.header("hx-request").is_some() {
        StatusCode::OK
    } else {
        StatusCode::UNPROCESSABLE_ENTITY
    };

    Ok((status, page).into_response())
}
