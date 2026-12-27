use laravel::http::{Method, Next, Redirect, Request, Response, StatusCode, middleware};
use laravel::prelude::*;
use zesquad_core::redirect::safe_next;

use crate::http::handlers::password;
use crate::links;
use crate::services::site_password::SitePassword;

/// Sends whoever hasn't given the shared password to its page, if there is one. On every route
/// but those that opt out.
#[middleware]
pub async fn require_password(
    password: Inject<SitePassword>,
    request: Request,
    next: Next,
) -> laravel::Result<Response> {
    if !password.is_set() || request.session().is_ok_and(|s| password.admits(s)) {
        return Ok(next.run(request).await);
    }

    let login = links::to(route!(password::create, next = return_to(&request)));
    if is_htmx(&request) {
        // htmx would swap a redirect's target into the page. It only acts on the header of
        // responses it processes, so 200 is the safe choice.
        return Ok(StatusCode::OK
            .with_header("hx-redirect", login)
            .into_response());
    }

    Ok(Redirect::to(login).into_response())
}

/// The page to come back to after logging in. A GET is the page itself. An htmx request is a
/// fragment or a form post, so it's the page htmx was on; any other form post can't be repeated
/// by a GET, so it's the page it came from, or `/`.
fn return_to(request: &Request) -> String {
    if request.method() == Method::GET && !is_htmx(request) {
        return request
            .uri()
            .path_and_query()
            .map_or("/", |page| page.as_str())
            .to_owned();
    }

    let page = request
        .header("hx-current-url")
        .or_else(|| request.header("referer"))
        .and_then(path);

    safe_next(page).to_owned()
}

/// A full URL's path and query.
fn path(url: &str) -> Option<&str> {
    let (_, rest) = url.split_once("://")?;
    let path = &rest[rest.find('/')?..];

    path.split('#').next()
}

fn is_htmx(request: &Request) -> bool {
    request.header("hx-request").is_some()
}
