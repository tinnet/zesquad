use laravel::auth::Authenticate;
use laravel::prelude::*;

use crate::config::limits::Limits;
use crate::http::handlers::account::{self, sessions};
use crate::http::handlers::{invites, login};
use crate::http::middleware::need_accounts;

/// Battle.net accounts. The routes are there with logging in off too: the framework wants its
/// login page to have one.
pub fn routes(route: &mut Router, limits: &Limits) {
    route
        .middleware(need_accounts)
        .group(|route| pages(route, limits));
}

fn pages(route: &mut Router, limits: &Limits) {
    route
        .get("/auth/login", login::create)
        .middleware(limits.throttle_logins());
    route.get("/auth/callback", login::store);

    route.middleware(Authenticate).group(|route| {
        route.get("/account", account::show);
        route.middleware(limits.throttle_changes()).group(|route| {
            route.delete("/account", account::destroy);
            route.delete("/account/sessions", sessions::destroy);
        });
    });

    route.get("/join/{squad:invite_token}", invites::show);
    route
        .post("/join/{squad:invite_token}", invites::store)
        .middleware(limits.throttle_changes());
}
