//! A squad's settings, apart from its roster: name, tag colours, invite link, who can see it,
//! members, Discord, deleting it. Each part shows only to whoever may use it.

use laravel::auth::Auth;
use laravel::prelude::*;
use laravel::view::View;
use zesquad_core::access::{Role, Visibility};

use crate::http::presenters::{Outcome, Roster, RosterView, since};
use crate::links;
use crate::models::{Squad, User};
use crate::policies::{SquadAccess, SquadPolicy};

/// Why something on the page wasn't kept.
#[derive(Default)]
pub struct Problems {
    pub discord: Option<String>,
    pub colour: Option<String>,
}

pub async fn edit(auth: Auth<User>, squad: Squad) -> laravel::Result<View> {
    auth.authorize(SquadPolicy::open_settings, &squad).await?;

    page(&auth, squad, Problems::default()).await
}

pub async fn page(
    auth: &Auth<User>,
    mut squad: Squad,
    problems: Problems,
) -> laravel::Result<View> {
    let user = auth.user().await?;
    let access = SquadAccess::of(user.as_ref(), &squad).await?;
    let members: Vec<_> = if access.see_members {
        squad.people().await?
    } else {
        Vec::new()
    }
    .into_iter()
    .map(|m| {
        data! {
            user_id => m.id,
            battletag => m.battletag,
            owner => *m.join.role == Role::Owner,
            you => user.as_ref().is_some_and(|user| user.is(&m)),
            joined => since(m.join.created_at),
        }
    })
    .collect();
    let invite = squad
        .invite_token
        .as_ref()
        .filter(|_| access.see_members)
        .map(|token| links::join(token));
    let roster = if access.edit {
        squad.load_roster().await?;
        Some(Roster::of(&squad, true, RosterView::default(), Outcome::default()).await?)
    } else {
        None
    };
    let choices: Vec<_> = Visibility::CHOICES
        .into_iter()
        .map(|v| data! { id => v.as_str(), label => v.label() })
        .collect();

    Ok(view(
        "settings",
        data! {
            // Not all of it: that has the loaded characters.
            squad => data! { name => squad.name, visibility => squad.visibility },
            can => access,
            private => squad.is_private(),
            path => links::squad(&squad.id),
            members,
            invite,
            roster,
            choices,
            // The end of the webhook's id, to recognise it by; never the token.
            webhook_hint => squad.webhook().map(|hook| hook.hint()),
            discord_error => problems.discord,
            colour_error => problems.colour,
        },
    ))
}
