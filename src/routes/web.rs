use laravel::prelude::*;

use crate::http::handlers::{
    account, account_sessions, auctions, character_card, character_looks, character_lookups,
    character_tags, characters, guild_card, guilds, home, invites, login, password, recent_squads,
    rosters, site_card, squad_card, squad_members, squad_membership, squad_settings,
    squad_visibility, squad_webhook, squads, tag_colours, theme, version,
};
use crate::http::middleware::{
    claim_open_squad, require_login, require_password, throttle_changes, throttle_logins,
    throttle_new_guilds, throttle_new_squads,
};

/// With a shared password set, everything here needs it but what opts out.
pub fn routes(route: &mut Router) {
    route
        .without_middleware::<require_password>()
        .group(|route| {
            route.get("/version", version::show);
            route.post("/theme", theme::update);

            route.get("/login", password::create);
            route
                .post("/login", password::store)
                .middleware(throttle_logins);
            route.post("/logout", login::destroy);
        });
    route.get("/card.png", site_card::show);

    route
        .get("/auth/login", login::create)
        .middleware(throttle_logins);
    route.get("/auth/callback", login::store);

    route.middleware(require_login).group(|route| {
        route.get("/account", account::show);
        route.middleware(throttle_changes).group(|route| {
            route.post("/account/delete", account::destroy);
            route.post("/account/sessions/delete", account_sessions::destroy);
        });
    });

    route
        .get("/g/{region}/{slug}", guilds::show)
        .middleware(throttle_new_guilds);
    route.get("/g/{region}/{slug}/card.png", guild_card::show);

    route.view("/privacy", "privacy");

    squad_routes(route);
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

    route.fallback(async || laravel::abort(404));
}

/// Squads and their characters. Every handler below `/s/{squad}` starts by asking `SquadPolicy`.
fn squad_routes(route: &mut Router) {
    route.get("/", home::index);
    route.get("/squads", squads::index);
    route
        .post("/squads", squads::store)
        .middleware(throttle_new_squads);
    route
        .post("/recent/{id}/forget", recent_squads::destroy)
        .middleware(throttle_changes);

    route.get("/join/{token}", invites::show);
    route
        .post("/join/{token}", invites::store)
        .middleware(throttle_changes);

    route
        .prefix("/s/{squad}")
        .middleware(claim_open_squad)
        .group(|route| {
            route.get("/", squads::show);
            route.get("/card.png", squad_card::show);
            route.get("/roster", rosters::show);
            route.get("/settings", squad_settings::edit);
            route.get("/c/{page}", characters::show);
            route.get("/c/{page}/card.png", character_card::show);
            route.get("/c/{page}/looks/{look}", character_looks::show);
        });

    route
        .prefix("/s/{squad}")
        .middleware((throttle_changes, claim_open_squad))
        .group(|route| {
            route.post("/name", squads::update);
            route.post("/delete", squads::destroy);
            route.post("/visibility", squad_visibility::update);
            route.post("/invite/reset", invites::update);
            route.post("/members/{member}/delete", squad_members::destroy);
            route.post("/leave", squad_membership::destroy);
            route.post("/discord", squad_webhook::store);
            route.post("/discord/delete", squad_webhook::destroy);
            route.post("/tags/{tag}/colour", tag_colours::update);

            route.post("/characters", characters::store);
            route.post("/characters/{character}/name", characters::update);
            route.post("/characters/{character}/delete", characters::destroy);
            route.post("/characters/{character}/refresh", character_lookups::store);
            route.post("/characters/{character}/tags", character_tags::store);
            route.post(
                "/characters/{character}/tags/{tag}/delete",
                character_tags::destroy,
            );
        });
}
