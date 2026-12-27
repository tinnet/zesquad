use laravel::config::Section;
use laravel::http::{Next, Redirect, Request, Response, middleware};
use laravel::prelude::*;

use crate::config::services::BattleNet;
use crate::links;
use crate::models::User;

/// Sends someone who isn't logged in to log in with Battle.net, and back here after; a 404 when
/// logging in is off, since then nobody has an account.
#[middleware]
pub async fn require_login(
    battlenet: Section<BattleNet>,
    request: Request,
    next: Next,
) -> laravel::Result<Response> {
    laravel::abort_if(!battlenet.has_login(), 404)?;
    if request.user::<User>().await?.is_some() {
        return Ok(next.run(request).await);
    }

    Ok(Redirect::to(links::login(request.path())).into_response())
}
