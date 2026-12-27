//! The auction house pages.

pub mod cooldowns;
pub mod item_cards;
pub mod items;
pub mod materials;
pub mod potions;
pub mod processing;
pub mod waylaid;

use laravel::config::Section;
use laravel::cookie::Cookie;
use laravel::prelude::*;
use laravel::view::View;
use zesquad_core::Region;
use zesquad_core::auctions::{House, followed};

use crate::config::auctions::Auctions;
use crate::config::site::Site;
use crate::http::presenters::auctions::sections::{ScopeQuery, SectionPage, Visit};
use crate::http::presenters::auctions::{AuctionsPage, AuctionsQuery};

/// The cookie that remembers the house picked last: `eu-113`.
pub const HOUSE_COOKIE: &str = "zesquad_house";

/// The market overview, or what was searched for.
pub async fn index(
    Query(query): Query<AuctionsQuery>,
    auctions: Section<Auctions>,
    site: Section<Site>,
    request: Request,
) -> laravel::Result<View> {
    let picked = (site.region()?, remembered(&request));

    Ok(view(
        "auctions",
        AuctionsPage::load(query, picked, auctions.enabled).await?,
    ))
}

/// The house this browser picked last on an auction page, if it's still followed.
fn remembered(request: &Request) -> Option<House> {
    let cookie = request.cookie(HOUSE_COOKIE)?;
    let (region, id) = cookie.split_once('-')?;
    let (region, id): (Region, u32) = (region.parse().ok()?, id.parse().ok()?);

    followed().find(|h| h.region == region && h.id == id)
}

/// The page beside the overview that `request` asks for with `query`.
fn visit(query: ScopeQuery, site: &Site, request: &Request) -> laravel::Result<Visit> {
    Visit::new(query, remembered(request), site.region()?)
}

/// Such a page, remembering its house when the link picked it.
fn section(visit: &Visit, page: SectionPage) -> Response {
    let page = view("auction_section", page);
    if !visit.picked_now() {
        return page.into_response();
    }
    let house = format!("{}-{}", visit.house.region.as_str(), visit.house.id);

    page.with_cookie(Cookie::new(HOUSE_COOKIE, house).forever())
        .into_response()
}
