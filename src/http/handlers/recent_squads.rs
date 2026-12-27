//! The list of squads opened in this browser.

use laravel::prelude::*;
use serde::Deserialize;

use crate::http::recent;

#[derive(Deserialize)]
pub struct Opened {
    id: String,
}

pub async fn destroy(Params(opened): Params<Opened>, request: Request) -> Response {
    let mut recent = recent::opened(&request);
    recent.forget(&opened.id);

    recent::remember(&request, Redirect::to("/squads").into_response(), &recent)
}
