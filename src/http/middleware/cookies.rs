use laravel::http::{Next, Request, Response, middleware};

/// Leaves cookies off what anyone may keep, such as the link-preview cards: a cache in between
/// must not hand one visitor's session to the next, and wouldn't keep a response that sets one.
#[middleware]
pub async fn drop_cookies_when_public(request: Request, next: Next) -> laravel::Result<Response> {
    let mut response = next.run(request).await;
    let is_public = response
        .headers()
        .get("cache-control")
        .is_some_and(|value| value.as_bytes().starts_with(b"public"));

    if is_public {
        response.headers_mut().remove("set-cookie");
    }

    Ok(response)
}
