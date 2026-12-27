use laravel::config::Section;
use laravel::prelude::*;

use super::{section, visit};
use crate::config::site::Site;
use crate::http::presenters::auctions::sections::{ScopeQuery, potions};

/// What flasks, potions and elixirs cost and earn in a house.
pub async fn index(
    Query(query): Query<ScopeQuery>,
    site: Section<Site>,
    request: Request,
) -> laravel::Result<Response> {
    let visit = visit(query, &site, &request)?;
    let page = potions::page(&visit).await?;

    Ok(section(&visit, page))
}
