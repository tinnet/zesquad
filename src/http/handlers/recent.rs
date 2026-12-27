//! The list of squads opened in this browser.

use laravel::prelude::*;

use super::squads;
use crate::http::recent;

pub async fn destroy(Params(id): Params<String>, request: Request) -> Response {
    let mut recent = recent::opened(&request);
    recent.forget(&id);

    recent::remember(&request, redirect!(squads::index).into_response(), &recent)
}
