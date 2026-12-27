//! The front page: what the site has, and links to it.

use laravel::auth::Auth;
use laravel::prelude::*;

use crate::http::presenters::Roster;
use crate::http::recent::RecentSquads;
use crate::models::{Squad, User};

pub async fn index(auth: Auth<User>, request: Request) -> laravel::Result<Response> {
    let user = auth.user().await?;
    let mine = match &user {
        Some(user) => Squad::of_member(user).await?,
        None => Vec::new(),
    };
    let recent = RecentSquads::of(&request, &mine).await?;
    let page = view(
        "index",
        data! {
            your_squads => mine.len() + recent.squads.len(),
            roster => Roster::example(),
        },
    );

    Ok(recent.remember(&request, page.into_response()))
}
