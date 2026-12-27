use laravel::http::MiddlewareGroup;
use laravel::prelude::*;

use crate::http::handlers::{
    auctions, character_card, character_looks, characters, guild_card, guilds, home, rosters,
    site_card, squad_card, squads,
};
use crate::http::middleware::{
    claim_open_squad, plain_cookies, require_password, resume_session, share_page,
    throttle_new_guilds,
};

/// Pages people only read. They don't start a session, only go on with one: the `web` group
/// would write one to the database for every link preview and crawler.
pub fn routes(route: &mut Router) {
    route
        .middleware(
            MiddlewareGroup::new()
                .with(plain_cookies())
                .with(resume_session)
                .with(require_password)
                .with(share_page),
        )
        .group(pages);
}

fn pages(route: &mut Router) {
    route.get("/", home::index);
    route.view("/privacy", "privacy");
    route.get("/card.png", site_card::show);

    route.get("/squads", squads::index);
    route
        .prefix("/s/{squad}")
        .middleware(claim_open_squad)
        .group(|route| {
            route.get("/", squads::show);
            route.get("/card.png", squad_card::show);
            route.get("/roster", rosters::show);
            route.get("/c/{page}", characters::show);
            route.get("/c/{page}/card.png", character_card::show);
            route.get("/c/{page}/looks/{look}", character_looks::show);
        });

    route
        .get("/g/{region}/{slug}", guilds::show)
        .middleware(throttle_new_guilds);
    route.get("/g/{region}/{slug}/card.png", guild_card::show);

    route.get("/auctions", auctions::index);
    route.get("/auctions/cooldowns", auctions::cooldowns::index);
    route.get("/auctions/processing", auctions::processing::index);
    route.get("/auctions/potions", auctions::potions::index);
    route.get("/auctions/waylaid", auctions::waylaid::index);
    route.get("/auctions/materials/{material}", auctions::materials::show);
    route.get("/auctions/items/{item}", auctions::items::show);
    route.get(
        "/auctions/items/{item}/card.png",
        auctions::item_cards::show,
    );
}
