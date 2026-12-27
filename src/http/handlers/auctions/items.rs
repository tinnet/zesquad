use laravel::config::Section;
use laravel::prelude::*;
use laravel::view::View;

use crate::config::site::Site;
use crate::http::presenters::auctions::{ItemQuery, ItemView, TZ_COOKIE};
use crate::models::Item;

/// An item seen at the auction houses, or what was searched for from its page.
pub async fn show(
    item: Item,
    Query(query): Query<ItemQuery>,
    site: Section<Site>,
    request: Request,
) -> laravel::Result<View> {
    let browser = request.cookie(TZ_COOKIE);
    let clock = (site.region()?, browser.as_deref());

    Ok(
        match ItemView::load((item.id, item.known()), query, clock).await? {
            ItemView::Page(page) => view("auction_item", page),
            ItemView::Search(page) => view("auction_item_search", page),
        },
    )
}
