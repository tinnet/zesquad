//! Logging in with the shared password.

use laravel::prelude::*;
use laravel::session::Session;
use laravel::task;
use laravel::validation::InvalidInput;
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
#[validate(anyone)]
pub struct GivePassword {
    #[serde(default)]
    password: String,
    next: Option<String>,
}

/// Without the header's links: nothing else is open yet.
pub async fn create(
    Query(query): Query<LoginQuery>,
    password: Inject<SitePassword>,
    request: Request,
) -> Response {
    let next = safe_next(query.next.as_deref());
    if !password.is_set() {
        return Redirect::to(next).into_response();
    }
    let page = Page::bare(&request, links::to(route!(create, next = next)));

    view("login", data! { page, next }).into_response()
}

pub async fn store(
    password: Inject<SitePassword>,
    session: Session,
    Valid(form): Valid<GivePassword>,
) -> laravel::Result<Redirect> {
    let next = safe_next(form.next.as_deref());

    if password.is_set() {
        if !password.matches(&form.password) {
            task::sleep(WRONG_PASSWORD_DELAY_MS.milliseconds()).await;
            let wrong = InvalidInput::new().with("password", "That's not the password.");

            return Ok(redirect!(create, next = next).with_errors(wrong));
        }
        password.admit(&session)?;
    }

    Ok(Redirect::to(next))
}
