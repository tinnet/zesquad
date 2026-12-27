use laravel::http::{HeaderMap, HeaderValue, Next, Request, Response, middleware};

/// With an https `APP_URL`, a request that came over HTTP came through a proxy that ends TLS, so
/// it's treated as the HTTPS request its sender made. Unless a trusted proxy said how it was sent
/// (from any other, the framework has removed the header).
///
/// The framework takes the scheme of its redirects, and of the pages it leads back to, from the
/// request as it arrived, before any middleware. So `Referer` is put in those terms on the way in,
/// and where to go next is put right on the way out.
#[middleware]
pub async fn follow_app_url(mut request: Request, next: Next) -> laravel::Result<Response> {
    let is_known = request.is_secure() || request.header("x-forwarded-proto").is_some();
    if is_known || !laravel::config().app.url.starts_with("https://") {
        return Ok(next.run(request).await);
    }

    let arrived = request.origin();
    let sent = arrived.replacen("http", "https", 1);
    let headers = request.headers_mut();
    headers.insert("x-forwarded-proto", HeaderValue::from_static("https"));
    swap_origin(headers, "referer", &sent, &arrived);

    let mut response = next.run(request).await;
    for header in ["location", "hx-redirect"] {
        swap_origin(response.headers_mut(), header, &arrived, &sent);
    }

    Ok(response)
}

/// Replaces the origin of the URL in `header`, if it's `from`.
fn swap_origin(headers: &mut HeaderMap, header: &'static str, from: &str, to: &str) {
    let swapped = headers
        .get(header)
        .and_then(|url| url.to_str().ok()?.strip_prefix(from))
        .filter(|path| path.is_empty() || path.starts_with(['/', '?', '#']))
        .and_then(|path| HeaderValue::from_str(&format!("{to}{path}")).ok());

    if let Some(swapped) = swapped {
        headers.insert(header, swapped);
    }
}
