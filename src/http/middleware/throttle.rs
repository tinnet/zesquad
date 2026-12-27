use laravel::config::Section;
use laravel::http::{Next, Request, Response, middleware};
use laravel::routing::Params;
use zesquad_core::Region;
use zesquad_core::guild::Slug;

use crate::config::limits::Limits;
use crate::models::{Guild, Text};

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

    limits.throttle_new_guilds().handle(request, next).await
}
