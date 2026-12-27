use laravel::prelude::*;

use crate::http::handlers::squads::{self, characters};
use crate::http::handlers::{auctions, home, site_card, theme, version};
use crate::http::middleware::{claim_open_squad, require_password, visitors};

/// Pages people only read, and the switch for how they look.
pub fn routes(route: &mut Router) {
    route.get("/version", version::show);

    route.middleware(visitors()).group(|route| {
        pages(route);
        // Only sets a cookie. The shared password's page has it too.
        route
            .post("/theme", theme::update)
            .without_middleware::<require_password>();
        route.fallback(async || laravel::abort(404));
    });
}

fn pages(route: &mut Router) {
    route.get("/", home::index);
    route.view("/privacy", "privacy");
    route.get("/card.png", site_card::show);

    route.get("/squads", squads::index);
    route
        .prefix("/s/{squad}")
        .middleware(claim_open_squad)
        .scope_bindings()
        .group(|route| {
            route.get("/", squads::show);
            route.get("/card.png", squads::card::show);
            route.get("/roster", squads::roster::show);
            route.get("/c/{character}", characters::show);
            route.get("/c/{character}/card.png", characters::card::show);
            route.get("/c/{character}/looks/{look}", characters::looks::show);
        });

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
