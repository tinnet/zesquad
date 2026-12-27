//! Logging in with Battle.net.

use laravel::auth::Auth;
use laravel::auth::social::{self, Provider};
use laravel::http::StatusCode;
use laravel::model::create;
use laravel::prelude::*;
use laravel::session::Session;
use zesquad_core::redirect::safe_next;

use super::{home, password};
use crate::models::User;
use crate::services::site_password::SitePassword;

/// The session's key for the page to come back to.
const NEXT: &str = "login.next";

fn battlenet() -> Provider {
    Provider::new("battlenet")
}

#[laravel::query]
pub struct Start {
    /// The page to come back to, when a link here names one.
    next: Option<String>,
}

/// Sends you to Battle.net's login, remembering where to come back to.
#[laravel::auth::page(login)]
pub async fn create(Query(start): Query<Start>, session: Session) -> laravel::Result<Redirect> {
    match start.next {
        Some(next) => session.put(NEXT, safe_next(Some(&next))),
        None => session.forget(NEXT),
    }

    social::redirect(battlenet())
}

/// Where Battle.net sends you back: on to the page whose link you logged in with, or that asked
/// for it.
pub async fn store(auth: Auth<User>, session: Session) -> laravel::Result<Response> {
    let profile = match social::user(battlenet()).await {
        Ok(profile) => profile,
        Err(error) => return refused(error),
    };
    let user = remember(&profile).await?;
    auth.login(&user).await?;

    Ok(match session.pull::<String>(NEXT) {
        Some(next) => Redirect::to(next),
        None => Redirect::intended(home::index, ()),
    }
    .into_response())
}

/// Logs out of everything: the Battle.net account and the shared password.
pub async fn destroy(
    auth: Auth<User>,
    password: Inject<SitePassword>,
) -> laravel::Result<Redirect> {
    auth.logout_current_device().await?;

    Ok(if password.is_set() {
        redirect!(password::create)
    } else {
        redirect!(home::index)
    })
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

    User::update_or_create(
        User::bnet_id.eq(&profile.id),
        create!(User {
            battletag,
            last_login_at: laravel::now(),
            ..
        }),
    )
    .await
}
