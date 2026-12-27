use laravel::config::Section;
use laravel::prelude::*;
use zesquad_core::items::Material;

use super::{section, visit};
use crate::config::site::Site;
use crate::http::presenters::auctions::sections::{ScopeQuery, materials};

/// A kind of material's prices in a house.
pub async fn show(
    Params(material): Params<String>,
    Query(query): Query<ScopeQuery>,
    site: Section<Site>,
    request: Request,
) -> laravel::Result<Response> {
    let Some(material) = Material::parse(&material) else {
        return Err(laravel::abort(404));
    };
    let visit = visit(query, &site, &request)?;
    let page = materials::page(material, &visit).await?;

    Ok(section(&visit, page))
}
