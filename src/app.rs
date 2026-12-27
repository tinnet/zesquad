use laravel::Application;
use laravel::foundation::{ApplicationBuilder, Host};
use laravel::http::layer;
use laravel::http::middleware::TokenMismatch;
use laravel::prelude::*;
use laravel::rate_limit::TooManyAttempts;
use laravel::session::csrf_field;
use laravel::view::Html;
use laravel::view::minijinja::value::{Rest, Value};
use laravel::view::minijinja::{self, Environment, State};
use tower_http::compression::CompressionLayer;
use zesquad_core::limit::wait_text;

use crate::config::auctions::Auctions;
use crate::config::limits::Limits;
use crate::config::services::BattleNet;
use crate::config::site::Site;
use crate::http::middleware::{
    Page, answer_health_checks, cache_assets, drop_cookies_when_public, follow_app_url,
    plain_cookies, require_password, share_page,
};
use crate::models::Users;
use crate::services::armory::refresh_armory;
use crate::services::auctions::follow_auctions;
use crate::services::battlenet_login::BattleNetLogin;
use crate::services::guild_sync::refresh_guilds;
use crate::{links, routes, version};

laravel::db::migrations!(fn migrations = "database/migrations");

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_migrations(migrations())
        .with_logging(|logging, _| {
            // Strangers don't get to pick our trace ids or what's sampled.
            logging.continue_incoming_traces(false);
        })
        .with_auth(|auth, _| {
            auth.session::<Users>();
        })
        .with_services(|app| {
            app.social().extend("battlenet", |config| BattleNetLogin {
                url: config.section::<BattleNet>().oauth_url.clone(),
            });
        })
        .with_routing(|routing, config| {
            let battlenet = config.section::<BattleNet>();
            let limits = *config.section::<Limits>();

            routing
                .web(move |route| routes::web::routes(route, &limits))
                .routes(routes::visitor::routes);
            routing.web(move |route| routes::accounts::routes(route, &limits));
            if battlenet.is_enabled() {
                routing.routes(routes::guilds::routes);
            }
        })
        .with_middleware(|middleware, config| {
            middleware
                .trust_proxies(&config.section::<Site>().trusted_proxies)
                .prepend(follow_app_url)
                .prepend(answer_health_checks)
                .replace(plain_cookies())
                .append(layer(CompressionLayer::new()))
                .append(cache_assets)
                .append(drop_cookies_when_public);
            middleware.web(|web| {
                web.append(require_password).append(share_page);
            });
        })
        .with_errors(|errors, _| {
            errors.render(|limited: &TooManyAttempts, _, status| {
                let seconds = limited.retry_after().as_secs();
                let page = view("errors.429", data! { wait => wait_text(seconds) });

                Some((status, page).with_header("retry-after", seconds))
            });
            errors.render(|_: &TokenMismatch, _, status| {
                Some((status, view("errors.form_expired", data! {})))
            });
            // htmx doesn't swap a 403 or 404, but it does follow HX-Refresh on a 200: the reload
            // shows the page as it is now (their session or membership ended, or someone else
            // removed that character).
            errors.respond(|response, _, request| {
                let is_gone = matches!(response.status().as_u16(), 403 | 404);
                if is_gone && request.header("hx-request").is_some() {
                    Response::new("").with_header("hx-refresh", "true")
                } else {
                    response
                }
            });
        })
        .with_ticks(|ticks, config| {
            // Whatever is added or asked for in between is looked up at once.
            ticks
                .every(1.minute(), refresh_armory)
                .immediately()
                .name("refresh-armory")
                .when(Host::is_server);
            ticks
                .every(1.minute(), refresh_guilds)
                .immediately()
                .name("refresh-guilds")
                .when(Host::is_server);
            if config.section::<Auctions>().enabled && config.section::<BattleNet>().is_enabled() {
                ticks
                    .every(1.minute(), follow_auctions)
                    .immediately()
                    .name("follow-auctions")
                    .when(Host::is_server);
            }
        })
        .with_views(|views, _| {
            views.share("version", version::short());
            views.share("asset_version", version::asset_tag());
            views.share("page", Page::default());
            // Forms carry a token when there's a session to check it with (see `resume_session`).
            views.minijinja(|environment| {
                link_without_host(environment);
                environment.add_function("csrf_field", || {
                    Value::from_safe_string(csrf_field().map_or_default(Html::into_string))
                });
            });
        })
}

/// Makes the views' `route(..)` leave out scheme and host (see [`links::relative`] for why).
fn link_without_host(environment: &mut Environment<'_>) {
    let route = environment
        .globals()
        .find_map(|(name, function)| (name == "route").then_some(function));
    let Some(route) = route else {
        return;
    };

    environment.add_function("route", move |state: &State, arguments: Rest<Value>| {
        let url = route.call(state, &arguments)?;

        Ok::<_, minijinja::Error>(links::relative(url.as_str().unwrap_or_default()))
    });
}

pub fn create() -> Application {
    configure().create()
}
