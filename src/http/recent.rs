//! The squads a browser opened lately, kept in its `zesquad_recent` cookie.

use laravel::cookie::Cookie;
use laravel::prelude::*;
use zesquad_core::access::{Action, allows};
use zesquad_core::recent::Recent;

use crate::models::{Squad, User};

pub const COOKIE: &str = "zesquad_recent";

pub fn opened(request: &Request) -> Recent {
    request
        .cookie(COOKIE)
        .map_or_else(Recent::default, |cookie| Recent::parse(&cookie))
}

/// Writes `recent` back to the browser; an empty list clears the cookie.
pub fn remember(request: &Request, response: Response, recent: &Recent) -> Response {
    if recent.is_empty() {
        response.without_cookie(COOKIE)
    } else {
        response.with_cookie(
            Cookie::new(COOKIE, recent.to_cookie())
                .max_age(365.days())
                .secure(request.is_secure()),
        )
    }
}

/// The squads a browser opened that you aren't in but can still see, the latest first, with how
/// many characters each has.
pub struct RecentSquads {
    pub squads: Vec<Squad>,
    /// What to write back when some of them are gone.
    changed: Option<Recent>,
}

impl RecentSquads {
    pub async fn of(request: &Request, user: Option<&User>) -> laravel::Result<Self> {
        let mut recent = opened(request);
        if recent.is_empty() {
            return Ok(Self {
                squads: Vec::new(),
                changed: None,
            });
        }

        let mut squads = Squad::query()
            .filter(Squad::id.is_in(recent.ids()))
            .in_order_of(Squad::id, recent.ids())
            .with_count(Squad::characters);
        if let Some(user) = user {
            squads = squads.with_count_where(Squad::members, User::id.eq(user.id));
        }
        let mut squads = squads.get().await?;
        let gone = squads.len() < recent.ids().len();
        recent.retain(|id| squads.iter().any(|s| s.id == id));
        squads.retain(|s| {
            let is_mine = user.is_some() && s.members.count() > 0;

            !is_mine && allows(*s.visibility, None, Action::View)
        });

        Ok(Self {
            squads,
            changed: gone.then_some(recent),
        })
    }

    pub fn remember(&self, request: &Request, response: Response) -> Response {
        match &self.changed {
            Some(recent) => remember(request, response, recent),
            None => response,
        }
    }
}
