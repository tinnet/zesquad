//! Logging in with Battle.net.

use laravel::auth::Auth;
use laravel::auth::social::{self, Provider};
use laravel::config::Section;
use laravel::http::StatusCode;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::session::Session;
use zesquad_core::redirect::safe_next;

use crate::config::services::BattleNet;
use crate::models::{UnixTime, User};
use crate::services::site_password::SitePassword;

fn battlenet() -> Provider {
    Provider::new("battlenet")
}

#[laravel::query]
pub struct Start {
    next: Option<String>,
}

/// Sends you to Battle.net's login, remembering where to come back to.
pub async fn create(
    Query(start): Query<Start>,
    config: Section<BattleNet>,
    session: Session,
) -> laravel::Result<Redirect> {
    laravel::abort_if(!config.has_login(), 404)?;
    session.put("login.next", safe_next(start.next.as_deref()));

    social::redirect(battlenet())
}

/// Where Battle.net sends you back.
pub async fn store(
    config: Section<BattleNet>,
    auth: Auth<User>,
    session: Session,
) -> laravel::Result<Response> {
    laravel::abort_if(!config.has_login(), 404)?;
    let profile = match social::user(battlenet()).await {
        Ok(profile) => profile,
        Err(error) => return refused(error),
    };
    let user = remember(&profile).await?;
    let next: Option<String> = session.pull("login.next");

    auth.login(&user).await?;

    Ok(Redirect::to(safe_next(next.as_deref())).into_response())
}

/// Logs out of everything: the Battle.net account and the shared password.
pub async fn destroy(
    auth: Auth<User>,
    password: Inject<SitePassword>,
) -> laravel::Result<Redirect> {
    auth.logout_current_device().await?;

    Ok(Redirect::to(if password.is_set() { "/login" } else { "/" }))
}

/// Why someone isn't logged in, in words that help.
fn refused(error: social::Error) -> laravel::Result<Response> {
    let (status, title, message) = match error {
        social::Error::Denied => (
            StatusCode::FORBIDDEN,
            "Not logged in",
            "Battle.net didn't log you in, so nothing was shared with zesquad.",
        ),
        social::Error::InvalidState => (
            StatusCode::BAD_REQUEST,
            "Login expired",
            "That login took too long or didn't start here. Log in again from any page.",
        ),
        social::Error::Provider(details) => {
            tracing::warn!(details, "logging in");
            (
                StatusCode::BAD_GATEWAY,
                "Couldn't log in",
                "Battle.net didn't answer as expected. Try again in a moment.",
            )
        }
        error => return Err(error.into()),
    };
    let page = view("errors.login", data! { title, message });

    Ok((status, page).into_response())
}

/// Stores who Battle.net says someone is: a new user, or a new BattleTag.
async fn remember(profile: &social::User) -> laravel::Result<User> {
    let battletag = profile.nickname.as_deref().unwrap_or_default();

    if let Some(mut user) = User::first_where(User::bnet_id.eq(&profile.id)).await? {
        update!(user {
            battletag: battletag,
            seen_at: UnixTime::now()
        })
        .await?;

        return Ok(user);
    }

    create!(User {
        bnet_id: &profile.id,
        battletag: battletag,
        created_at: UnixTime::now(),
        seen_at: UnixTime::now(),
    })
    .await
}
