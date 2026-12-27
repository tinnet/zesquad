use laravel::config::Section;
use laravel::http::{Next, Request, Response, middleware};

use crate::config::services::BattleNet;

/// A 404 while logging in with Battle.net is off, since then nobody has an account.
#[middleware]
pub async fn need_accounts(
    battlenet: Section<BattleNet>,
    request: Request,
    next: Next,
) -> laravel::Result<Response> {
    laravel::abort_if(!battlenet.has_login(), 404)?;

    Ok(next.run(request).await)
}
