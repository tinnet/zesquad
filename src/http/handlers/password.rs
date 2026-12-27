//! Logging in with the shared password.

use laravel::http::StatusCode;
use laravel::prelude::*;
use laravel::session::Session;
use laravel::task;
use laravel::view::View;
use zesquad_core::redirect::safe_next;

use crate::http::middleware::Page;
use crate::links;
use crate::services::site_password::SitePassword;

/// Slows down guessing; one wrong password costs the guesser this long.
const WRONG_PASSWORD_DELAY_MS: i64 = 750;

#[laravel::query]
pub struct LoginQuery {
    next: Option<String>,
}

#[laravel::input]
pub struct GivePassword {
    password: Option<String>,
    next: Option<String>,
}

pub async fn create(
    Query(query): Query<LoginQuery>,
    password: Inject<SitePassword>,
    request: Request,
) -> laravel::Result<Response> {
    let next = safe_next(query.next.as_deref());
    if !password.is_set() {
        return Ok(Redirect::to(next).into_response());
    }

    Ok(page(&request, next, false).into_response())
}

pub async fn store(
    password: Inject<SitePassword>,
    session: Session,
    request: Request,
) -> laravel::Result<Response> {
    let input: GivePassword = request.parse()?;
    let next = safe_next(input.next.as_deref());

    if password.is_set() {
        if !password.matches(input.password.as_deref().unwrap_or_default()) {
            task::sleep(WRONG_PASSWORD_DELAY_MS.milliseconds()).await;

            return Ok((StatusCode::UNAUTHORIZED, page(&request, next, true)).into_response());
        }
        password.admit(&session)?;
    }

    Ok(Redirect::to(next).into_response())
}

/// Without the header's links: nothing else is open yet.
fn page(request: &Request, next: &str, wrong: bool) -> View {
    let page = Page::bare(request, links::password(next));

    view("login", data! { page, next, wrong })
}
