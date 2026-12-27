use laravel::prelude::*;
use zesquad_core::auctions::followed;
use zesquad_core::{Region, items};

use crate::http::presenters::auctions::ItemCard;
use crate::models::Item;
use crate::services::cards::{self, Cards};

/// A card's link names the house and the snapshot (`at`) it shows, so it can be kept for good.
#[laravel::query]
pub struct CardQuery {
    region: Option<String>,
    house: Option<u32>,
    at: Option<i64>,
}

/// An item's link-preview card in a house; asked for as of another snapshot, the way to it as
/// it is now.
pub async fn show(
    item: Item,
    Query(query): Query<CardQuery>,
    cards: Inject<Cards>,
) -> laravel::Result<Response> {
    let region: Option<Region> = query.region.and_then(|r| r.parse().ok());
    let Some(house) = followed().find(|h| Some(h.region) == region && Some(h.id) == query.house)
    else {
        return Err(laravel::abort(404));
    };
    let card = ItemCard::latest(item.id, house).await?;
    if query.at != Some(card.at()) {
        return Ok(cards::moved(card.path()));
    }
    let key = card.path();
    if let Some(kept) = cards.kept(&key) {
        return Ok(kept);
    }

    let icon = cards.icon(&items::icon_url(item.icon, 56)).await;
    let svg = card.draw(item.known().as_ref(), icon.is_some()).await?;
    cards.respond(&key, || svg, icon).await
}
