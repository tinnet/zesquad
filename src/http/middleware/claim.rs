use laravel::auth::Auth;
use laravel::http::{Next, StatusCode, middleware};
use laravel::prelude::*;

use crate::models::{Squad, User};

/// A squad from before accounts goes to the first person logged in to open it. The handler gets
/// the squad as it's found here, so once one was claimed the browser sends its request again: an
/// open squad's rights are gone, whoever it went to.
#[middleware]
pub async fn claim_open_squad(
    auth: Auth<User>,
    request: Request,
    next: Next,
) -> laravel::Result<Response> {
    if let Some(user) = auth.user().await? {
        let squad = request.model::<Squad>("squad").await?;
        if squad.is_open() {
            if squad.claim(&user).await? {
                tracing::info!(user = user.id, squad = squad.id, "claimed a squad");
            }

            let again = Redirect::to(request.uri().to_string());
            return Ok(again.status(StatusCode::TEMPORARY_REDIRECT).into_response());
        }
    }

    Ok(next.run(request).await)
}
