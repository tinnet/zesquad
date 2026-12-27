use std::future::ready;

use laravel::auth::{Authenticate, RequestGuard};
use laravel::container::singleton;
use laravel::cookie::EncryptCookies;
use laravel::http::{MiddlewareGroup, Next, Request, Response, middleware};
use laravel::session::StartSession;
use zesquad_core::theme;

use super::{require_password, share_page};
use crate::http::handlers::auctions::HOUSE_COOKIE;
use crate::http::recent;
use crate::models::User;

/// Encrypts cookies, but for a few: scripts read and write the first two; the others are no
/// secret, and browsers already have them.
pub fn plain_cookies() -> EncryptCookies {
    EncryptCookies::except([theme::COOKIE, "zesquad_tz", recent::COOKIE, HOUSE_COOKIE])
}

/// What pages run that people only read. They don't start a session, only go on with one: the
/// `web` group would write one to the database for every link preview and crawler.
pub fn visitors() -> MiddlewareGroup {
    MiddlewareGroup::new()
        .with(plain_cookies())
        .with(resume_session)
        .with(require_password)
        .with(share_page)
}

/// Goes on with a visitor's session, and starts none for those without one, whose forms pass by
/// the browser's word on where they come from (`Sec-Fetch-Site`). Old browsers don't give it, nor
/// does any over plain HTTP: their forms need a token, so they get a session after all. Link
/// previews, crawlers and scripts don't give it either, but send no forms and would leave a
/// session behind with each visit. What tells them apart is `Accept-Language`: browsers always
/// send it, bots hardly ever.
#[middleware]
pub async fn resume_session(request: Request, next: Next) -> laravel::Result<Response> {
    let has_session = request.cookie(&laravel::config().session.cookie).is_some();
    let is_browser = request.header("accept-language").is_some();
    let needs_token = is_browser && request.header("sec-fetch-site").is_none();

    if has_session || needs_token {
        return StartSession.handle(request, next).await;
    }

    Authenticate::via::<Nobody>()
        .optional()
        .handle(request, next)
        .await
}

/// Who's logged in without a session.
#[singleton]
pub struct Nobody;

impl RequestGuard for Nobody {
    type User = User;

    fn user(&self, _: &mut Request) -> impl Future<Output = laravel::Result<Option<User>>> {
        ready(Ok(None))
    }
}
