//! The site's own link-preview card.

use laravel::prelude::*;
use zesquad_core::card;

use crate::links;
use crate::services::cards::{self, Cards};
use crate::version;

/// Which card a link asks for. A card's link names what the card shows, so it can be kept for
/// good.
#[laravel::query]
pub struct CardQuery {
    pub v: Option<String>,
}

pub async fn show(
    Query(query): Query<CardQuery>,
    cards: Inject<Cards>,
) -> laravel::Result<Response> {
    let version = version::short();
    if query.v.as_deref() != Some(version) {
        return Ok(cards::moved(format!(
            "/card.png?v={}",
            links::urlencode(version)
        )));
    }

    cards
        .respond(&format!("site/{version}"), card::site, None)
        .await
}
