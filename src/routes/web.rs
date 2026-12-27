use laravel::prelude::*;
use laravel::routing::resource;

use crate::config::limits::Limits;
use crate::http::handlers::squads::{
    self, characters, invite, members, membership, settings, tags, visibility, webhook,
};
use crate::http::handlers::{login, password, recent, theme, version};
use crate::http::middleware::{claim_open_squad, require_password};

/// With a shared password set, everything here needs it but what opts out.
pub fn routes(route: &mut Router, limits: &Limits) {
    route
        .without_middleware::<require_password>()
        .group(|route| {
            route.get("/version", version::show);
            route.post("/theme", theme::update);

            route.get("/login", password::create);
            route
                .post("/login", password::store)
                .middleware(limits.throttle_logins());
            route.post("/logout", login::destroy);
        });

    route
        .post("/squads", squads::store)
        .middleware(limits.throttle_new_squads());
    route
        .delete("/recent/{id}", recent::destroy)
        .middleware(limits.throttle_changes());
    route
        .prefix("/s/{squad}")
        .middleware(claim_open_squad)
        .group(|route| {
            route.get("/settings", settings::edit);
        });
    route
        .prefix("/s/{squad}")
        .middleware((limits.throttle_changes(), claim_open_squad))
        .scope_bindings()
        .group(squad_forms);

    route.fallback(async || laravel::abort(404));
}

/// What a squad's forms do. Each asks `SquadPolicy` first: the ones with input on its type, the
/// others in their handler.
fn squad_forms(route: &mut Router) {
    route.put("/", squads::update);
    route.delete("/", squads::destroy);
    resource!(visibility).single();
    resource!(invite).single();
    route.delete("/members/{user}", members::destroy);
    resource!(membership).single();
    resource!(webhook).single();
    resource!(tags);

    resource!(characters::{store, update, destroy});
    resource!(characters::lookups);
    resource!(characters::tags);
}
