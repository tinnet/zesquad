use laravel::auth::Auth;
use laravel::http::{Next, Request, Response, middleware};
use laravel::routing::Params;
use serde::Deserialize;
use zesquad_core::access::Visibility;

use crate::models::{Squad, User};

#[derive(Deserialize)]
pub struct SquadParam {
    squad: String,
}

/// A squad from before accounts goes to the first person logged in to open it. This runs before
/// the handler loads the squad, so if someone else got there first it isn't open there any more
/// either. `request.model` would keep this copy for the handler, and an open squad's rights with
/// it, so the squad is looked up without it.
#[middleware]
pub async fn claim_open_squad(
    auth: Auth<User>,
    Params(SquadParam { squad }): Params<SquadParam>,
    request: Request,
    next: Next,
) -> laravel::Result<Response> {
    if let Some(user) = auth.user().await? {
        let is_open = Squad::find(&squad)
            .await?
            .is_some_and(|squad| *squad.visibility == Visibility::Open);
        if is_open && Squad::claim(&squad, &user).await? {
            tracing::info!(user = user.id, squad, "claimed a squad");
        }
    }

    Ok(next.run(request).await)
}
