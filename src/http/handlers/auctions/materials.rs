use laravel::config::Section;
use laravel::prelude::*;
use serde::Deserialize;
use zesquad_core::items::Material;

use super::{section, visit};
use crate::config::site::Site;
use crate::http::presenters::auctions::sections::{ScopeQuery, materials};

/// A material's slug; any other text is a 404.
#[derive(Deserialize)]
#[serde(try_from = "String")]
pub struct MaterialParam(Material);

impl TryFrom<String> for MaterialParam {
    type Error = &'static str;

    fn try_from(slug: String) -> Result<Self, Self::Error> {
        Material::parse(&slug).map(Self).ok_or("no such material")
    }
}

/// A kind of material's prices in a house.
pub async fn show(
    Params(MaterialParam(material)): Params<MaterialParam>,
    Query(query): Query<ScopeQuery>,
    site: Section<Site>,
    request: Request,
) -> laravel::Result<Response> {
    let visit = visit(query, &site, &request)?;
    let page = materials::page(material, &visit).await?;

    Ok(section(&visit, page))
}
