//! Slowing down repeated logins and changes, per person. How often is in `config/limits.rs`.

use laravel::config::Section;
use laravel::http::middleware::Throttle;
use laravel::http::{Next, Request, Response, middleware};

use crate::config::limits::Limits;
use crate::models::{Guild, GuildKey};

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
    limits: Section<Limits>,
    request: Request,
    next: Next,
) -> laravel::Result<Response> {
    if !is_new_guild(&request).await? {
        return Ok(next.run(request).await);
    }

    Throttle::per_hour(limits.new_guilds)
        .bucket("new-guilds")
        .handle(request, next)
        .await
}

async fn is_new_guild(request: &Request) -> laravel::Result<bool> {
    let key = request.route("region").zip(request.route("slug"));
    let key = key
        .and_then(|(region, slug)| GuildKey::try_from((region.to_owned(), slug.to_owned())).ok());

    match key {
        Some(key) => Ok(Guild::find(&key).await?.is_none()),
        None => Ok(false),
    }
}
