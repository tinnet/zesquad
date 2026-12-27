use laravel::prelude::*;

use crate::http::handlers::guilds::{self, card};
use crate::http::middleware::{throttle_new_guilds, visitors};

/// Guild pages, when Armory lookups are on: there's nothing else to show on them.
pub fn routes(route: &mut Router) {
    route
        .prefix("/g/{region}/{slug}")
        .middleware(visitors())
        .group(|route| {
            route.get("/", guilds::show).middleware(throttle_new_guilds);
            route.get("/card.png", card::show);
        });
}
