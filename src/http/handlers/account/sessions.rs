//! The browsers you're logged in on.

use laravel::auth::{Auth, Authenticated};
use laravel::prelude::*;

use crate::http::handlers::home;
use crate::models::User;

/// Logs you out everywhere.
pub async fn destroy(user: Authenticated<User>, auth: Auth<User>) -> laravel::Result<Redirect> {
    user.end_sessions().await?;
    auth.logout_current_device().await?;

    Ok(redirect!(home::index))
}
