//! The front page: what the site has, and links to it.

use std::sync::OnceLock;

use laravel::auth::Auth;
use laravel::prelude::*;
use laravel::view::Html;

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
        },
    )
    .with_html("example", example()?);

    Ok(recent.remember(&request, page.into_response()))
}

/// The made-up squad, the same for everyone: rendered once, as it's most of the page's work.
fn example() -> laravel::Result<Html> {
    static EXAMPLE: OnceLock<Html> = OnceLock::new();

    if let Some(example) = EXAMPLE.get() {
        return Ok(example.clone());
    }
    let example = view("example", data! { roster => Roster::example() }).render()?;

    Ok(EXAMPLE.get_or_init(|| example).clone())
}
