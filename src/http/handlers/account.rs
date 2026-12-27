//! Your own account.

use laravel::auth::{Auth, Authenticated};
use laravel::prelude::*;
use laravel::view::View;

use crate::http::presenters::ago;
use crate::models::{UnixTime, User};

/// What's kept about you, and what happens to your squads if you go.
pub async fn show(user: Authenticated<User>) -> laravel::Result<View> {
    Ok(view(
        "account",
        data! { joined => ago(UnixTime::now().0 - user.created_at.0), owned => user.inheritances().await? },
    ))
}

pub async fn destroy(user: Authenticated<User>, auth: Auth<User>) -> laravel::Result<Redirect> {
    user.leave().await?;
    auth.logout_current_device().await?;
    tracing::info!(user = user.id, "account deleted");

    Ok(Redirect::to("/"))
}
