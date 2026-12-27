use laravel::http::{HeaderValue, Next, Request, Response, middleware};

/// Says for older browsers, and for any over plain HTTP, what `Sec-Fetch-Site` says for the rest:
/// that a form was sent from a page of ours. They all name that page's site in `Origin`, and no
/// other site can. So forms need no token, and reading a page starts no session to keep one in.
#[middleware]
pub async fn recognise_own_forms(mut request: Request, next: Next) -> laravel::Result<Response> {
    let is_unsaid = request.header("sec-fetch-site").is_none();
    if is_unsaid && request.header("origin") == Some(request.origin().as_ref()) {
        let headers = request.headers_mut();
        headers.insert("sec-fetch-site", HeaderValue::from_static("same-origin"));
    }

    Ok(next.run(request).await)
}
