//! Slowing down repeated logins and changes, per person. How often is in `config/limits.rs`.

use laravel::config::Section;
use laravel::http::middleware::Throttle;
use laravel::http::{Next, Request, Response, middleware};
use laravel::routing::Params;
use zesquad_core::Region;
use zesquad_core::guild::Slug;

use crate::config::limits::Limits;
use crate::models::{Guild, Text};

/// Starting a login, with Battle.net or the shared password.
#[middleware]
pub async fn throttle_logins(
    limits: Section<Limits>,
    request: Request,
    next: Next,
) -> laravel::Result<Response> {
    Throttle::per_minute(limits.logins)
        .bucket("logins")
        .handle(request, next)
        .await
}

/// Starting a squad.
#[middleware]
pub async fn throttle_new_squads(
    limits: Section<Limits>,
    request: Request,
    next: Next,
) -> laravel::Result<Response> {
    Throttle::per_hour(limits.new_squads)
        .bucket("new-squads")
        .handle(request, next)
        .await
}

/// Every other form: characters, tags, joining, settings.
#[middleware]
pub async fn throttle_changes(
    limits: Section<Limits>,
    request: Request,
    next: Next,
) -> laravel::Result<Response> {
    Throttle::per_minute(limits.changes)
        .bucket("changes")
        .handle(request, next)
        .await
}

/// Opening the page of a guild nobody opened before. The others don't count.
#[middleware]
pub async fn throttle_new_guilds(
    Params((region, slug)): Params<(Text<Region>, Text<Slug>)>,
    limits: Section<Limits>,
    request: Request,
    next: Next,
) -> laravel::Result<Response> {
    if Guild::opened(region.0, slug.0).await?.is_some() {
        return Ok(next.run(request).await);
    }

    Throttle::per_hour(limits.new_guilds)
        .bucket("new-guilds")
        .handle(request, next)
        .await
}
