use laravel::config::Section;
use laravel::http::{Method, Next, Request, Response, middleware};
use laravel::view;
use serde::Serialize;
use zesquad_core::redirect::safe_next;
use zesquad_core::theme::{self, Theme};

use crate::config::services::BattleNet;
use crate::config::site::Site;
use crate::links;
use crate::models::User;

/// What the layout needs from every request: who's logged in, how to log in or out, and where
/// this page is.
#[derive(Clone, Serialize)]
// Each is a question the layout asks.
#[allow(clippy::struct_excessive_bools)]
pub struct Page {
    pub user: Option<User>,
    /// Logging in with Battle.net is on.
    pub login: bool,
    /// Where to log in, coming back to this page after.
    pub login_link: String,
    /// A shared password is set (log out of it).
    pub password: bool,
    /// This page, to come back to after picking a theme.
    pub here: String,
    /// The colour theme this browser picked, or `auto`.
    pub theme: &'static str,
    /// Forms work: there's a session. Not on error pages of requests that never got to one,
    /// such as a POST to nowhere.
    pub forms: bool,
    /// There's a session, which may hold what a form did.
    pub session: bool,
    /// The `scheme://host` the browser used, for full links; `None` when it looks wrong.
    pub origin: Option<String>,
}

/// What pages get that are shown without [`share_page`]: some error pages.
impl Default for Page {
    fn default() -> Self {
        Self {
            user: None,
            login: false,
            login_link: links::login("/"),
            password: false,
            here: "/".to_owned(),
            theme: Theme::Auto.as_str(),
            forms: false,
            session: false,
            origin: None,
        }
    }
}

impl Page {
    /// Only what doesn't tell who's asking.
    pub fn bare(request: &Request, here: String) -> Self {
        let theme = request.cookie(theme::COOKIE);

        Self {
            login_link: links::login(&here),
            here,
            theme: theme.map_or(Theme::Auto, |t| Theme::parse(&t)).as_str(),
            forms: true,
            session: request.session().is_ok(),
            origin: origin(request),
            ..Self::default()
        }
    }
}

/// Shares a [`Page`] with every view as `page`.
#[middleware]
pub async fn share_page(
    battlenet: Section<BattleNet>,
    site: Section<Site>,
    request: Request,
    next: Next,
) -> laravel::Result<Response> {
    view::share(
        "page",
        Page {
            user: if battlenet.has_login() {
                request.user().await?
            } else {
                None
            },
            login: battlenet.has_login(),
            password: site.password().is_some(),
            ..Page::bare(&request, here(&request))
        },
    );

    Ok(next.run(request).await)
}

fn here(request: &Request) -> String {
    let uri = request.uri();
    let here = if request.method() == Method::GET {
        uri.path_and_query().map_or("/", |p| p.as_str())
    } else {
        uri.path()
    };

    safe_next(Some(here)).to_owned()
}

fn origin(request: &Request) -> Option<String> {
    let origin = request.origin();
    let (scheme, host) = origin.split_once("://")?;

    zesquad_core::link::origin(scheme == "https", host)
}
