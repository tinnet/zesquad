//! Your own account.

pub mod sessions;

use laravel::auth::{Auth, Authenticated};
use laravel::prelude::*;
use laravel::view::View;

use super::home;
use crate::http::presenters::since;
use crate::models::User;

/// What's kept about you, and what happens to your squads if you go.
pub async fn show(user: Authenticated<User>) -> laravel::Result<View> {
    Ok(view(
        "account",
        data! { joined => since(user.created_at), owned => user.estate().await? },
    ))
}

pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    auth: Auth<User>,
) -> laravel::Result<Redirect> {
    let id = user.id;
    user.leave().await?;
    auth.logout_current_device().await?;
    tracing::info!(user = id, "account deleted");

    Ok(redirect!(home::index))
}
