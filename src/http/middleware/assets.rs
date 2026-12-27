use laravel::http::{Next, Request, Response, middleware};

use crate::version;

/// Lets browsers and proxies keep the files in `public/` for good when their link names this
/// build, as pages' links do: the next build's links are others. Not in debug builds, where
/// the files change under the same link.
#[middleware]
pub async fn cache_assets(request: Request, next: Next) -> laravel::Result<Response> {
    let path = request.path();
    let is_asset = path.starts_with("/css/") || path.starts_with("/js/") || path == "/favicon.svg";
    let names_build = request.uri().query() == Some(&format!("v={}", version::asset_tag()));
    let response = next.run(request).await;

    if !cfg!(debug_assertions) && is_asset && names_build && response.status() == 200 {
        return Ok(response.with_header("cache-control", "public, max-age=31536000, immutable"));
    }

    Ok(response)
}
