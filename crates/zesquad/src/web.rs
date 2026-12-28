//! Pages and form handlers. Every form works as a plain POST with a redirect; with htmx the
//! squad page swaps just the roster instead of reloading.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Arc;

use askama::Template;
use askama_web::WebTemplate;
use axum::extract::{Form, FromRequestParts, Path, Query, RawPathParams, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::Next;
use axum::response::{AppendHeaders, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use futures_util::{StreamExt as _, TryStreamExt as _};
use serde::Deserialize;
use sqlx::SqlitePool;
use tokio::sync::Notify;
use zesquad_core::access::{self, Action, Role, Visibility};
use zesquad_core::armory::Profile;
use zesquad_core::auctions::{self, Money};
use zesquad_core::candles;
use zesquad_core::card;
use zesquad_core::crafting;
use zesquad_core::discord::Webhook;
use zesquad_core::guild::{self, Level as GuildLevel, Slug, Sort as GuildSort};
use zesquad_core::items;
use zesquad_core::market;
use zesquad_core::paging;
use zesquad_core::pricing;
use zesquad_core::recent::Recent;
use zesquad_core::refresh::Status;
use zesquad_core::roster::{self as order, Sort};
use zesquad_core::sales;
use zesquad_core::sparkline::{Sparkline, sparkline};
use zesquad_core::tags::{self, CharacterTag, Colour, TagGroup};
use zesquad_core::theme::{self, Theme};
use zesquad_core::time_of_day::{self, Zone};
use zesquad_core::{
    CharacterName, MAX_TAG, Region, SquadName, Tag, TextError, parse_tags, split_tags,
};

use crate::db;
use crate::ranking::{self, Ranked};
use crate::version;

mod auction_pages;

#[derive(Clone)]
pub struct AppState {
    pub db: SqlitePool,
    pub wake: Arc<Notify>,
    /// The region the new-squad form starts on.
    pub default_region: Region,
    pub armory_enabled: bool,
    /// The auction sync runs.
    pub auctions_enabled: bool,
    pub armory_cache: Arc<db::ArmoryCache>,
    pub guild_cache: Arc<db::GuildCache>,
    /// Set when a password protects the app.
    pub auth: Option<Arc<crate::auth::Auth>>,
    /// Set when people can log in with Battle.net.
    pub login: Option<Arc<crate::login::Login>>,
    /// Posts squads' news to their Discord channels.
    pub discord: Arc<crate::discord::Discord>,
    /// Slows down repeated logins and changes.
    pub limiter: Arc<crate::limits::Limiter>,
    /// Draws and keeps link-preview cards.
    pub cards: Arc<crate::cards::Cards>,
}

/// The open routes (health check, version, static files, logging in and out) and, behind the
/// password when one is set, everything else, including unknown paths.
pub fn router(state: AppState) -> Router {
    let open = Router::new()
        .route("/healthz", get(healthz))
        .route(
            "/version",
            get(|| async { Json(serde_json::json!({ "version": version::short() })) }),
        )
        .route("/static/{version}/{*path}", get(crate::assets::serve))
        .route("/login", get(login_page).post(login))
        // Logging out needs no session: it only clears the cookie.
        .route("/logout", post(logout))
        // Nor does picking a theme, which the login page offers too.
        .route("/theme", post(set_theme));
    let protected = Router::new()
        .route("/", get(index))
        .route("/auctions", get(auctions_page))
        .route("/auctions/cooldowns", get(auction_pages::cooldowns_page))
        .route("/auctions/waylaid", get(auction_pages::waylaid_page))
        .route("/auctions/processing", get(auction_pages::processing_page))
        .route("/auctions/potions", get(auction_pages::potions_page))
        .route(
            "/auctions/materials/{material}",
            get(auction_pages::material_page),
        )
        .route("/auctions/items/{item}", get(item_page))
        .route("/auctions/items/{item}/card.png", get(item_card))
        .route("/card.png", get(site_card))
        .route("/g/{region}/{slug}", get(guild_page))
        .route("/g/{region}/{slug}/card.png", get(guild_card))
        .route("/auth/login", get(start_login))
        .route("/auth/callback", get(finish_login))
        .route("/account", get(account_page))
        .route("/account/sessions/delete", post(log_out_everywhere))
        .route("/account/delete", post(delete_account))
        .route("/privacy", get(privacy_page))
        .route("/squads", get(squads_page).post(create_squad))
        .route("/recent/{squad}/forget", post(forget_squad))
        .route("/s/{squad}", get(squad_page))
        .route("/s/{squad}/card.png", get(squad_card))
        .route("/s/{squad}/roster", get(roster_partial))
        .route("/s/{squad}/settings", get(settings_page))
        .route("/s/{squad}/name", post(rename))
        .route("/s/{squad}/discord", post(set_webhook))
        .route("/s/{squad}/discord/delete", post(remove_webhook))
        .route("/s/{squad}/invite/reset", post(reset_invite))
        .route("/s/{squad}/visibility", post(set_visibility))
        .route("/s/{squad}/members/{user}/delete", post(remove_member))
        .route("/s/{squad}/leave", post(leave))
        .route("/s/{squad}/delete", post(delete_squad))
        .route("/join/{token}", get(join_page).post(join))
        .route("/s/{squad}/characters", post(add_character))
        .route("/s/{squad}/characters/{id}/tags", post(add_tags))
        .route(
            "/s/{squad}/characters/{id}/tags/{tag}/delete",
            post(remove_tag),
        )
        .route("/s/{squad}/tags/{tag}/colour", post(set_colour))
        .route("/s/{squad}/characters/{id}/delete", post(remove_character))
        .route("/s/{squad}/characters/{id}/refresh", post(refresh))
        .route("/s/{squad}/characters/{id}/name", post(rename_character))
        .route("/s/{squad}/c/{page}", get(character_page))
        .route("/s/{squad}/c/{page}/looks/{look}", get(character_look))
        .route("/s/{squad}/c/{page}/card.png", get(character_card))
        .fallback(|| async { AppError::NotFound })
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::login::load,
        ))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::auth::require,
        ));
    open.merge(protected)
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::limits::limit,
        ))
        // Outside the limits, so what another site sends doesn't use up its visitor's changes.
        .layer(axum::middleware::from_fn(own_forms_only))
        // Outside everything that can refuse a request.
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            draw_errors,
        ))
        .with_state(state)
}

/// Middleware: refuses changes another website's page asked for. `SameSite=Lax` cookies already
/// stay out of such a form, but not of one from a neighbouring subdomain, and logging out,
/// forgetting a squad or picking a theme need no cookie for their answer to set one. Browsers
/// say where a request comes from in `Sec-Fetch-Site` (`none` is the person themselves); what
/// doesn't, like curl, an old browser or plain HTTP, passes.
async fn own_forms_only(request: Request, next: Next) -> Response {
    let ours = request
        .headers()
        .get("sec-fetch-site")
        .is_none_or(|site| site == "same-origin" || site == "none");
    if ours || request.method().is_safe() {
        next.run(request).await
    } else {
        AppError::OtherSite.into_response()
    }
}

/// A squad from the `{squad}` part of the path, and what the person asking may do with it.
pub struct SquadAccess {
    pub squad: db::Squad,
    /// Their role in it; `None` when logged out, not in it, or with accounts off.
    pub role: Option<Role>,
}

impl SquadAccess {
    #[must_use]
    pub fn allows(&self, action: Action) -> bool {
        access::allows(self.squad.visibility, self.role, action)
    }

    /// Loads the squad and applies the rule for `action`: a squad you can't see is a 404, the
    /// same as one that doesn't exist; one you can see but not change this way is a 403.
    async fn load(parts: &mut Parts, state: &AppState, action: Action) -> Result<Self> {
        let params = RawPathParams::from_request_parts(parts, state)
            .await
            .map_err(|_| AppError::NotFound)?;
        let id = params
            .iter()
            .find_map(|(name, value)| (name == "squad").then_some(value))
            .ok_or(AppError::NotFound)?;
        let mut squad = db::squad(&state.db, id).await?.ok_or(AppError::NotFound)?;
        let user = parts
            .extensions
            .get::<crate::login::CurrentUser>()
            .and_then(|u| u.0.as_ref());
        // A squad from before accounts goes to the first person logged in to open it. Read it
        // again either way: if someone else got there first, it isn't open any more, and the
        // old copy would still grant everyone an open squad's rights.
        if let (Some(_), Some(user), Visibility::Open) = (&state.login, user, squad.visibility) {
            if db::claim(&state.db, &squad.id, user.id).await? {
                // Not which squad: its id is the link to it.
                tracing::info!(user = user.id, "claimed a squad");
            }
            squad = db::squad(&state.db, id).await?.ok_or(AppError::NotFound)?;
        }
        // With accounts off nobody is anyone's member: open squads stay open to all, and
        // squads made while accounts were on keep their visibility, read-only, until they're
        // back. Turning logins off mustn't expose a private squad.
        let role = match (&state.login, user) {
            (Some(_), Some(user)) => db::role(&state.db, &squad.id, user.id).await?,
            _ => None,
        };
        let access = Self { squad, role };
        if !access.allows(Action::View) {
            return Err(AppError::NotFound);
        }
        if !access.allows(action) {
            return Err(AppError::Forbidden {
                htmx: Htmx::of(&parts.headers),
            });
        }
        Ok(access)
    }
}

/// Extractors for a squad route, one per thing it does; each loads the squad and refuses
/// anyone the rule (`zesquad_core::access`) doesn't allow. Every squad route takes one, so a
/// new route can't forget the check.
macro_rules! squad_extractor {
    ($(#[$doc:meta])* $name:ident, $action:expr) => {
        $(#[$doc])*
        pub struct $name(pub SquadAccess);

        impl FromRequestParts<AppState> for $name {
            type Rejection = AppError;

            async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self> {
                SquadAccess::load(parts, state, $action).await.map(Self)
            }
        }
    };
}

squad_extractor!(
    /// A squad you can see.
    CanView,
    Action::View
);
squad_extractor!(
    /// A squad whose roster you can change.
    CanEdit,
    Action::Edit
);
squad_extractor!(
    /// A squad you can rename and point at a Discord channel.
    CanConfigure,
    Action::Configure
);
squad_extractor!(
    /// A squad you're in, owner or member.
    CanSeeMembers,
    Action::SeeMembers
);
squad_extractor!(
    /// A squad you own.
    CanOwn,
    Action::Own
);

/// Whether htmx sent the request (it swaps part of the page rather than loading a new one).
pub struct Htmx(pub bool);

impl Htmx {
    #[must_use]
    pub fn of(headers: &HeaderMap) -> bool {
        headers.contains_key("hx-request")
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Htmx {
    type Rejection = std::convert::Infallible;

    fn from_request_parts(
        parts: &mut Parts,
        _: &S,
    ) -> impl Future<Output = std::result::Result<Self, Self::Rejection>> + Send {
        std::future::ready(Ok(Self(Self::of(&parts.headers))))
    }
}

/// What every page's header and links need from the request: who's logged in, how to log in
/// or out, and the `scheme://host` the request was sent to, as the browser sees it (through a
/// proxy too; `None` when the host doesn't look like one).
#[derive(Clone, Default)]
pub struct Nav {
    /// A shared password is set (log out of it).
    pub password: bool,
    /// Logging in with Battle.net is on.
    pub login: bool,
    pub user: Option<db::User>,
    /// This page, to come back to after logging in.
    pub here: String,
    /// The colour theme this browser picked.
    pub theme: Theme,
    origin: Option<String>,
}

impl Nav {
    fn of(state: &AppState, parts: &Parts) -> Self {
        let headers = &parts.headers;
        let host = ["x-forwarded-host", header::HOST.as_str()]
            .iter()
            .find_map(|name| headers.get(*name)?.to_str().ok());
        let https = !crate::auth::secure(headers).is_empty();
        let user = parts
            .extensions
            .get::<crate::login::CurrentUser>()
            .and_then(|u| u.0.clone());
        let here = if parts.method == axum::http::Method::GET {
            parts.uri.path_and_query().map_or("/", |p| p.as_str())
        } else {
            parts.uri.path()
        };
        Self {
            password: state.auth.is_some(),
            login: state.login.is_some(),
            user,
            here: zesquad_core::redirect::safe_next(Some(here)).to_owned(),
            theme: Self::theme_of(headers),
            origin: host.and_then(|host| zesquad_core::link::origin(https, host)),
        }
    }

    /// The theme the request's cookie asks for.
    fn theme_of(headers: &HeaderMap) -> Theme {
        crate::auth::cookie(headers, theme::COOKIE).map_or(Theme::Auto, Theme::parse)
    }

    /// For the shared-password page, which shows no account links: just the theme switch,
    /// coming back to `here`.
    fn bare(headers: &HeaderMap, here: String) -> Self {
        Self {
            here,
            theme: Self::theme_of(headers),
            ..Self::default()
        }
    }

    /// For an error page, whichever layer refused the request: maybe one outside the session's
    /// or the shared password's.
    async fn of_refused(state: &AppState, mut asked: Parts) -> Self {
        let headers = &asked.headers;
        // The login's own addresses aren't pages to come back to; the one it was for is.
        let here = if asked.uri.path().starts_with("/auth/") {
            crate::auth::cookie(headers, crate::login::LOGIN_COOKIE)
                .and_then(zesquad_core::account::read_login_cookie)
                .map_or_else(|| "/".to_owned(), |(_, next)| next)
        } else {
            crate::auth::return_to(&asked.method, &asked.uri, headers)
        };
        if state.auth.as_ref().is_some_and(|a| !a.has_session(headers)) {
            return Self::bare(headers, here);
        }
        let user = crate::login::user(state, headers).await;
        asked.extensions.insert(crate::login::CurrentUser(user));
        Self {
            here,
            ..Self::of(state, &asked)
        }
    }

    /// The full link to `path`; just the path without an origin.
    fn link(&self, path: &str) -> String {
        format!("{}{path}", self.origin.as_deref().unwrap_or_default())
    }

    /// The link-preview card at `path`, showing what `alt` says; `None` when this request's
    /// host looks wrong, as previews need the card's full URL.
    fn card(&self, path: &str, alt: impl Into<String>) -> Option<CardMeta> {
        Some(CardMeta {
            url: format!("{}{path}", self.origin.as_deref()?),
            alt: alt.into(),
        })
    }

    /// The site's own card, for pages without one of their own.
    #[must_use]
    pub fn site_card(&self) -> Option<CardMeta> {
        self.card(
            &format!("/card.png?v={}", urlencode(version::short())),
            "zesquad: squads and auction prices for WoW: Forever",
        )
    }

    /// Show a log-out button: logged in, or past the shared password.
    #[must_use]
    pub fn can_log_out(&self) -> bool {
        self.user.is_some() || self.password
    }

    /// Log in, then come back here.
    #[must_use]
    pub fn login_link(&self) -> String {
        login_link(&self.here)
    }
}

/// Log in with Battle.net, then go to `next`.
fn login_link(next: &str) -> String {
    format!("/auth/login?next={}", urlencode(next))
}

impl FromRequestParts<AppState> for Nav {
    type Rejection = std::convert::Infallible;

    fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> impl Future<Output = std::result::Result<Self, Self::Rejection>> + Send {
        std::future::ready(Ok(Self::of(state, parts)))
    }
}

/// Where an invite link points.
#[must_use]
pub fn join_path(token: &str) -> String {
    format!("/join/{token}")
}

/// A guild's page.
#[must_use]
pub fn guild_path(region: Region, slug: &Slug) -> String {
    format!("/g/{}/{}", region.as_str(), urlencode(slug.as_str()))
}

/// A character's page on Blizzard's Armory (see `docs/battlenet-api.md`).
#[must_use]
pub fn armory_url(region: Region, name: &str, surname: &str) -> String {
    format!(
        "https://worldofwarcraft.blizzard.com/{}/forever/{}/armory/character/{}",
        region.locale().replace('_', "-").to_lowercase(),
        region.as_str(),
        urlencode(&format!("{name}-{surname}").to_lowercase()),
    )
}

/// A squad's character's page.
#[must_use]
pub fn character_path(squad_id: &str, page_id: &str) -> String {
    format!("{}/c/{}", squad_path(squad_id), urlencode(page_id))
}

/// A squad's page; every form on it posts below this.
#[must_use]
pub fn squad_path(id: &str) -> String {
    format!("/s/{id}")
}

// ---- errors ----

pub enum AppError {
    NotFound,
    /// Not allowed to change this; `htmx` asked from a page that showed forms it shouldn't
    /// have (a session that ended, a membership that did), so it gets the page reloaded.
    Forbidden {
        htmx: bool,
    },
    /// A form on another website, sent here.
    OtherSite,
    /// Over a rate limit; try again in this many seconds.
    TooManyRequests {
        retry_after: u64,
    },
    Internal(anyhow::Error),
}

impl<E: Into<anyhow::Error>> From<E> for AppError {
    fn from(e: E) -> Self {
        Self::Internal(e.into())
    }
}

/// Travels in the answer's extensions until [`draw_errors`] fills in `nav`.
#[derive(Clone, Template, WebTemplate)]
#[template(path = "error.html")]
struct ErrorPage {
    nav: Nav,
    title: &'static str,
    message: String,
    /// Why someone who isn't logged in might want to; follows "Log in with Battle.net". Says
    /// the same whether or not there's something to see.
    login_hint: Option<&'static str>,
}

impl ErrorPage {
    /// A page for [`draw_errors`] to draw.
    fn new(title: &'static str, message: &str) -> Self {
        Self {
            nav: Nav::default(),
            title,
            message: message.to_owned(),
            login_hint: None,
        }
    }
}

/// Middleware: draws the page of a refused request, with the header, theme and login link the
/// person would get on any other page. An error is made where none of that is known.
async fn draw_errors(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let (parts, body) = request.into_parts();
    let asked = parts.clone();
    let mut response = next.run(Request::from_parts(parts, body)).await;
    let Some(mut page) = response.extensions_mut().remove::<ErrorPage>() else {
        return response;
    };
    page.nav = Nav::of_refused(&state, asked).await;
    let (mut head, _) = response.into_parts();
    // Some errors sit at addresses that caches keep by their ending, like a card's.
    let no_store = header::HeaderValue::from_static("no-store");
    head.headers.insert(header::CACHE_CONTROL, no_store);
    (head, page).into_response()
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let mut login_hint = None;
        let (status, title, message) = match self {
            Self::Forbidden { htmx: true } => {
                // htmx doesn't swap a 403, but it does follow HX-Refresh on a 200: the reload
                // shows the page as this person may see it.
                return (StatusCode::OK, [("hx-refresh", "true")]).into_response();
            }
            Self::Forbidden { htmx: false } => {
                login_hint = Some("if you're in it already.");
                (
                    StatusCode::FORBIDDEN,
                    "Only members can change this squad",
                    "Ask a member of the squad for its invite link, then log in and join.",
                )
            }
            Self::OtherSite => (
                StatusCode::FORBIDDEN,
                "Nothing changed",
                "A page on another website tried to change something here, so zesquad ignored it.",
            ),
            Self::TooManyRequests { retry_after } => {
                let message = format!(
                    "That was a lot in a short time. Wait {}, then try again.",
                    zesquad_core::limit::wait_text(retry_after)
                );
                return (
                    StatusCode::TOO_MANY_REQUESTS,
                    [(header::RETRY_AFTER, retry_after.to_string())],
                    Extension(ErrorPage::new("Slow down", &message)),
                )
                    .into_response();
            }
            Self::NotFound => {
                login_hint = Some("to see a private squad you're in.");
                (
                    StatusCode::NOT_FOUND,
                    "Not found",
                    "There's nothing here. If someone sent you a squad link, check it's complete.",
                )
            }
            Self::Internal(e) => {
                tracing::error!("request failed: {e:#}");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Something went wrong",
                    "That didn't work. Try again in a moment.",
                )
            }
        };
        let page = ErrorPage {
            login_hint,
            ..ErrorPage::new(title, message)
        };
        (status, Extension(page)).into_response()
    }
}

type Result<T> = std::result::Result<T, AppError>;

// ---- views ----

pub struct MemberView {
    pub id: i64,
    /// The id in its page's URL.
    pub page_id: String,
    pub name: String,
    pub surname: String,
    /// From the Armory first, then the typed ones.
    pub tags: Vec<Chip>,
    pub status: Status,
    pub profile: Arc<Profile>,
    /// The Armory answered at some point; still shown while a refresh is pending or failed, or
    /// when the Armory no longer finds the character.
    pub has_profile: bool,
    pub class_key: String,
    pub last_login: Option<String>,
    pub checked: Option<String>,
    /// The page of the character's guild, when it has one and lookups are on.
    pub guild_link: Option<String>,
    /// The character's page on Blizzard's Armory, while the Armory knows it.
    pub armory_link: Option<String>,
    /// Its automatic tags' keys, with what each says about it.
    pub groups: Vec<(String, TagGroup)>,
    /// Levels gained over the last week (see [`CHANGES_DAYS`]), when any.
    pub level_gain: Option<u64>,
}

impl MemberView {
    /// `region` is where the squad's characters are, for links to their guilds; `None` leaves
    /// guilds unlinked.
    fn new(m: db::Member, now: i64, colours: &Colours, region: Option<Region>) -> Self {
        let profile = m.armory.profile;
        let auto = tags::auto_tag_groups(&profile);
        let groups = auto
            .iter()
            .map(|(group, tag)| (tag.key().to_owned(), *group))
            .collect();
        let tags = tags::merge(auto.into_iter().map(|(_, tag)| tag).collect(), m.tags)
            .into_iter()
            .map(|tag| Chip {
                paint: colours.of(&tag.key),
                tag,
            })
            .collect();
        let guild_link = region
            .zip(profile.guild_slug.as_deref())
            .and_then(|(region, slug)| Some(guild_path(region, &Slug::parse(slug).ok()?)));
        let name = profile.name.clone().unwrap_or(m.name);
        let surname = profile.surname.clone().unwrap_or(m.surname);
        // Blizzard's page is an error for characters it doesn't know, so only once it answered.
        let armory_link = region
            .filter(|_| m.armory.answered && m.status != Status::NotFound)
            .map(|region| armory_url(region, &name, &surname));
        Self {
            guild_link,
            armory_link,
            has_profile: m.armory.answered,
            id: m.id,
            page_id: m.page_id,
            class_key: profile.class_key(),
            last_login: profile.last_login_ms.map(|ms| ago(now - ms / 1000)),
            checked: m.fetched_at.map(|t| ago(now - t)),
            name,
            surname,
            profile,
            tags,
            groups,
            level_gain: None,
            status: m.status,
        }
    }

    /// The ruleset when it's worth saying: not for the usual one.
    #[must_use]
    pub fn special_ruleset(&self) -> Option<&str> {
        self.profile
            .ruleset
            .as_deref()
            .filter(|r| !r.eq_ignore_ascii_case("normal"))
    }

    /// The tags people typed; the automatic ones are the line above them.
    #[must_use]
    pub fn typed_tags(&self) -> Vec<&Chip> {
        self.tags.iter().filter(|c| !c.tag.auto).collect()
    }

    /// The tag key of a word on the info line (class, race, faction), to filter by it: only
    /// when the character has that automatic tag.
    #[must_use]
    pub fn auto_key(&self, word: &str) -> Option<&str> {
        let tag = Tag::new(word).ok()??;
        self.groups
            .iter()
            .find(|(key, _)| key == tag.key())
            .map(|(key, _)| key.as_str())
    }

    /// Not resolved yet, or never will be: no Armory data to show.
    #[must_use]
    pub fn unresolved(&self) -> bool {
        !self.has_profile && self.status != Status::Found
    }

    /// Whether to offer another name for it: nothing was found under this one, or nothing is
    /// any more.
    #[must_use]
    pub fn renamable(&self) -> bool {
        self.unresolved() || self.status == Status::NotFound
    }

    /// When the Armory details shown were last confirmed; a 404 confirms nothing.
    #[must_use]
    pub fn updated(&self) -> Option<&str> {
        self.checked
            .as_deref()
            .filter(|_| self.has_profile && self.status != Status::NotFound)
    }

    /// What the roster sorts this character by; `added` is its place in the squad.
    fn sort_entry(&self, added: usize) -> order::Entry {
        let number = |n: Option<u64>| n.and_then(|n| i64::try_from(n).ok());
        order::Entry {
            added,
            name: format!("{} {}", self.name, self.surname).to_lowercase(),
            level: number(self.profile.level),
            last_played: self.profile.last_login_ms,
        }
    }

    /// Talents, tree by tree; empty without any.
    #[must_use]
    pub fn details_line(&self) -> String {
        self.profile
            .talents
            .iter()
            .map(|(tree, points)| format!("{tree} {points}"))
            .collect::<Vec<_>>()
            .join(" / ")
    }

    #[must_use]
    pub fn has_details(&self) -> bool {
        !(self.profile.gear.is_empty()
            && self.profile.professions.is_empty()
            && self.profile.pets.is_empty())
    }
}

/// A tag's colour, if it has one, and how a chip shows it.
pub struct Paint(Option<Colour>);

impl Paint {
    #[must_use]
    pub fn is_set(&self) -> bool {
        self.0.is_some()
    }

    /// Extra classes for the chip.
    #[must_use]
    pub fn class(&self) -> &'static str {
        if self.is_set() { " coloured" } else { "" }
    }

    /// CSS variables for the chip; empty without a colour.
    #[must_use]
    pub fn style(&self) -> String {
        self.0.as_ref().map_or_else(String::new, |c| {
            format!("--tag: {c}; --tag-text: {}", c.text())
        })
    }

    /// The colour input's value: grey for a tag without a colour.
    #[must_use]
    pub fn picker_value(&self) -> &str {
        self.0.as_ref().map_or("#888888", Colour::as_str)
    }
}

/// A tag as shown on a character, coloured.
pub struct Chip {
    pub tag: CharacterTag,
    pub paint: Paint,
}

/// A tag used in the squad, for the filter and the colour picker.
pub struct SquadTag {
    pub label: String,
    pub key: String,
    pub paint: Paint,
    /// Someone picked the colour (it isn't the default).
    pub picked: bool,
    /// What it says about a character, for automatic tags; `None` for typed ones.
    pub group: Option<TagGroup>,
}

/// The squad's picked tag colours, falling back to the defaults.
struct Colours(std::collections::HashMap<String, Colour>);

impl Colours {
    fn of(&self, key: &str) -> Paint {
        Paint(
            self.0
                .get(key)
                .cloned()
                .or_else(|| tags::default_colour(key)),
        )
    }
}

/// "3 hours ago": precise enough for "when was this character last played".
fn ago(secs: i64) -> String {
    let (n, unit) = match secs {
        ..60 => return "just now".to_owned(),
        60..3600 => (secs / 60, "minute"),
        3600..86_400 => (secs / 3600, "hour"),
        _ => (secs / 86_400, "day"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

/// How far back a roster row's "this week" changes look, in days.
pub const CHANGES_DAYS: i64 = 7;

/// The roster section: add form, tag filter and members. Its own template so htmx can swap it.
pub struct Roster {
    pub squad_id: String,
    pub members: Vec<MemberView>,
    /// Characters in the squad, before the tag filter.
    pub total: usize,
    pub tags: Vec<SquadTag>,
    /// Key of the tag being filtered on.
    pub filter: Option<String>,
    pub sort: Sort,
    /// "6 characters · 4 at level 60 · …", for the members shown.
    pub summary: String,
    pub armory_enabled: bool,
    /// Forms and links to change things are shown; the front page's example has none.
    pub editable: bool,
    /// Characters link to their pages; the front page's example has none.
    pub linked: bool,
    pub form: Outcome,
}

impl Roster {
    /// The squad's URL, which every form posts below.
    #[must_use]
    pub fn base(&self) -> String {
        squad_path(&self.squad_id)
    }

    /// A character's page, when characters are linked.
    #[must_use]
    pub fn character_link(&self, page_id: &str) -> Option<String> {
        self.linked.then(|| character_path(&self.squad_id, page_id))
    }

    /// While anything is waiting for its first fetch, the page polls for the result.
    #[must_use]
    pub fn polling(&self) -> bool {
        self.armory_enabled && self.members.iter().any(|m| m.status == Status::Pending)
    }

    /// `?tag=…&sort=…` for the current filter and sort, empty for neither.
    #[must_use]
    pub fn query(&self) -> String {
        view_query(self.filter.as_deref(), self.sort)
    }

    /// The squad page filtered on `key`, sorted as now.
    #[must_use]
    pub fn tag_link(&self, key: &str) -> String {
        format!("{}{}", self.base(), view_query(Some(key), self.sort))
    }

    /// The squad page without a filter, sorted as now.
    #[must_use]
    pub fn all_link(&self) -> String {
        format!("{}{}", self.base(), view_query(None, self.sort))
    }

    /// The squad page sorted by `sort`, filtered as now.
    #[must_use]
    pub fn sort_link(&self, sort: Sort) -> String {
        format!(
            "{}{}",
            self.base(),
            view_query(self.filter.as_deref(), sort)
        )
    }

    #[must_use]
    pub fn is_sort(&self, sort: Sort) -> bool {
        self.sort == sort
    }

    #[must_use]
    pub fn sort_value(&self) -> &'static str {
        self.sort.as_str()
    }

    #[must_use]
    pub fn filter_value(&self) -> &str {
        self.filter.as_deref().unwrap_or_default()
    }

    #[must_use]
    pub fn is_filter(&self, key: &str) -> bool {
        self.filter.as_deref() == Some(key)
    }

    /// The roster filtered by a word on a character's info line (class, race, faction), when
    /// characters are linked and the word is one of its automatic tags.
    #[must_use]
    pub fn word_link(&self, m: &MemberView, word: &str) -> Option<String> {
        self.linked
            .then(|| m.auto_key(word))
            .flatten()
            .map(|key| self.tag_link(key))
    }

    /// The tags people typed, for the filter's first row.
    #[must_use]
    pub fn typed_tags(&self) -> Vec<&SquadTag> {
        self.tags.iter().filter(|t| t.group.is_none()).collect()
    }

    /// The automatic tags, group by group, leaving out empty groups.
    #[must_use]
    pub fn auto_groups(&self) -> Vec<(&'static str, Vec<&SquadTag>)> {
        TagGroup::ALL
            .into_iter()
            .map(|group| {
                let tags: Vec<&SquadTag> = self
                    .tags
                    .iter()
                    .filter(|t| t.group == Some(group))
                    .collect();
                (group.label(), tags)
            })
            .filter(|(_, tags)| !tags.is_empty())
            .collect()
    }

    /// "class, race and faction": the automatic tags' groups, for the line that opens them.
    #[must_use]
    pub fn auto_groups_label(&self) -> String {
        let names: Vec<String> = self
            .auto_groups()
            .iter()
            .map(|(label, _)| label.to_lowercase())
            .collect();
        match names.split_last() {
            None => String::new(),
            Some((last, [])) => last.clone(),
            Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        }
    }

    /// What went wrong on character `id`'s row, if that's where it went wrong.
    #[must_use]
    pub fn row_error(&self, id: i64) -> Option<&RowError> {
        self.form.row_error.as_ref().filter(|e| e.id == id)
    }

    /// What went wrong with character `id`'s `field` form.
    #[must_use]
    pub fn field_error(&self, id: i64, field: &str) -> Option<&RowError> {
        self.row_error(id).filter(|e| e.field == field)
    }

    /// The filter is on an automatic tag, so its group is opened.
    #[must_use]
    pub fn filtering_by_auto(&self) -> bool {
        self.tags
            .iter()
            .any(|t| t.group.is_some() && self.is_filter(&t.key))
    }
}

/// The tag filter from a query or form as a tag key: lower case, `None` when empty.
fn tag_filter(filter: Option<String>) -> Option<String> {
    filter.filter(|t| !t.is_empty()).map(|t| t.to_lowercase())
}

/// `?tag=<key>&sort=<sort>` for a tag filter and a sort; each left out when not set (the
/// default sort), so plain links stay plain.
fn view_query(filter: Option<&str>, sort: Sort) -> String {
    let parts: Vec<String> = [
        filter.map(|t| format!("tag={}", urlencode(t))),
        (sort != Sort::default()).then(|| format!("sort={}", sort.as_str())),
    ]
    .into_iter()
    .flatten()
    .collect();
    if parts.is_empty() {
        String::new()
    } else {
        format!("?{}", parts.join("&"))
    }
}

/// Percent-encodes everything but unreserved characters, for tags in URLs: askama's
/// `urlencode_strict`, which the templates use as a filter.
#[must_use]
pub fn urlencode(s: &str) -> String {
    let Ok(encoded) = askama::filters::urlencode_strict(s);
    encoded.to_string()
}

/// The front page: what the site has, and links to it.
#[derive(Template, WebTemplate)]
#[template(path = "index.html")]
struct IndexPage {
    nav: Nav,
    /// How many squads you're in or opened lately, to say on the way to them.
    your_squads: usize,
    /// Example characters showing what a squad looks like.
    example: Roster,
}

#[derive(Template, WebTemplate)]
#[template(path = "squad.html")]
struct SquadPage {
    nav: Nav,
    access: SquadAccess,
    /// The page's full link, to copy; just the path when the request's host looks wrong.
    link: String,
    roster: Roster,
}

impl SquadPage {
    fn new(nav: Nav, access: SquadAccess, roster: Roster) -> Self {
        Self {
            link: nav.link(&squad_path(&access.squad.id)),
            nav,
            access,
            roster,
        }
    }

    /// Link previews may name the squad: not when it's private, in case one is ever made with
    /// a member's cookies.
    fn shows_name_in_previews(&self) -> bool {
        self.access.squad.visibility != Visibility::Private
    }

    /// The squad's link-preview card, where previews may name it.
    fn card(&self) -> Option<CardMeta> {
        if !self.shows_name_in_previews() {
            return None;
        }
        let squad = &self.access.squad;
        let card = squad_card_of(&squad.name, &self.roster);
        let path = squad_card_path(&squad.id, &digest(&card::squad(&card)));
        self.nav
            .card(&path, format!("{}: {}", squad.name, card.summary))
    }

    /// The squad's own link is worth sharing: anyone but members would get a 404 for a
    /// private one.
    fn shows_view_link(&self) -> bool {
        self.access.squad.visibility != Visibility::Private
    }

    /// Whether the settings page has anything for you.
    fn shows_settings(&self) -> bool {
        has_settings(&self.access)
    }

    /// One line about the squad for link previews: "6 characters in Europe on zesquad, …".
    fn summary(&self) -> String {
        let n = self.roster.total;
        format!(
            "{n} character{} in {} on zesquad, friend squads for WoW: Forever.",
            if n == 1 { "" } else { "s" },
            self.access.squad.region.name()
        )
    }
}

/// Whether there's anything on a squad's settings page for you: renaming and Discord, or the
/// invite link and members.
fn has_settings(access: &SquadAccess) -> bool {
    access.allows(Action::Configure) || access.allows(Action::SeeMembers)
}

/// A squad's settings, apart from its roster: name, tag colours, invite link, who can see it,
/// members, Discord, deleting it. Each part shows only to whoever may use it.
#[derive(Template, WebTemplate)]
#[template(path = "settings.html")]
struct SettingsPage {
    nav: Nav,
    access: SquadAccess,
    /// The invite link, for members to pass on.
    invite: Option<String>,
    /// Who's in the squad, for its members; empty for anyone else.
    members: Vec<MemberRow>,
    /// Why the Discord webhook someone pasted wasn't kept.
    discord_error: Option<String>,
    /// The squad's tags, for picking their colours; only for whoever may edit it.
    colours: Option<Roster>,
    /// Why the colour someone picked wasn't kept.
    colour_error: Option<String>,
}

impl SettingsPage {
    async fn new(state: &AppState, nav: Nav, access: SquadAccess) -> Result<Self> {
        let members = if access.allows(Action::SeeMembers) {
            let you = nav.user.as_ref().map(|u| u.id);
            let now = db::now();
            db::squad_members(&state.db, &access.squad.id)
                .await?
                .into_iter()
                .map(|m| MemberRow {
                    you: Some(m.user_id) == you,
                    owner: m.role == Role::Owner,
                    joined: ago(now - m.joined_at),
                    user_id: m.user_id,
                    battletag: m.battletag,
                })
                .collect()
        } else {
            Vec::new()
        };
        let invite = access
            .squad
            .invite_token
            .as_deref()
            .filter(|_| access.allows(Action::SeeMembers))
            .map(|token| nav.link(&join_path(token)));
        let colours = if access.allows(Action::Edit) {
            Some(build_roster(state, &access, None, Sort::default(), Outcome::default()).await?)
        } else {
            None
        };
        Ok(Self {
            invite,
            members,
            nav,
            access,
            discord_error: None,
            colours,
            colour_error: None,
        })
    }

    /// The squad's path, which the settings' forms post below.
    fn path(&self) -> String {
        squad_path(&self.access.squad.id)
    }

    /// The title may name the squad: not when it's private, like the squad page.
    fn shows_name(&self) -> bool {
        self.access.squad.visibility != Visibility::Private
    }

    /// The end of the squad's Discord webhook id, to recognise it by; never the token.
    fn webhook_hint(&self) -> Option<String> {
        self.access.squad.webhook().map(|hook| hook.hint())
    }
}

/// Where a squad's settings page is.
fn settings_path(id: &str) -> String {
    format!("{}/settings", squad_path(id))
}

/// Someone in the squad, as its members see them.
struct MemberRow {
    user_id: i64,
    battletag: String,
    owner: bool,
    /// It's the person looking.
    you: bool,
    /// "3 days ago".
    joined: String,
}

#[derive(Template, WebTemplate)]
#[template(path = "roster.html")]
struct RosterPartial {
    roster: Roster,
}

// ---- handlers ----

#[derive(Template, WebTemplate)]
#[template(path = "login.html")]
struct LoginPage {
    nav: Nav,
    next: String,
    wrong: bool,
}

#[derive(Deserialize)]
struct LoginQuery {
    next: Option<String>,
}

async fn login_page(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<LoginQuery>,
) -> Response {
    let next = zesquad_core::redirect::safe_next(q.next.as_deref()).to_owned();
    if state.auth.is_none() {
        return Redirect::to(&next).into_response();
    }
    LoginPage {
        nav: Nav::bare(&headers, login_path(&next)),
        next,
        wrong: false,
    }
    .into_response()
}

#[derive(Deserialize)]
struct LoginForm {
    password: String,
    next: Option<String>,
}

/// The shared-password page, coming back to `next` after.
fn login_path(next: &str) -> String {
    format!("/login?next={}", urlencode(next))
}

#[derive(Deserialize)]
struct ThemeForm {
    theme: String,
    next: Option<String>,
}

/// Remembers the theme picked in the header, then goes back to the page it was picked on. With
/// script, `theme.js` sets the cookie itself and this isn't asked.
async fn set_theme(headers: HeaderMap, Form(form): Form<ThemeForm>) -> Response {
    let next = zesquad_core::redirect::safe_next(form.next.as_deref()).to_owned();
    let picked = Theme::parse(&form.theme);
    let secure = crate::auth::secure(&headers);
    let cookie = if picked.is_fixed() {
        format!(
            "{}={}; Path=/; Max-Age=31536000; SameSite=Lax{secure}",
            theme::COOKIE,
            picked.as_str()
        )
    } else {
        format!(
            "{}=; Path=/; Max-Age=0; SameSite=Lax{secure}",
            theme::COOKIE
        )
    };
    ([(header::SET_COOKIE, cookie)], Redirect::to(&next)).into_response()
}

async fn login(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<LoginForm>,
) -> Response {
    let next = zesquad_core::redirect::safe_next(form.next.as_deref()).to_owned();
    let Some(auth) = &state.auth else {
        return Redirect::to(&next).into_response();
    };
    if auth.password_matches(&form.password) {
        let cookie = auth.session_cookie(&headers);
        return ([(header::SET_COOKIE, cookie)], Redirect::to(&next)).into_response();
    }
    crate::auth::wrong_password_delay().await;
    let page = LoginPage {
        nav: Nav::bare(&headers, login_path(&next)),
        next,
        wrong: true,
    };
    (StatusCode::UNAUTHORIZED, page).into_response()
}

/// Logs out of everything: the Battle.net session and the shared password. Back to the
/// password page when there is one, else the front page.
async fn logout(State(state): State<AppState>, headers: HeaderMap) -> Result<Response> {
    crate::login::end_session(&state, &headers).await?;
    let to = if state.auth.is_some() { "/login" } else { "/" };
    Ok((
        AppendHeaders([
            (header::SET_COOKIE, crate::auth::logout_cookie()),
            (header::SET_COOKIE, crate::login::logout_cookie()),
        ]),
        Redirect::to(to),
    )
        .into_response())
}

// ---- your account ----

#[derive(Template, WebTemplate)]
#[template(path = "account.html")]
struct AccountPage {
    nav: Nav,
    /// When you first logged in, as "3 days ago".
    joined: String,
    /// The squads you own, and who'd get each if you deleted your account.
    owned: Vec<db::Inheritance>,
}

#[derive(Template, WebTemplate)]
#[template(path = "privacy.html")]
struct PrivacyPage {
    nav: Nav,
}

async fn privacy_page(nav: Nav) -> PrivacyPage {
    PrivacyPage { nav }
}

/// Your account, or the login when you aren't logged in.
async fn account_page(State(state): State<AppState>, nav: Nav) -> Result<Response> {
    let Some(user) = &nav.user else {
        return Ok(login_first(&state, &nav.here));
    };
    let joined = ago(db::now() - db::user_created(&state.db, user.id).await?);
    let owned = db::inheritances(&state.db, user.id).await?;
    Ok(AccountPage { nav, joined, owned }.into_response())
}

/// Sends someone who isn't logged in to log in, and to the page `next` after; a 404 when logging
/// in is off, since then nobody has an account.
fn login_first(state: &AppState, next: &str) -> Response {
    if state.login.is_none() {
        return AppError::NotFound.into_response();
    }
    Redirect::to(&login_link(next)).into_response()
}

async fn log_out_everywhere(State(state): State<AppState>, nav: Nav) -> Result<Response> {
    let Some(user) = &nav.user else {
        return Ok(login_first(&state, "/account"));
    };
    db::delete_sessions(&state.db, user.id).await?;
    Ok((
        [(header::SET_COOKIE, crate::login::logout_cookie())],
        Redirect::to("/"),
    )
        .into_response())
}

async fn delete_account(State(state): State<AppState>, nav: Nav) -> Result<Response> {
    let Some(user) = &nav.user else {
        return Ok(login_first(&state, "/account"));
    };
    db::delete_user(&state.db, user.id).await?;
    tracing::info!(user = user.id, "account deleted");
    Ok((
        [(header::SET_COOKIE, crate::login::logout_cookie())],
        Redirect::to("/"),
    )
        .into_response())
}

// ---- logging in with Battle.net ----

#[derive(Deserialize)]
struct StartLogin {
    next: Option<String>,
}

/// Sends you to Battle.net's login, remembering where to come back to.
async fn start_login(
    State(state): State<AppState>,
    Query(q): Query<StartLogin>,
) -> Result<Response> {
    let login = state.login.as_ref().ok_or(AppError::NotFound)?;
    let next = zesquad_core::redirect::safe_next(q.next.as_deref());
    let login_state = crate::login::random_token();
    let cookie = format!(
        "{}={}; Path=/auth; HttpOnly; SameSite=Lax; Max-Age=600{}",
        crate::login::LOGIN_COOKIE,
        zesquad_core::account::login_cookie(&login_state, next),
        login.secure()
    );
    let to = login.authorize_url(&login_state)?;
    Ok(([(header::SET_COOKIE, cookie)], Redirect::to(to.as_str())).into_response())
}

#[derive(Deserialize)]
struct Callback {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

/// Where Battle.net sends you back: checks the state, asks who you are, starts a session.
async fn finish_login(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<Callback>,
) -> Result<Response> {
    let login = state.login.as_ref().ok_or(AppError::NotFound)?;
    let clear = format!(
        "{}=; Path=/auth; HttpOnly; SameSite=Lax; Max-Age=0",
        crate::login::LOGIN_COOKIE
    );
    let remembered = crate::auth::cookie(&headers, crate::login::LOGIN_COOKIE)
        .and_then(zesquad_core::account::read_login_cookie);
    let refusal = |status, title, message: &str| {
        let page = Extension(ErrorPage::new(title, message));
        Ok((status, [(header::SET_COOKIE, clear.clone())], page).into_response())
    };
    let Some((expected, next)) = remembered else {
        return refusal(
            StatusCode::BAD_REQUEST,
            "Login expired",
            "That login took too long or didn't start here. Log in again from any page.",
        );
    };
    if q.error.is_some() {
        return refusal(
            StatusCode::FORBIDDEN,
            "Not logged in",
            "Battle.net didn't log you in, so nothing was shared with zesquad.",
        );
    }
    let state_matches = q
        .state
        .as_deref()
        .is_some_and(|s| crate::auth::constant_time_eq(s.as_bytes(), expected.as_bytes()));
    let (true, Some(code)) = (state_matches, q.code.as_deref()) else {
        return refusal(
            StatusCode::BAD_REQUEST,
            "Login expired",
            "That login took too long or didn't start here. Log in again from any page.",
        );
    };
    let identity = match login.identify(code).await {
        Ok(identity) => identity,
        Err(e) => {
            tracing::warn!("logging in: {e:#}");
            return refusal(
                StatusCode::BAD_GATEWAY,
                "Couldn't log in",
                "Battle.net didn't answer as expected. Try again in a moment.",
            );
        }
    };
    let user = db::upsert_user(&state.db, &identity).await?;
    let session = crate::login::start_session(&state, login, &user).await?;
    Ok((
        AppendHeaders([(header::SET_COOKIE, session), (header::SET_COOKIE, clear)]),
        Redirect::to(&next),
    )
        .into_response())
}

// ---- recently opened squads ----

const RECENT_COOKIE: &str = "zesquad_recent";

fn recent(headers: &HeaderMap) -> Recent {
    crate::auth::cookie(headers, RECENT_COOKIE).map_or_else(Recent::default, Recent::parse)
}

/// The `Set-Cookie` header that remembers `recent`; an empty list clears the cookie.
fn recent_cookie(headers: &HeaderMap, recent: &Recent) -> (header::HeaderName, String) {
    let max_age = if recent.is_empty() { 0 } else { 31_536_000 };
    (
        header::SET_COOKIE,
        format!(
            "{RECENT_COOKIE}={}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{}",
            recent.to_cookie(),
            crate::auth::secure(headers)
        ),
    )
}

/// The squads this browser opened lately that still exist, and the cookie to write back when
/// some are gone.
async fn recent_squads(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<(Vec<db::SquadSummary>, Option<(header::HeaderName, String)>)> {
    let mut recent = recent(headers);
    if recent.is_empty() {
        return Ok((Vec::new(), None));
    }
    let squads = db::squad_summaries(&state.db, recent.ids()).await?;
    let mut cookie = None;
    if squads.len() < recent.ids().len() {
        recent.retain(|id| squads.iter().any(|s| s.id == id));
        cookie = Some(recent_cookie(headers, &recent));
    }
    Ok((squads, cookie))
}

/// The line above a roster for `members` out of `total`.
fn summarise(members: &[MemberView], total: usize) -> String {
    let counted: Vec<order::Counted> = members
        .iter()
        .map(|m| order::Counted {
            level: m.profile.level,
            faction: m.profile.faction.clone(),
        })
        .collect();
    order::summary(&counted, total)
}

/// Made-up characters for the front page, shown with the same card as a real squad's.
fn example_roster() -> Roster {
    const HOUR_MS: i64 = 3_600_000;
    let now = db::now();
    let profession = |name: &str, skill| zesquad_core::armory::Profession {
        name: name.into(),
        skill,
        max: 300,
    };
    let member = |id,
                  (name, surname): (&str, &str),
                  (level, race, class, faction): (u64, &str, &str, &str),
                  guild: Option<&str>,
                  talents: [(&str, u64); 2],
                  professions: Vec<zesquad_core::armory::Profession>,
                  (hours_ago, tags): (i64, &[&str])| {
        let profile = Profile {
            name: Some(name.into()),
            surname: Some(surname.into()),
            level: Some(level),
            race: Some(race.into()),
            class: Some(class.into()),
            faction: Some(faction.into()),
            guild: guild.map(Into::into),
            ruleset: Some("Normal".into()),
            last_login_ms: Some((now * 1000) - hours_ago * HOUR_MS),
            talents: talents.iter().map(|(t, p)| ((*t).into(), *p)).collect(),
            professions,
            ..Profile::default()
        };
        let m = db::Member {
            id,
            page_id: String::new(),
            name: name.into(),
            surname: surname.into(),
            tags: tags
                .iter()
                .map(|t| ((*t).into(), t.to_lowercase()))
                .collect(),
            status: Status::Found,
            fetched_at: Some(now),
            armory: db::Armory {
                profile: Arc::new(profile),
                answered: true,
            },
        };
        MemberView::new(m, now, &Colours(std::collections::HashMap::new()), None)
    };
    let members = vec![
        member(
            1,
            ("Maelis", "Duskwhisper"),
            (60, "Night Elf", "Priest", "ALLIANCE"),
            Some("Lanterns of Ashwood"),
            [("Holy", 31), ("Discipline", 20)],
            vec![profession("Tailoring", 300), profession("Enchanting", 285)],
            (2, &["raid", "healer"]),
        ),
        member(
            2,
            ("Torvin", "Emberforge"),
            (60, "Dwarf", "Warrior", "ALLIANCE"),
            Some("Lanterns of Ashwood"),
            [("Protection", 31), ("Arms", 20)],
            vec![profession("Mining", 300), profession("Blacksmithing", 300)],
            (26, &["raid", "tank"]),
        ),
        member(
            3,
            ("Sylra", "Thornbrook"),
            (47, "Gnome", "Mage", "ALLIANCE"),
            None,
            [("Frost", 26), ("Arcane", 10)],
            vec![profession("Herbalism", 210)],
            (120, &["alt"]),
        ),
    ];
    Roster {
        squad_id: "example".into(),
        summary: summarise(&members, members.len()),
        total: members.len(),
        members,
        tags: Vec::new(),
        filter: None,
        sort: Sort::default(),
        armory_enabled: true,
        editable: false,
        linked: false,
        form: Outcome::default(),
    }
}

/// The front page's lists: the squads you're in, then the others this browser opened that you
/// can still see; and the cookie to write back when some of those are gone.
async fn front_lists(
    state: &AppState,
    headers: &HeaderMap,
    nav: &Nav,
) -> Result<(
    Vec<db::SquadSummary>,
    Vec<db::SquadSummary>,
    Option<(header::HeaderName, String)>,
)> {
    let mine = match (&state.login, &nav.user) {
        (Some(_), Some(user)) => db::member_squads(&state.db, user.id).await?,
        _ => Vec::new(),
    };
    let (mut recent, cookie) = recent_squads(state, headers).await?;
    recent.retain(|s| {
        !mine.iter().any(|m| m.id == s.id) && access::allows(s.visibility, None, Action::View)
    });
    Ok((mine, recent, cookie))
}

async fn index(State(state): State<AppState>, headers: HeaderMap, nav: Nav) -> Result<Response> {
    let (mine, recent, cookie) = front_lists(&state, &headers, &nav).await?;
    let page = IndexPage {
        nav,
        your_squads: mine.len() + recent.len(),
        example: example_roster(),
    };
    Ok((AppendHeaders(cookie), page).into_response())
}

/// The squads page: yours, starting one, and the public ones.
#[derive(Template, WebTemplate)]
#[template(path = "squads.html")]
struct SquadsPage {
    nav: Nav,
    /// This page of the squads you're in, when logged in.
    mine: Vec<db::SquadSummary>,
    mine_pages: Pager,
    /// Other squads this browser opened lately that you can still see, newest first.
    recent: Vec<db::SquadSummary>,
    /// The public squads; `None` with logging in off, where no squad is public.
    public: Option<PublicSquads>,
    error: Option<String>,
    name_input: String,
    /// The region picked in the form.
    region: Region,
}

/// A page of the public squads, maybe searched.
struct PublicSquads {
    /// What was searched for, tidied; empty when nothing was.
    search: String,
    squads: Vec<db::PublicSquad>,
    /// How many there are, on every page.
    total: u64,
    pages: Pager,
}

/// Links to the pages around this one; nothing shows when everything fits on one.
struct Pager {
    page: paging::Page,
    previous: Option<String>,
    next: Option<String>,
}

impl Pager {
    /// `page`'s links, made by `href` from a page number.
    fn new(page: paging::Page, href: impl Fn(u32) -> String) -> Self {
        Self {
            previous: page.previous().map(&href),
            next: page.next().map(&href),
            page,
        }
    }
}

#[derive(Deserialize, Default)]
struct SquadsQuery {
    /// The page of your squads.
    mine: Option<u32>,
    /// The page of the public squads.
    page: Option<u32>,
    /// What the public squads are searched for.
    q: Option<String>,
}

/// Your squads shown a page.
const MINE_PER_PAGE: u32 = 10;
/// Public squads shown a page.
const PUBLIC_PER_PAGE: u32 = 20;

/// The squads page's link with these pages and search; what's the default is left out.
fn squads_href(mine: u32, page: u32, search: &str) -> String {
    let mut parts = Vec::new();
    if mine > 1 {
        parts.push(format!("mine={mine}"));
    }
    if !search.is_empty() {
        parts.push(format!("q={}", urlencode(search)));
    }
    if page > 1 {
        parts.push(format!("page={page}"));
    }
    if parts.is_empty() {
        "/squads".to_owned()
    } else {
        format!("/squads?{}", parts.join("&"))
    }
}

async fn squads_page(
    State(state): State<AppState>,
    headers: HeaderMap,
    nav: Nav,
    Query(query): Query<SquadsQuery>,
) -> Result<Response> {
    let (page, cookie) = squads_view(&state, &headers, nav, &query).await?;
    Ok((AppendHeaders(cookie), page).into_response())
}

/// The squads page as `query` asks, with the form empty, and the cookie to write back when
/// squads this browser opened are gone.
async fn squads_view(
    state: &AppState,
    headers: &HeaderMap,
    nav: Nav,
    query: &SquadsQuery,
) -> Result<(SquadsPage, Option<(header::HeaderName, String)>)> {
    let (mut mine, recent, cookie) = front_lists(state, headers, &nav).await?;
    let search = query
        .q
        .as_deref()
        .and_then(items::search)
        .unwrap_or_default();
    let public_page = query.page.unwrap_or(1);
    let mine_page = paging::Page::new(mine.len() as u64, MINE_PER_PAGE, query.mine);
    let mine_pages = Pager::new(mine_page, |n| squads_href(n, public_page, &search));
    mine = mine
        .into_iter()
        .skip(usize::try_from(mine_page.offset).unwrap_or(usize::MAX))
        .take(MINE_PER_PAGE as usize)
        .collect();
    let public = if state.login.is_some() {
        let search = Some(search.as_str()).filter(|s| !s.is_empty());
        // Counted first, so a page past the last shows the last.
        let (_, total) = db::public_squads(&state.db, search, 0, 0).await?;
        let page = paging::Page::new(total, PUBLIC_PER_PAGE, query.page);
        let (squads, total) =
            db::public_squads(&state.db, search, PUBLIC_PER_PAGE, page.offset).await?;
        let search = search.unwrap_or_default().to_owned();
        Some(PublicSquads {
            pages: Pager::new(page, |n| squads_href(mine_page.number, n, &search)),
            search,
            squads,
            total,
        })
    } else {
        None
    };
    let page = SquadsPage {
        nav,
        mine,
        mine_pages,
        recent,
        public,
        error: None,
        name_input: String::new(),
        region: state.default_region,
    };
    Ok((page, cookie))
}

async fn forget_squad(headers: HeaderMap, Path(squad): Path<String>) -> Response {
    let mut recent = recent(&headers);
    recent.forget(&squad);
    ([recent_cookie(&headers, &recent)], Redirect::to("/squads")).into_response()
}

#[derive(Deserialize)]
struct NameForm {
    name: String,
}

#[derive(Deserialize)]
struct NewSquadForm {
    name: String,
    /// Missing means the default region.
    region: Option<String>,
}

async fn create_squad(
    State(state): State<AppState>,
    headers: HeaderMap,
    nav: Nav,
    Form(form): Form<NewSquadForm>,
) -> Result<Response> {
    let region = form
        .region
        .as_deref()
        .map_or(Ok(state.default_region), str::parse);
    let parsed = SquadName::new(&form.name)
        .map_err(|e| e.to_string())
        .and_then(|name| Ok((name, region.clone().map_err(|e| e.to_string())?)));
    // With accounts on, a squad belongs to whoever starts it, so that takes a login.
    let owner = match (&state.login, &nav.user) {
        (None, _) => None,
        (Some(_), Some(user)) => Some(user.id),
        (Some(_), None) => {
            return Ok(Redirect::to("/auth/login?next=%2Fsquads").into_response());
        }
    };
    match parsed {
        Ok((name, region)) => {
            let id = db::create_squad(&state.db, &name, region, owner).await?;
            Ok(Redirect::to(&squad_path(&id)).into_response())
        }
        Err(error) => {
            let (mut page, _) = squads_view(&state, &headers, nav, &SquadsQuery::default()).await?;
            page.error = Some(error);
            page.name_input = form.name;
            page.region = region.unwrap_or(state.default_region);
            Ok((StatusCode::UNPROCESSABLE_ENTITY, page).into_response())
        }
    }
}

#[derive(Deserialize)]
struct FilterQuery {
    tag: Option<String>,
    sort: Option<String>,
}

/// The roster with `filter`, a tag key from `tag_filter`, applied, in `sort`'s order.
async fn build_roster(
    state: &AppState,
    access: &SquadAccess,
    filter: Option<String>,
    sort: Sort,
    form: Outcome,
) -> Result<Roster> {
    let squad_id = access.squad.id.as_str();
    let now = db::now();
    let region = state.armory_enabled.then_some(access.squad.region);
    let colours = Colours(db::tag_colours(&state.db, squad_id).await?);
    let levels_then = db::levels_since(&state.db, squad_id, now - CHANGES_DAYS * 86_400).await?;
    let mut members: Vec<MemberView> = db::members(&state.db, &state.armory_cache, squad_id)
        .await?
        .into_iter()
        .map(|m| {
            let then = levels_then.get(&m.id).copied();
            let mut view = MemberView::new(m, now, &colours, region);
            view.level_gain = view
                .profile
                .level
                .zip(then)
                .map(|(now, then)| now.saturating_sub(then))
                .filter(|gain| *gain > 0);
            view
        })
        .collect();
    // Every tag in the squad, alphabetically, spelled the way it first appears.
    let mut labels = std::collections::BTreeMap::new();
    for chip in members.iter().flat_map(|m| &m.tags) {
        labels
            .entry(chip.tag.key.clone())
            .or_insert_with(|| chip.tag.label.clone());
    }
    // A key is automatic if any character has it automatically.
    let groups: std::collections::HashMap<&str, TagGroup> = members
        .iter()
        .flat_map(|m| &m.groups)
        .map(|(key, group)| (key.as_str(), *group))
        .collect();
    let tags = labels
        .into_iter()
        .map(|(key, label)| SquadTag {
            paint: colours.of(&key),
            picked: colours.0.contains_key(&key),
            group: groups.get(key.as_str()).copied(),
            label,
            key,
        })
        .collect();
    let total = members.len();
    if let Some(key) = &filter {
        members.retain(|m| m.tags.iter().any(|c| &c.tag.key == key));
    }
    // Members come in the order they were added.
    let mut entries: Vec<(order::Entry, MemberView)> = members
        .into_iter()
        .enumerate()
        .map(|(added, m)| (m.sort_entry(added), m))
        .collect();
    entries.sort_by(|(a, _), (b, _)| sort.compare(a, b));
    // Characters the Armory hasn't answered for go last: mostly alts it hasn't published yet.
    entries.sort_by_key(|(_, m)| m.unresolved());
    let members: Vec<MemberView> = entries.into_iter().map(|(_, m)| m).collect();
    Ok(Roster {
        squad_id: squad_id.to_owned(),
        summary: summarise(&members, total),
        members,
        total,
        tags,
        filter,
        sort,
        armory_enabled: state.armory_enabled,
        editable: access.allows(Action::Edit),
        linked: true,
        form,
    })
}

async fn squad_page(
    State(state): State<AppState>,
    headers: HeaderMap,
    nav: Nav,
    CanView(access): CanView,
    Query(q): Query<FilterQuery>,
) -> Result<Response> {
    let roster = build_roster(
        &state,
        &access,
        tag_filter(q.tag),
        Sort::parse(q.sort.as_deref()),
        Outcome::default(),
    )
    .await?;
    let mut recent = recent(&headers);
    recent.visit(&access.squad.id);
    let page = SquadPage::new(nav, access, roster);
    Ok(([recent_cookie(&headers, &recent)], page).into_response())
}

/// Settings for members, and for anyone with an open squad; nothing there for anyone else.
async fn settings_page(
    State(state): State<AppState>,
    nav: Nav,
    CanView(access): CanView,
) -> Result<SettingsPage> {
    if !has_settings(&access) {
        return Err(AppError::Forbidden { htmx: false });
    }
    SettingsPage::new(&state, nav, access).await
}

async fn roster_partial(
    State(state): State<AppState>,
    CanView(access): CanView,
    Query(q): Query<FilterQuery>,
) -> Result<RosterPartial> {
    Ok(RosterPartial {
        roster: build_roster(
            &state,
            &access,
            tag_filter(q.tag),
            Sort::parse(q.sort.as_deref()),
            Outcome::default(),
        )
        .await?,
    })
}

async fn rename(
    State(state): State<AppState>,
    CanConfigure(access): CanConfigure,
    Form(form): Form<NameForm>,
) -> Result<Redirect> {
    let squad = &access.squad;
    // An invalid name just keeps the old one; the field is required in the form anyway.
    if let Ok(name) = SquadName::new(&form.name) {
        db::rename_squad(&state.db, &squad.id, &name).await?;
    }
    Ok(Redirect::to(&settings_path(&squad.id)))
}

/// The state of the roster's forms after a change. An error (bad input) is shown in the
/// roster, keeping what was typed.
#[derive(Default)]
pub struct Outcome {
    pub error: Option<String>,
    /// Which of the add form's fields the error is about: `character` or `tags`.
    pub error_on: &'static str,
    /// What went wrong on one character's row, shown there.
    pub row_error: Option<RowError>,
    /// The character just added, to say so by the form.
    pub added: Option<String>,
    pub character_input: String,
    pub tags_input: String,
}

/// A form on one character's row that didn't fully work: which character, why, and what
/// was typed to try again with.
pub struct RowError {
    pub id: i64,
    /// Which of the row's forms: `tags` or `name`.
    pub field: &'static str,
    pub message: String,
    pub input: String,
}

impl Outcome {
    fn failed(&self) -> bool {
        self.error.is_some() || self.row_error.is_some()
    }
}

/// After a change: htmx gets the new roster, a plain form post a redirect back to the page.
async fn respond(
    state: &AppState,
    Htmx(htmx): Htmx,
    nav: &Nav,
    access: SquadAccess,
    view: &ViewForm,
    outcome: Outcome,
) -> Result<Response> {
    let filter = tag_filter(view.filter.clone());
    let sort = Sort::parse(view.sort.as_deref());
    let failed = outcome.failed();
    if !htmx && !failed {
        let query = view_query(filter.as_deref(), sort);
        return Ok(
            Redirect::to(&format!("{}{query}", squad_path(&access.squad.id))).into_response(),
        );
    }
    let roster = build_roster(state, &access, filter, sort, outcome).await?;
    if htmx {
        return Ok(RosterPartial { roster }.into_response());
    }
    let status = if failed {
        StatusCode::UNPROCESSABLE_ENTITY
    } else {
        StatusCode::OK
    };
    let page = SquadPage::new(nav.clone(), access, roster);
    Ok((status, page).into_response())
}

// ---- invites ----

#[derive(Template, WebTemplate)]
#[template(path = "join.html")]
struct JoinPage {
    nav: Nav,
    squad: db::Squad,
    token: String,
}

/// The squad behind an invite link, when logging in is on and the token is current.
async fn invited(state: &AppState, token: &str) -> Result<db::Squad> {
    if state.login.is_none() {
        return Err(AppError::NotFound);
    }
    db::squad_by_invite(&state.db, token)
        .await?
        .ok_or(AppError::NotFound)
}

/// An invite link: log in first, then a page asking to join. Opening it never joins, so a chat
/// app previewing the link can't join anyone.
async fn join_page(
    State(state): State<AppState>,
    nav: Nav,
    Path(token): Path<String>,
) -> Result<Response> {
    let squad = invited(&state, &token).await?;
    let Some(user) = &nav.user else {
        return Ok(login_first(&state, &nav.here));
    };
    if db::role(&state.db, &squad.id, user.id).await?.is_some() {
        return Ok(Redirect::to(&squad_path(&squad.id)).into_response());
    }
    Ok(JoinPage { nav, squad, token }.into_response())
}

async fn join(
    State(state): State<AppState>,
    nav: Nav,
    Path(token): Path<String>,
) -> Result<Response> {
    let squad = invited(&state, &token).await?;
    let Some(user) = &nav.user else {
        return Ok(login_first(&state, &nav.here));
    };
    if db::join(&state.db, &token, user.id).await? {
        tracing::info!(user = user.id, "joined a squad");
    }
    Ok(Redirect::to(&squad_path(&squad.id)).into_response())
}

#[derive(Deserialize)]
struct VisibilityForm {
    visibility: String,
}

/// Who can see the squad, one of [`Visibility::CHOICES`]; anything else (`open` included,
/// which is only for squads from before accounts) changes nothing.
async fn set_visibility(
    State(state): State<AppState>,
    CanOwn(access): CanOwn,
    Form(form): Form<VisibilityForm>,
) -> Result<Redirect> {
    if let Ok(visibility) = form.visibility.parse::<Visibility>()
        && Visibility::CHOICES.contains(&visibility)
    {
        db::set_visibility(&state.db, &access.squad.id, visibility).await?;
    }
    Ok(Redirect::to(&settings_path(&access.squad.id)))
}

#[derive(Deserialize)]
struct MemberPath {
    user: i64,
}

/// The owner takes a member out of the squad; the owner stays. The invite link changes, so
/// they can't come back with it.
async fn remove_member(
    State(state): State<AppState>,
    CanOwn(access): CanOwn,
    Path(path): Path<MemberPath>,
) -> Result<Redirect> {
    db::remove_member(&state.db, &access.squad.id, path.user).await?;
    Ok(Redirect::to(&settings_path(&access.squad.id)))
}

/// A member leaves; the owner can't, only delete the squad.
async fn leave(
    State(state): State<AppState>,
    nav: Nav,
    CanSeeMembers(access): CanSeeMembers,
) -> Result<Response> {
    let (Some(Role::Member), Some(user)) = (access.role, &nav.user) else {
        return Err(AppError::Forbidden { htmx: false });
    };
    db::leave(&state.db, &access.squad.id, user.id).await?;
    Ok(Redirect::to("/squads").into_response())
}

async fn delete_squad(State(state): State<AppState>, CanOwn(access): CanOwn) -> Result<Redirect> {
    db::delete_squad(&state.db, &access.squad.id).await?;
    tracing::info!("squad deleted");
    Ok(Redirect::to("/squads"))
}

async fn reset_invite(State(state): State<AppState>, CanOwn(access): CanOwn) -> Result<Redirect> {
    db::reset_invite(&state.db, &access.squad.id).await?;
    Ok(Redirect::to(&settings_path(&access.squad.id)))
}

// ---- Discord ----

#[derive(Deserialize)]
struct WebhookForm {
    #[serde(default)]
    webhook: String,
}

/// Sets the squad's Discord webhook, after posting a hello there so whoever pastes it sees it
/// works. A bad URL or one Discord refuses comes back as an error and isn't kept.
async fn set_webhook(
    State(state): State<AppState>,
    nav: Nav,
    CanConfigure(access): CanConfigure,
    Form(form): Form<WebhookForm>,
) -> Result<Response> {
    let squad = &access.squad;
    let error = match Webhook::parse(&form.webhook) {
        Err(e) => Some(e.to_string()),
        Ok(hook) => {
            let link = state.discord.squad_link(&squad.id);
            let hello = zesquad_core::discord::hello(&squad.name, link.as_deref());
            match state.discord.post(&hook, &hello.into()).await {
                Ok(_) => {
                    db::set_webhook(&state.db, &squad.id, Some(&hook)).await?;
                    None
                }
                Err(e) => {
                    tracing::info!("discord webhook refused: {e:#}");
                    Some(
                        "Discord didn't take a message on that webhook: check it still exists, \
                         or copy its URL again"
                            .to_owned(),
                    )
                }
            }
        }
    };
    let Some(error) = error else {
        return Ok(Redirect::to(&settings_path(&squad.id)).into_response());
    };
    let page = SettingsPage {
        discord_error: Some(error),
        ..SettingsPage::new(&state, nav, access).await?
    };
    Ok((StatusCode::UNPROCESSABLE_ENTITY, page).into_response())
}

async fn remove_webhook(
    State(state): State<AppState>,
    CanConfigure(access): CanConfigure,
) -> Result<Redirect> {
    let squad = &access.squad;
    db::set_webhook(&state.db, &squad.id, None).await?;
    Ok(Redirect::to(&settings_path(&squad.id)))
}

/// The filter and sort a roster form was posted from, to come back to.
#[derive(Deserialize, Default)]
struct ViewForm {
    #[serde(default)]
    filter: Option<String>,
    #[serde(default)]
    sort: Option<String>,
}

#[derive(Deserialize)]
struct AddForm {
    character: String,
    #[serde(default)]
    tags: String,
    #[serde(flatten)]
    view: ViewForm,
}

async fn add_character(
    State(state): State<AppState>,
    CanEdit(access): CanEdit,
    htmx: Htmx,
    nav: Nav,
    Form(form): Form<AddForm>,
) -> Result<Response> {
    let squad = &access.squad;
    let parsed = form
        .character
        .parse::<CharacterName>()
        .map_err(|e| {
            (
                "character",
                format!("Check “{}”: {e}.", form.character.trim()),
            )
        })
        .and_then(|c| {
            Ok((
                c,
                parse_tags(&form.tags).map_err(|e| ("tags", format!("Check the tags: {e}.")))?,
            ))
        });
    let error = match parsed {
        Ok((character, tags)) => {
            // With Armory lookups on, the sync posts the join once it knows who it is.
            let hook = squad.webhook();
            let announce = hook.is_some() && state.armory_enabled;
            if db::add_character(
                &state.db,
                &squad.id,
                squad.region,
                &character,
                &tags,
                announce,
            )
            .await?
            {
                state.wake.notify_one();
                if let Some(hook) = hook.filter(|_| !announce) {
                    let link = state.discord.squad_link(&squad.id);
                    let who = format!("{} {}", character.name(), character.surname());
                    let message = zesquad_core::discord::joined(&who, &squad.name, link.as_deref());
                    state.discord.send(hook, message.into(), None);
                }
                None
            } else {
                Some((
                    "character",
                    format!("{character} is already in this squad."),
                ))
            }
        }
        Err(error) => Some(error),
    };
    let outcome = match error {
        None => Outcome {
            added: form
                .character
                .parse::<CharacterName>()
                .ok()
                .map(|c| format!("{} {}", c.name(), c.surname())),
            ..Outcome::default()
        },
        Some((on, error)) => Outcome {
            error: Some(error),
            error_on: on,
            character_input: form.character,
            tags_input: form.tags,
            ..Outcome::default()
        },
    };
    respond(&state, htmx, &nav, access, &form.view, outcome).await
}

#[derive(Deserialize)]
struct TagsForm {
    #[serde(default)]
    tags: String,
    #[serde(flatten)]
    view: ViewForm,
}

/// The rest of a path below `/s/{squad}`; the squad itself is the `db::Squad` extractor's.
#[derive(Deserialize)]
struct CharacterPath {
    id: i64,
}

#[derive(Deserialize)]
struct TagPath {
    tag: String,
}

#[derive(Deserialize)]
struct CharacterTagPath {
    id: i64,
    tag: String,
}

async fn add_tags(
    State(state): State<AppState>,
    CanEdit(access): CanEdit,
    Path(path): Path<CharacterPath>,
    htmx: Htmx,
    nav: Nav,
    Form(form): Form<TagsForm>,
) -> Result<Response> {
    let squad = &access.squad;
    // The tags that are fine are added; the rest stay in the row's input to shorten. With more
    // than the character can have, none are added and all of them stay.
    let added = match split_tags(&form.tags) {
        Ok((tags, rejected)) => db::add_tags(&state.db, &squad.id, path.id, &tags)
            .await?
            .then_some((tags, rejected)),
        Err(_) => None,
    };
    let error = match added {
        Some((_, rejected)) if rejected.is_empty() => None,
        Some((tags, rejected)) => Some((
            format!(
                "Not added: tags are at most {MAX_TAG} characters.{}",
                if tags.is_empty() {
                    ""
                } else {
                    " The others were."
                }
            ),
            rejected.join(", "),
        )),
        None => Some((format!("Not added: {}.", TextError::ManyTags), form.tags)),
    };
    let outcome = Outcome {
        row_error: error.map(|(message, input)| RowError {
            id: path.id,
            field: "tags",
            message,
            input,
        }),
        ..Outcome::default()
    };
    respond(&state, htmx, &nav, access, &form.view, outcome).await
}

#[derive(Deserialize)]
struct FilterForm {
    #[serde(flatten)]
    view: ViewForm,
}

async fn remove_tag(
    State(state): State<AppState>,
    CanEdit(access): CanEdit,
    Path(path): Path<CharacterTagPath>,
    htmx: Htmx,
    nav: Nav,
    Form(form): Form<FilterForm>,
) -> Result<Response> {
    let squad = &access.squad;
    db::remove_tag(&state.db, &squad.id, path.id, &path.tag).await?;
    respond(&state, htmx, &nav, access, &form.view, Outcome::default()).await
}

#[derive(Deserialize)]
struct ColourForm {
    #[serde(default)]
    colour: String,
    /// Set by the reset button: back to the default colour.
    #[serde(default)]
    reset: Option<String>,
}

async fn set_colour(
    State(state): State<AppState>,
    CanEdit(access): CanEdit,
    Path(path): Path<TagPath>,
    htmx: Htmx,
    nav: Nav,
    Form(form): Form<ColourForm>,
) -> Result<Response> {
    let squad = &access.squad;
    let colour = if form.reset.is_some() {
        Ok(None)
    } else {
        Colour::parse(&form.colour)
            .map(Some)
            .map_err(|e| e.to_string())
    };
    let error = match (Tag::new(&path.tag).map_err(|e| e.to_string()), colour) {
        (Ok(None), _) => return Err(AppError::NotFound),
        (Ok(Some(tag)), Ok(colour)) => {
            db::set_tag_colour(&state.db, &squad.id, &tag, colour.as_ref()).await?;
            None
        }
        (Err(e), _) | (_, Err(e)) => Some(e),
    };
    // Back to the colours on the settings page; htmx follows the redirect and swaps them in.
    let Some(error) = error else {
        return Ok(
            Redirect::to(&format!("{}#tag-colours", settings_path(&squad.id))).into_response(),
        );
    };
    let page = SettingsPage {
        colour_error: Some(error),
        ..SettingsPage::new(&state, nav, access).await?
    };
    // htmx swaps only successful responses in.
    let status = if htmx.0 {
        StatusCode::OK
    } else {
        StatusCode::UNPROCESSABLE_ENTITY
    };
    Ok((status, page).into_response())
}

async fn remove_character(
    State(state): State<AppState>,
    CanEdit(access): CanEdit,
    Path(path): Path<CharacterPath>,
    htmx: Htmx,
    nav: Nav,
    Form(form): Form<FilterForm>,
) -> Result<Response> {
    let squad = &access.squad;
    db::remove_character(&state.db, &squad.id, path.id).await?;
    respond(&state, htmx, &nav, access, &form.view, Outcome::default()).await
}

async fn refresh(
    State(state): State<AppState>,
    CanEdit(access): CanEdit,
    Path(path): Path<CharacterPath>,
    htmx: Htmx,
    nav: Nav,
    Form(form): Form<FilterForm>,
) -> Result<Response> {
    let squad = &access.squad;
    db::request_refresh(&state.db, &squad.id, path.id).await?;
    state.wake.notify_one();
    respond(&state, htmx, &nav, access, &form.view, Outcome::default()).await
}

#[derive(Deserialize)]
struct RenameForm {
    #[serde(default)]
    character: String,
    #[serde(flatten)]
    view: ViewForm,
}

/// A character's name fixed, typically one the Armory didn't know: its tags stay.
async fn rename_character(
    State(state): State<AppState>,
    CanEdit(access): CanEdit,
    Path(path): Path<CharacterPath>,
    htmx: Htmx,
    nav: Nav,
    Form(form): Form<RenameForm>,
) -> Result<Response> {
    let squad = &access.squad;
    let error = match form.character.parse::<CharacterName>() {
        Ok(character) => {
            if db::rename_character(&state.db, &squad.id, path.id, &character).await? {
                state.wake.notify_one();
                None
            } else {
                Some(format!("{character} is already in this squad"))
            }
        }
        Err(e) => Some(e.to_string()),
    };
    let outcome = Outcome {
        row_error: error.map(|message| RowError {
            id: path.id,
            field: "name",
            message,
            input: form.character,
        }),
        ..Outcome::default()
    };
    respond(&state, htmx, &nav, access, &form.view, outcome).await
}

// ---- a character's page ----

#[derive(Template, WebTemplate)]
#[template(path = "character.html")]
struct CharacterPage {
    nav: Nav,
    squad_id: String,
    squad_name: String,
    private: bool,
    m: MemberView,
    /// The character sheet: left column, right column, weapons.
    doll: [Vec<SlotView>; 3],
    professions: Vec<ProfessionView>,
    talents: Vec<TalentView>,
    history: Vec<EntryView>,
    /// How many older events the history leaves out.
    history_earlier: usize,
    /// The page's full link, to copy.
    link: String,
    /// What the history adds up to, for the header.
    since: SinceView,
    /// Every kept render, newest first; the newest is the big picture.
    looks: Vec<LookView>,
    /// The link-preview card, where previews may name the character.
    card: Option<CardMeta>,
}

impl CharacterPage {
    fn squad_base(&self) -> String {
        squad_path(&self.squad_id)
    }

    /// The big picture: the newest kept render, or else the avatar.
    fn picture(&self) -> Option<String> {
        self.looks
            .first()
            .map(|l| l.url.clone())
            .or_else(|| self.m.profile.avatar_url.clone())
    }

    /// "played 1 day ago · updated 3 minutes ago": when the character last played and when the
    /// Armory last answered for it; empty with neither.
    fn freshness(&self) -> String {
        let updated = self.m.updated().map(|updated| format!("updated {updated}"));
        self.m
            .last_login
            .as_ref()
            .map(|seen| format!("played {seen}"))
            .into_iter()
            .chain(updated)
            .collect::<Vec<_>>()
            .join(" · ")
    }

    /// The slots with nothing in them, for the line that lists them on narrow screens.
    fn empty_slots(&self) -> String {
        self.doll
            .iter()
            .flatten()
            .filter(|s| s.item.is_none())
            .map(|s| s.slot)
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// The squad's page filtered by a tag.
    fn tag_link(&self, key: &str) -> String {
        format!(
            "{}{}",
            self.squad_base(),
            view_query(Some(key), Sort::default())
        )
    }

    fn has_render(&self) -> bool {
        !self.looks.is_empty()
    }
}

struct SlotView {
    slot: &'static str,
    item: Option<zesquad_core::armory::Item>,
    /// The item's icon, once the item sync has found it.
    icon: Option<String>,
    /// First worn in the last [`CHANGES_DAYS`] days.
    new: bool,
    /// What the item's in-game tooltip says.
    tip: Option<zesquad_core::armory::ItemTip>,
}

impl SlotView {
    /// The id of the slot's tooltip: `tip-gear-main-hand`.
    fn tip_id(&self) -> String {
        let slug: String = self
            .slot
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect();
        format!("tip-gear-{slug}")
    }
}

/// Since the squad added a character: when, and what changed.
struct SinceView {
    added: String,
    /// The level then and now, when it went up.
    levels: Option<(u64, u64)>,
    new_items: usize,
    /// "Expert Skinning", "Mastered Tailoring": the newest step per profession.
    crafts: Vec<String>,
}

impl SinceView {
    /// The changes, in a few words each; empty when nothing changed.
    fn figures(&self) -> Vec<String> {
        let items = match self.new_items {
            0 => None,
            1 => Some("1 new item".to_owned()),
            n => Some(format!("{n} new items")),
        };
        self.levels
            .map(|(from, to)| format!("Level {from} → {to}"))
            .into_iter()
            .chain(items)
            .chain(self.crafts.iter().cloned())
            .collect()
    }
}

struct ProfessionView {
    name: String,
    skill: u64,
    max: u64,
    rank: &'static str,
    /// Percent of the Artisan cap, for the bars.
    skill_pct: u64,
    max_pct: u64,
}

struct TalentView {
    tree: String,
    points: u64,
    pct: u64,
    /// The talents taken in the tree, each with its tooltip.
    taken: Vec<zesquad_core::armory::Talent>,
}

struct EntryView {
    when: String,
    kind: &'static str,
    text: String,
    gear: Vec<zesquad_core::armory::Item>,
}

struct LookView {
    url: String,
    caption: String,
}

/// "today", "yesterday", "27 Nov" in the same year, "27 Nov 2025" before.
fn day(at: i64, now: i64) -> String {
    let (then, today) = (
        zesquad_core::archive::Utc::from_unix(at),
        zesquad_core::archive::Utc::from_unix(now),
    );
    let days = now.div_euclid(86_400) - at.div_euclid(86_400);
    let month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ][usize::try_from(then.month.saturating_sub(1)).unwrap_or_default() % 12];
    match days {
        0 => "today".to_owned(),
        1 => "yesterday".to_owned(),
        _ if then.year == today.year => format!("{} {month}", then.day),
        _ => format!("{} {month} {}", then.day, then.year),
    }
}

/// The most talent points a tree can hold: all 51 a level 60 character has.
const TALENT_TREE_MAX: u64 = 51;

/// How many history entries the page shows.
const HISTORY_SHOWN: usize = 60;

#[derive(Deserialize)]
struct PagePath {
    page: String,
}

/// The renders of a character the squad may see, newest first: the ones kept since it added
/// the character, and the newest, which is how the character looks now.
fn visible_renders(renders: Vec<db::Render>, added_at: i64) -> Vec<db::Render> {
    renders
        .into_iter()
        .enumerate()
        .filter(|(i, r)| *i == 0 || r.fetched_at >= added_at)
        .map(|(_, r)| r)
        .collect()
}

/// A character's page. It shows only what happened since the squad added the character:
/// what came before was seen because some other squad had it, and isn't this squad's to know.
async fn character_page(
    State(state): State<AppState>,
    nav: Nav,
    CanView(access): CanView,
    Path(path): Path<PagePath>,
) -> Result<CharacterPage> {
    let squad = &access.squad;
    let now = db::now();
    let (character, mut m) = character_of(&state, squad, &path.page, now).await?;
    let week_ago = now - CHANGES_DAYS * 86_400;
    let then = db::levels_since(&state.db, &squad.id, week_ago)
        .await?
        .get(&character.id)
        .copied();
    m.level_gain = m
        .profile
        .level
        .zip(then)
        .map(|(now, then)| now.saturating_sub(then))
        .filter(|gain| *gain > 0);
    let (mut doll, professions, talents) = sheet(&m.profile);
    let kept = db::character_snapshots(&state.db, character.region, &character.key).await?;
    let (history, history_earlier) = history_view(&kept, (character.added_at, &squad.name), now);
    let entries = zesquad_core::history::history(
        &kept.levels,
        &kept.equipment,
        &kept.professions,
        character.added_at,
    );
    let new = zesquad_core::history::new_since(&entries, week_ago);
    dress(&state, &character, &m.profile, &mut doll, &new).await?;
    let summary = zesquad_core::history::summarise(&entries);
    let since = SinceView {
        added: day(character.added_at, now),
        levels: level_at(&kept.levels, character.added_at)
            .zip(m.profile.level)
            .filter(|(from, to)| to > from),
        new_items: summary.new_items,
        crafts: summary
            .crafts
            .iter()
            .map(|c| match c.step {
                zesquad_core::armory::CraftStep::Mastered => format!("Mastered {}", c.profession),
                zesquad_core::armory::CraftStep::Rank(rank) => {
                    format!("{rank} {}", c.profession)
                }
            })
            .collect(),
    };
    let base = character_path(&squad.id, &m.page_id);
    let renders = db::renders(&state.db, character.region, &character.key).await?;
    let visible = visible_renders(renders, character.added_at);
    let newest = visible.first().map(|r| r.id);
    let looks: Vec<LookView> = visible
        .into_iter()
        .map(|r| LookView {
            url: format!("{base}/looks/{}.png", r.id),
            caption: [
                r.level.map(|l| format!("Level {l}")),
                Some(day(r.fetched_at, now)),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · "),
        })
        .collect();
    let link = nav.link(&base);
    let card = (squad.visibility != Visibility::Private)
        .then(|| {
            let shown = character_card_of(&m, &squad.name, None);
            let v = character_card_digest(&shown, newest);
            nav.card(
                &format!("{base}/card.png?v={v}"),
                format!("{}: {}", shown.name, shown.headline),
            )
        })
        .flatten();

    Ok(CharacterPage {
        nav,
        squad_id: squad.id.clone(),
        squad_name: squad.name.clone(),
        private: squad.visibility == Visibility::Private,
        m,
        doll,
        professions,
        talents,
        history,
        history_earlier,
        link,
        since,
        looks,
        card,
    })
}

/// Fills in the sheet's icons, tooltips and new-item marks (`new`: ids first worn lately).
async fn dress(
    state: &AppState,
    character: &db::CharacterRef,
    profile: &Profile,
    doll: &mut [Vec<SlotView>; 3],
    new: &std::collections::HashSet<u64>,
) -> Result<()> {
    let worn: Vec<u64> = profile.gear.iter().filter_map(|i| i.id).collect();
    let icons = db::item_icons(&state.db, &worn).await?;
    let mut tips = db::armory_document(
        &state.db,
        character.region,
        &character.key,
        zesquad_core::armory::Endpoint::Equipment,
    )
    .await?
    .map_or_else(Vec::new, |doc| zesquad_core::armory::item_tips(&doc));
    for slot in doll.iter_mut().flatten() {
        if slot.item.is_some() {
            slot.tip = tips
                .iter()
                .position(|(s, _)| s == slot.slot)
                .map(|i| tips.swap_remove(i).1);
        }
        if let Some(id) = slot.item.as_ref().and_then(|i| i.id) {
            slot.icon = icons.get(&id).map(|icon| items::icon_url(Some(*icon), 36));
            slot.new = new.contains(&id);
        }
    }
    Ok(())
}

/// Squad `squad`'s character on page `page`, as its page shows it.
async fn character_of(
    state: &AppState,
    squad: &db::Squad,
    page: &str,
    now: i64,
) -> Result<(db::CharacterRef, MemberView)> {
    let character = db::character_by_page(&state.db, &squad.id, page)
        .await?
        .ok_or(AppError::NotFound)?;
    let member = db::members(&state.db, &state.armory_cache, &squad.id)
        .await?
        .into_iter()
        .find(|m| m.id == character.id)
        .ok_or(AppError::NotFound)?;
    let colours = Colours(db::tag_colours(&state.db, &squad.id).await?);
    let m = MemberView::new(
        member,
        now,
        &colours,
        state.armory_enabled.then_some(character.region),
    );
    Ok((character, m))
}

/// The character's level at `at`: the last one seen before then, or else the first seen from
/// then on (a character is added before its first fetch).
fn level_at(levels: &[(i64, u64)], at: i64) -> Option<u64> {
    // Seconds are coarse: a refresh in the second it was added comes after, as in
    // `db::levels_since`.
    levels
        .iter()
        .rev()
        .find(|(seen, _)| *seen < at)
        .or_else(|| levels.iter().find(|(seen, _)| *seen >= at))
        .map(|(_, level)| *level)
}

/// The character sheet, profession bars and talent bars of a profile.
fn sheet(profile: &Profile) -> ([Vec<SlotView>; 3], Vec<ProfessionView>, Vec<TalentView>) {
    use zesquad_core::armory::{ARTISAN_MAX, doll, rank};

    let doll = doll(&profile.gear).map(|column| {
        column
            .into_iter()
            .map(|(slot, item)| SlotView {
                slot,
                item: item.cloned(),
                icon: None,
                new: false,
                tip: None,
            })
            .collect()
    });
    let pct = |n: u64, of: u64| (n.min(of) * 100).checked_div(of).unwrap_or_default();
    let professions = profile
        .professions
        .iter()
        .map(|p| ProfessionView {
            name: p.name.clone(),
            skill: p.skill,
            max: p.max,
            rank: rank(p.max).unwrap_or_default(),
            skill_pct: pct(p.skill, ARTISAN_MAX),
            max_pct: pct(p.max, ARTISAN_MAX),
        })
        .collect();
    let talents = profile
        .talent_trees
        .iter()
        .map(|t| TalentView {
            tree: t.name.clone(),
            points: t.points,
            pct: pct(t.points, TALENT_TREE_MAX),
            taken: t.talents.clone(),
        })
        .collect();
    (doll, professions, talents)
}

/// The newest [`HISTORY_SHOWN`] events of the snapshots since the squad added the character
/// (`added`: when, and the squad's name), ending with its adding.
/// Also how many older events were left out; the adding is always shown, last. A day's
/// entries say the day once.
fn history_view(
    kept: &db::CharacterSnapshots,
    added: (i64, &str),
    now: i64,
) -> (Vec<EntryView>, usize) {
    use zesquad_core::armory::CraftStep;
    use zesquad_core::history::{Event, history};

    let mut entries: Vec<(i64, EntryView)> =
        history(&kept.levels, &kept.equipment, &kept.professions, added.0)
            .into_iter()
            .map(|entry| {
                let (kind, text, gear) = match entry.event {
                    Event::Levelled { level } => {
                        ("level", format!("Reached level {level}"), Vec::new())
                    }
                    Event::Geared { gear } => ("gear", "Put on".to_owned(), gear),
                    Event::Crafted { craft } => (
                        "craft",
                        match craft.step {
                            CraftStep::Mastered => format!("Mastered {}", craft.profession),
                            CraftStep::Rank(rank) => format!("{rank} in {}", craft.profession),
                        },
                        Vec::new(),
                    ),
                };
                let when = day(entry.at, now);
                (
                    entry.at,
                    EntryView {
                        when,
                        kind,
                        text,
                        gear,
                    },
                )
            })
            .collect();
    entries.push((
        added.0,
        EntryView {
            when: day(added.0, now),
            kind: "join",
            text: match level_at(&kept.levels, added.0) {
                Some(level) => format!("Added to {} at level {level}", added.1),
                None => format!("Added to {}", added.1),
            },
            gear: Vec::new(),
        },
    ));
    // Stable, so at the same time the order `history` gave stays.
    entries.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    let earlier = entries.len().saturating_sub(HISTORY_SHOWN);
    if earlier > 0 {
        // The adding is the oldest; keep it, as where the story starts.
        let join = entries.pop();
        entries.truncate(HISTORY_SHOWN - 1);
        entries.extend(join);
    }
    let mut shown: Vec<EntryView> = entries.into_iter().map(|(_, e)| e).collect();
    let mut day_before = String::new();
    for e in &mut shown {
        if e.when == day_before {
            e.when.clear();
        } else {
            day_before.clone_from(&e.when);
        }
    }
    (shown, earlier)
}

#[derive(Deserialize)]
struct LookPath {
    page: String,
    look: String,
}

/// A kept render of a character, as a PNG. It never changes, so browsers keep it.
async fn character_look(
    State(state): State<AppState>,
    CanView(access): CanView,
    Path(path): Path<LookPath>,
) -> Result<Response> {
    let look = path
        .look
        .strip_suffix(".png")
        .and_then(|id| id.parse::<i64>().ok())
        .ok_or(AppError::NotFound)?;
    let character = db::character_by_page(&state.db, &access.squad.id, &path.page)
        .await?
        .ok_or(AppError::NotFound)?;
    let renders = db::renders(&state.db, character.region, &character.key).await?;
    if !visible_renders(renders, character.added_at)
        .iter()
        .any(|r| r.id == look)
    {
        return Err(AppError::NotFound);
    }
    let png = db::render_png(&state.db, character.region, &character.key, Some(look))
        .await?
        .ok_or(AppError::NotFound)?;
    Ok((
        [
            (header::CONTENT_TYPE, "image/png"),
            (
                header::CACHE_CONTROL,
                "private, max-age=31536000, immutable",
            ),
        ],
        png,
    )
        .into_response())
}

// ---- auction prices ----

#[derive(Template, WebTemplate)]
#[template(path = "auctions.html")]
struct AuctionsPage {
    nav: Nav,
    enabled: bool,
    /// What was searched for and found; `None` shows the overview.
    results: Option<PriceSearch>,
    /// The market overview, when nothing was searched.
    overview: Option<Overview>,
    houses: Vec<HouseView>,
    /// Houses whose last check failed, said even with the collecting details folded away.
    failing: usize,
    items: db::ItemCounts,
    /// The overview's filters, sent with a search so its way back keeps them.
    keep: Vec<(&'static str, String)>,
}

/// Items found by name and their prices in every house followed, as the auctions page and an
/// item's page show them.
struct PriceSearch {
    /// What was searched for, tidied.
    query: String,
    /// More items matched than are shown.
    more: bool,
    regions: Vec<RegionPrices>,
    /// The price lines' width and height.
    spark: (f64, f64),
    /// The market overview, filtered as the search was made from it.
    back: String,
    /// With nothing found: a shorter search that finds something, and its link.
    shorter: Option<(String, String)>,
    /// Which houses lead each table and why, when a filter or a house picked them: `The
    /// Horde PvP house first, as you were looking at it.`
    led: Option<String>,
}

/// The houses a search's tables lead with: a region's first, its houses in a scope first
/// among them, and the sentence saying so.
struct Lead {
    region: Region,
    scope: auctions::Scope,
    why: Option<String>,
}

impl Lead {
    /// As the overview a search was made from is filtered.
    fn filtered(region: Region, scope: auctions::Scope) -> Self {
        let why = (scope.faction.is_some() || scope.pool.is_some()).then(|| {
            let houses = scope.houses();
            let mut first = houses.chars();
            let houses = first.next().map_or_else(String::new, |c| {
                c.to_uppercase().chain(first).collect::<String>()
            });
            format!("{houses} first, as the overview is filtered.")
        });
        Self { region, scope, why }
    }

    /// The house an item's page was on.
    fn house(house: auctions::House) -> Self {
        Self {
            region: house.region,
            scope: auctions::Scope {
                faction: Some(house.faction),
                pool: Some(house.pool),
            },
            why: Some(format!(
                "The {} house first, as you were looking at it.",
                house.label()
            )),
        }
    }
}

impl PriceSearch {
    /// Whether nothing was found.
    fn is_empty(&self) -> bool {
        self.regions.iter().all(|r| r.rows.is_empty())
    }

    /// Offers the first shorter search ([`items::shorter`]) that finds something, linked by
    /// `href`, when nothing was found.
    async fn offer_shorter(
        mut self,
        db: &SqlitePool,
        href: impl Fn(&str) -> String,
    ) -> anyhow::Result<Self> {
        if !self.is_empty() {
            return Ok(self);
        }
        for shorter in items::shorter(&self.query) {
            let (found, _) = db::search_items(db, &shorter, 1).await?;
            if !found.is_empty() {
                let link = href(&shorter);
                self.shorter = Some((shorter, link));
                break;
            }
        }
        Ok(self)
    }
}

/// `region` and `scope` as the fields of a form: what [`scope_query`] puts in a link.
fn scope_fields(region: Region, scope: auctions::Scope) -> Vec<(&'static str, String)> {
    [
        ("region", Some(region.as_str().to_owned())),
        ("faction", scope.faction.map(|f| f.slug().to_owned())),
        ("ruleset", scope.pool.map(|p| p.slug().to_owned())),
    ]
    .into_iter()
    .filter_map(|(k, v)| Some((k, v?)))
    .collect()
}

/// A followed house and how collecting its prices is going.
struct HouseView {
    region: Region,
    id: u32,
    label: String,
    checked: Option<String>,
    error: Option<String>,
    snapshots: i64,
    since: Option<String>,
    last_items: i64,
}

/// Items' prices in one region's houses: a row per item, a cell per house.
struct RegionPrices {
    region: Region,
    houses: Vec<auctions::House>,
    /// Whether each house leads (see [`Lead`]), in the houses' order.
    leads: Vec<bool>,
    rows: Vec<PriceRow>,
}

struct PriceRow {
    name: String,
    /// The item's page, on this region.
    link: String,
    /// For the `q-<quality>` class; empty when unknown.
    quality: String,
    /// Its icon's URL; the unknown item's when it has none.
    icon: String,
    /// What a vendor pays for one; `None` when it can't be sold or isn't known.
    vendor: Option<Money>,
    cells: Vec<Option<PriceCell>>,
}

#[derive(Deserialize)]
struct AuctionsQuery {
    q: Option<String>,
    /// The overview's region; the default region when missing or unknown.
    region: Option<String>,
    /// The overview's faction and ruleset (see [`auctions::Scope::parse`]); all when missing.
    faction: Option<String>,
    ruleset: Option<String>,
    /// The overview list to show all its rows of (an [`OverviewList`]'s key).
    more: Option<String>,
}

/// Search results shown at most.
const SEARCH_RESULTS: u32 = 20;
/// Icons are shown at 18 pixels; this size is twice that, sharp on high-density screens.
const ICON_SIZE: u32 = 36;

struct PriceCell {
    /// The latest snapshot's median; what a craft sells for, its cheapest listing.
    now: Money,
    /// The lowest and highest median, when they differ.
    range: Option<(Money, Money)>,
    /// For the tooltip.
    summary: String,
    line: Option<Sparkline>,
    /// Units sold a day, estimated (`≈3`, `<1`); `None` until enough was compared.
    sold: Option<String>,
}

/// How far back the price lines go.
const PRICE_DAYS: i64 = 7;
/// The price lines' size in pixels, and how far their ends stay from the edges.
const SPARK_WIDTH: f64 = 96.0;
const SPARK_HEIGHT: f64 = 24.0;
const SPARK_PAD: f64 = 3.0;

async fn auctions_page(
    State(state): State<AppState>,
    nav: Nav,
    headers: HeaderMap,
    Query(query): Query<AuctionsQuery>,
) -> Result<AuctionsPage> {
    let now = db::now();
    let since = now - PRICE_DAYS * auctions::DAY;
    let search = query.q.as_deref().and_then(items::search);
    let region = overview_region(query.region.as_deref(), state.default_region);
    let scope = auctions::Scope::parse(query.faction.as_deref(), query.ruleset.as_deref());
    let (found, more, overview) = if let Some(search) = &search {
        let (found, more) = db::search_items(&state.db, search, SEARCH_RESULTS).await?;
        (found, more, None)
    } else {
        (
            Vec::new(),
            false,
            Some(
                overview(
                    &state.db,
                    (region, scope),
                    (auction_pages::remembered(&headers), query.more.as_deref()),
                    now,
                )
                .await?,
            ),
        )
    };
    let ids: Vec<u32> = found.iter().map(|f| f.id).collect();
    let (prices, item_counts) = tokio::try_join!(
        all_prices(&state.db, &ids, since),
        db::item_counts(&state.db),
    )?;
    let houses: Vec<HouseView> = prices
        .iter()
        .map(|HousePrices { house, status, .. }| HouseView {
            region: house.region,
            id: house.id,
            label: house.label(),
            checked: status.checked_at.map(|at| ago(now - at)),
            error: status.error.clone(),
            snapshots: status.snapshots,
            since: status.first_at.map(|at| ago(now - at)),
            last_items: status.last_items,
        })
        .collect();
    let results = match search {
        Some(query) => Some(
            PriceSearch {
                query,
                more,
                regions: region_prices(
                    &found,
                    &prices,
                    (since, now),
                    &Lead::filtered(region, scope),
                    region_link,
                ),
                spark: (SPARK_WIDTH, SPARK_HEIGHT),
                back: overview_href(region, scope),
                shorter: None,
                led: Lead::filtered(region, scope).why,
            }
            .offer_shorter(&state.db, |q| {
                format!(
                    "/auctions?q={}&{}",
                    urlencode(q),
                    scope_query(region, scope)
                )
            })
            .await?,
        ),
        None => None,
    };
    Ok(AuctionsPage {
        nav,
        enabled: state.auctions_enabled,
        results,
        overview,
        failing: houses.iter().filter(|h| h.error.is_some()).count(),
        houses,
        items: item_counts,
        keep: scope_fields(region, scope),
    })
}

/// Items whose names match `query`, and their prices over the last [`PRICE_DAYS`], led by
/// `lead`'s houses; `back` is the overview to lead back to, `href` links another search.
async fn price_search(
    db: &SqlitePool,
    (query, lead): (String, Lead),
    (back, href): (String, impl Fn(&str) -> String),
    now: i64,
) -> anyhow::Result<PriceSearch> {
    let since = now - PRICE_DAYS * auctions::DAY;
    let (found, more) = db::search_items(db, &query, SEARCH_RESULTS).await?;
    let ids: Vec<u32> = found.iter().map(|f| f.id).collect();
    let prices = all_prices(db, &ids, since).await?;
    PriceSearch {
        query,
        more,
        regions: region_prices(&found, &prices, (since, now), &lead, region_link),
        spark: (SPARK_WIDTH, SPARK_HEIGHT),
        back,
        shorter: None,
        led: lead.why,
    }
    .offer_shorter(db, href)
    .await
}

/// The `found` items' prices, a table per region with a cell per house, over `window`:
/// `lead`'s region first, and its houses first in their table.
fn region_prices(
    found: &[db::FoundItem],
    prices: &[HousePrices],
    window: (i64, i64),
    lead: &Lead,
    link: impl Fn(u32, Region) -> String,
) -> Vec<RegionPrices> {
    let leads = |h: &auctions::House| h.region == lead.region && lead.scope.contains(*h);
    let mut ordered: Vec<&HousePrices> = prices.iter().collect();
    // Stable: otherwise as followed.
    ordered.sort_by_key(|p| (p.house.region != lead.region, !leads(&p.house)));
    let mut regions: Vec<RegionPrices> = Vec::new();
    for HousePrices {
        house,
        series,
        sold,
        ..
    } in ordered
    {
        if regions.last().is_none_or(|r| r.region != house.region) {
            regions.push(RegionPrices {
                region: house.region,
                houses: Vec::new(),
                leads: Vec::new(),
                rows: found
                    .iter()
                    .map(|f| PriceRow {
                        name: f.name.clone(),
                        link: link(f.id, house.region),
                        quality: items::quality_class(&f.quality),
                        icon: items::icon_url(f.icon, ICON_SIZE),
                        vendor: f.vendor().map(Money::from_copper),
                        cells: Vec::new(),
                    })
                    .collect(),
            });
        }
        let Some(region) = regions.last_mut() else {
            continue;
        };
        region.houses.push(*house);
        region.leads.push(leads(house));
        for (row, f) in region.rows.iter_mut().zip(found) {
            row.cells.push(price_cell(f.id, series, sold, window));
        }
    }
    regions
}

/// An item's page on `region`, as a search links it.
fn region_link(item: u32, region: Region) -> String {
    format!("/auctions/items/{item}?region={}", region.as_str())
}

/// How many houses [`all_prices`] queries at once, each with three queries side by side:
/// twelve connections at most, of the pool's ten by default, so some wait rather than all.
const HOUSES_AT_ONCE: usize = 4;

/// How many searches read prices at once, of everyone's; the rest wait their turn. Each reads
/// thousands of prices, so more at once don't finish sooner, they only leave no connection for
/// the other pages.
static SEARCHES: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);

/// What the auctions page shows of one house: how collecting is going, and the prices and
/// sales of the items searched for since `since`.
struct HousePrices {
    house: auctions::House,
    status: db::HouseStatus,
    series: Vec<db::PricePoint>,
    sold: sales::Sales,
}

/// [`HousePrices`] for every house followed, in order. Houses' queries go side by side, each on
/// its own connection: one after another they added up to most of a page's time. A few houses
/// at a time, so one page load leaves connections for the sync's writes and other pages, and
/// with `items` only a few searches at a time (see [`SEARCHES`]).
async fn all_prices(
    db: &SqlitePool,
    items: &[u32],
    since: i64,
) -> anyhow::Result<Vec<HousePrices>> {
    let _turn = match items {
        [] => None,
        _ => Some(SEARCHES.acquire().await?),
    };
    futures_util::stream::iter(
        auctions::followed().map(|house| house_prices(db, house, items, since)),
    )
    .buffered(HOUSES_AT_ONCE)
    .try_collect()
    .await
}

/// [`HousePrices`] for `house`, its queries all at once.
async fn house_prices(
    db: &SqlitePool,
    house: auctions::House,
    items: &[u32],
    since: i64,
) -> anyhow::Result<HousePrices> {
    let (status, prices) = tokio::try_join!(
        db::house_status(db, house.region, house.id),
        house_series(db, house, items, since),
    )?;
    Ok(HousePrices { status, ..prices })
}

/// [`HousePrices`] for `house` without how collecting it is going (left at its default), for
/// pages that don't show it.
async fn house_series(
    db: &SqlitePool,
    house: auctions::House,
    items: &[u32],
    since: i64,
) -> anyhow::Result<HousePrices> {
    let (region, id) = (house.region, house.id);
    let sold = async {
        if items.is_empty() {
            Ok(sales::Sales::default())
        } else {
            db::sales_since(db, region, id, Some(items), since).await
        }
    };
    let (series, sold) = tokio::try_join!(db::price_series(db, region, id, items, since), sold)?;
    Ok(HousePrices {
        house,
        status: db::HouseStatus::default(),
        series,
        sold,
    })
}

/// An item's cell in one house: its prices from `series` and its sales from `sold`, over
/// `(since, now)`. `None` when it wasn't on sale.
fn price_cell(
    item: u32,
    series: &[db::PricePoint],
    sold: &sales::Sales,
    (since, now): (i64, i64),
) -> Option<PriceCell> {
    let points: Vec<(i64, u64)> = series
        .iter()
        .filter(|p| p.item == item)
        .map(|p| (p.at, p.median))
        .collect();
    let per_day = (sold.seconds >= market::MIN_COMPARED)
        .then(|| {
            let units = sold
                .items
                .iter()
                .find(|s| s.item == item)
                .map_or(0, |s| s.sold);
            sales::per_day(units, sold.seconds).map(sales::rate)
        })
        .flatten();
    let r = pricing::range(points.iter().map(|&(_, median)| median))?;
    let &(_, latest) = points.last()?;
    Some(PriceCell {
        now: Money::from_copper(latest),
        range: (r.min < r.max).then(|| (Money::brief(r.min), Money::brief(r.max))),
        summary: format!(
            "{PRICE_DAYS} days: average {}, lowest {}, highest {}, {} snapshots{}",
            auctions::money(r.avg),
            auctions::money(r.min),
            auctions::money(r.max),
            r.count,
            per_day
                .as_ref()
                .map_or_else(String::new, |n| format!(", about {n} sold a day")),
        ),
        // One point is a dot, not a line.
        line: (points.len() > 1)
            .then(|| sparkline(&points, since, now, SPARK_WIDTH, SPARK_HEIGHT, SPARK_PAD))
            .flatten(),
        sold: per_day.map(estimated),
    })
}

/// A [`sales::rate`] as the estimate it is: `≈3`, but `<1`, which is already a bound.
fn estimated(rate: String) -> String {
    if rate.starts_with('<') {
        rate
    } else {
        format!("≈{rate}")
    }
}

/// [`price_cell`] for what a craft sells for: led by `sells_for`, the price its profit is
/// worked out from, over the typical price's line, range and sales. `None` when it isn't on
/// sale now, however recently it was.
fn sells_cell(
    sells_for: Option<u64>,
    item: u32,
    series: &[db::PricePoint],
    sold: &sales::Sales,
    span: (i64, i64),
) -> Option<PriceCell> {
    let now = Money::from_copper(sells_for?);
    let cell = price_cell(item, series, sold, span)?;
    Some(PriceCell {
        now,
        summary: format!("Typical price over {}", cell.summary),
        ..cell
    })
}

// ---- one item ----

#[derive(Template, WebTemplate)]
#[template(path = "auction_item.html")]
struct ItemPage {
    nav: Nav,
    head: ItemHead,
    /// What a link to the page previews as.
    preview: Preview,
    /// Region, house and resolution, each a row of choices.
    filters: Vec<ItemFilter>,
    stats: Vec<Stat>,
    chart: Option<ItemChart>,
    /// What the chart covers, for people.
    span: String,
    /// What to list it at, from what's on sale now and how it sells.
    selling: Listed,
    /// What crafting it costs, when its recipe is one priced.
    crafting: Option<Crafting>,
    /// Its hours of the day over the snapshots kept; `None` when there are too few, or its
    /// market is `thin`.
    hours: Option<HoursChart>,
    /// Whether its market here is thin (see [`market::thin`]).
    thin: bool,
    /// The clock those hours are read on, in full.
    zone: String,
    /// Whether that clock is a guess (realm time), not picked or known from the browser: the
    /// page's script then reloads it once it has told the server the browser's.
    zone_guessed: bool,
    /// The item now in every house followed.
    houses: Vec<HouseNow>,
}

/// An item's page while searching from it: its head, then what was found in place of the rest.
#[derive(Template, WebTemplate)]
#[template(path = "auction_item_search.html")]
struct ItemSearchPage {
    nav: Nav,
    head: ItemHead,
    found: PriceSearch,
}

/// The top of an item's page, kept while searching from it.
struct ItemHead {
    id: u32,
    name: String,
    /// For the `q-<quality>` class; empty when unknown.
    quality: String,
    icon: String,
    vendor: Option<Money>,
    wowhead: String,
    /// The house shown, for people: `Europe · Horde PvP`.
    place: String,
    /// The page's choices (region, house, candles, clock), sent with a search so emptying it
    /// comes back to the same view.
    keep: Vec<(&'static str, String)>,
    /// What was searched for; empty when nothing was.
    query: String,
    /// The overview the crumbs lead back to: the item's region, filtered as it was opened.
    back: String,
}

impl ItemHead {
    /// The item's page as it is, without the search: where a search's way back leads.
    fn here(&self) -> String {
        let query: Vec<String> = self
            .keep
            .iter()
            .map(|(k, v)| format!("{k}={}", urlencode(v)))
            .collect();
        format!("/auctions/items/{}?{}", self.id, query.join("&"))
    }
}

/// A row of choices, like the overview's [`Filter`] but with labels made on the fly.
struct ItemFilter {
    label: &'static str,
    choices: Vec<ItemChoice>,
}

struct ItemChoice {
    label: String,
    href: String,
    on: bool,
}

/// A figure above the chart.
struct Stat {
    label: &'static str,
    money: Option<Money>,
    text: String,
    /// `up`, `down`, `thin` (a change in a thin market, muted) or empty.
    class: &'static str,
    /// What the figure is, in a few words, when its label alone doesn't say; may be empty.
    about: &'static str,
    /// Small print under it, such as when the figure is from, in parts it breaks between;
    /// may be empty.
    note: Vec<String>,
}

/// A chart laid out at one size, with the room its labels take: `C` the chart, `S` its size.
struct Drawn<C, S> {
    c: C,
    size: S,
    /// The whole drawing, the labels included.
    width: f64,
    height: f64,
    /// Where the labels right of the plot start.
    label_x: f64,
}

/// The candles laid out, with what the page needs to draw them: wide, and narrower for a
/// phone, where the wide one's labels would shrink past reading.
struct ItemChart {
    wide: Drawn<candles::Chart, candles::Size>,
    narrow: Drawn<candles::Chart, candles::Size>,
    /// The supply and volume panes' tops, short: `1.2k on sale`, `35 sold`.
    on_sale: String,
    sold: String,
    /// Each candle's tooltip, in the bars' order.
    tips: Vec<String>,
    /// The last [`FIGURE_CANDLES`] candles' figures as a table, newest first.
    figures: Vec<CandleFigures>,
    /// Candles in all.
    candles: usize,
}

/// A candle's figures, for the table under the chart: what its tooltip says, for keyboards,
/// touch and screen readers.
struct CandleFigures {
    /// When it starts, UTC: `Tue 24 Nov 14:00`.
    when: String,
    open: Money,
    high: Money,
    low: Money,
    close: Money,
    lowest: Money,
    on_sale: u64,
    sold: u64,
}

/// Candles in the figures table: a day of hourly ones.
const FIGURE_CANDLES: usize = 24;

/// An hour of the day's figures, for the table under the time of day chart.
struct HourFigures {
    /// `04:00`.
    hour: String,
    /// The lowest listing's and the median's distance from the 24 hours around them, with
    /// their middle half: `−20%`, `−22% to −18%`; `–` and empty with too few days.
    lowest: (String, String),
    median: (String, String),
    on_sale: String,
    sold: String,
    house_sold: String,
}

/// The listing panel, for what's on sale now.
enum Listed {
    Priced(Selling),
    /// Not on sale in the house, or its dump can't be read: nothing to price against.
    NotOnSale,
    /// Gear, from the items dump: buyers pick those one by one, not cheapest first as the
    /// pricing reasons, so there's no price to suggest; only what's on sale and gone.
    Gear(Gear),
}

impl Listed {
    fn priced(&self) -> Option<&Selling> {
        match self {
            Self::Priced(s) => Some(s),
            Self::NotOnSale | Self::Gear(_) => None,
        }
    }

    fn gear(&self) -> Option<&Gear> {
        match self {
            Self::Gear(g) => Some(g),
            Self::Priced(_) | Self::NotOnSale => None,
        }
    }
}

/// What the listing panel shows of gear: the cheapest on sale, and what auctions that went
/// asked.
struct Gear {
    /// The cheapest few buyouts on sale now, cheapest first.
    cheapest: Vec<Money>,
    /// Auctions on sale besides those, bid-only ones included.
    more: usize,
    /// How old the listings are: `25 minutes ago`.
    taken: String,
    /// The middle half of what most hours' gone auctions asked (bought or cancelled), over
    /// the two weeks kept; `None` with too few.
    gone: Option<(Money, Money)>,
}

/// Gear's cheapest buyouts shown.
const GEAR_CHEAPEST: usize = 5;
/// Hours with an auction gone that gear's range needs: fewer is one seller's whim.
const GEAR_GONE_MIN: usize = 4;

/// What to list an item at ([`zesquad_core::pricing`]): the three prices, and the cheapest of
/// what's on sale now as a ladder.
struct Selling {
    picks: Vec<Pick>,
    rows: Vec<LadderLine>,
    /// Units on sale dearer than the rows shown.
    more: u64,
    /// Units bought a day, as estimated; `None` when too little was compared.
    per_day: Option<String>,
    /// How old the listings are: `25 minutes ago`.
    taken: String,
    /// Why fewer than three prices are picked, when they are.
    fewer: Option<String>,
}

/// What crafting the item costs and makes, for the few recipes priced
/// ([`zesquad_core::crafting`]), at the house's lowest listings now.
struct Crafting {
    /// `Alchemy 40`.
    skill: String,
    makes: u64,
    rows: Vec<ReagentRow>,
    cost: Option<Money>,
    sells_for: Option<Money>,
    /// Buying the reagents here and selling the product.
    buying: Option<Figure>,
    /// Crafting from your own reagents instead of selling them.
    own: Option<Figure>,
}

struct ReagentRow {
    name: String,
    /// For the `q-<quality>` class; empty when unknown.
    quality: String,
    icon: String,
    href: String,
    count: u64,
    /// Where the price is from: `cheapest on sale` or `vendor`.
    from: &'static str,
    each: Option<Money>,
    total: Option<Money>,
}

struct Pick {
    label: &'static str,
    money: Money,
    why: String,
    vendor_better: bool,
}

struct LadderRow {
    money: Money,
    units: u64,
    below: u64,
    /// How long buyers take to get through the units under it; empty when unknown.
    wait: String,
    /// The picks that join this step, at its front.
    picks: String,
}

/// A line of the ladder: a step, or the steps left out between two shown.
enum LadderLine {
    Step(LadderRow),
    Gap {
        /// Units on sale in the steps left out.
        units: u64,
        from: Money,
        to: Money,
    },
}

/// Rows of the ladder always shown; past them, only the picks' steps, with gaps between.
const LADDER_HEAD: usize = 10;

/// An item's hours of the day laid out: the band chart and the heatmap, with their
/// tooltips.
struct HoursChart {
    /// The band chart, wide and for a phone.
    band: Option<(
        Drawn<time_of_day::BandChart, time_of_day::Size>,
        Drawn<time_of_day::BandChart, time_of_day::Size>,
    )>,
    /// The sold pane's tops, short: `12 sold/h`, `house 294k/h`; empty when nothing sold.
    sold: String,
    house: String,
    /// Each hour's tooltip, midnight first.
    tips: Vec<String>,
    /// Each hour's figures as a table, midnight first.
    hour_figures: Vec<HourFigures>,
    /// The heatmap, wide and for a phone; its size is the room left of it for the days.
    heat: Option<(
        Drawn<time_of_day::Heatmap, f64>,
        Drawn<time_of_day::Heatmap, f64>,
    )>,
    /// Each cell's tooltip, in the cells' order.
    heat_tips: Vec<String>,
    /// The heatmap as a table: a row a day (its label and each hour's percentage, empty
    /// where nothing was measured), oldest first.
    heat_figures: Vec<(String, Vec<String>)>,
    /// The heatmap's scale, both ways: `±10%`.
    heat_scale: String,
}

struct HouseNow {
    region: &'static str,
    label: String,
    faction: &'static str,
    href: String,
    on: bool,
    /// Its median, lowest listing and units on sale in its latest snapshot, and how long
    /// ago that was taken; `None` when none are on sale.
    now: Option<(Money, Money, u64, String)>,
}

#[derive(Deserialize)]
struct ItemQuery {
    region: Option<String>,
    house: Option<u32>,
    res: Option<String>,
    tz: Option<String>,
    /// Items searched for from the page, shown in place of the item.
    q: Option<String>,
    /// The overview's filters it was opened from: without a house, the page opens on the
    /// house with the most on sale among those, and its crumbs lead back to them.
    faction: Option<String>,
    ruleset: Option<String>,
}

const CHART_SIZE: candles::Size = candles::Size {
    plot_w: 720.0,
    price_h: 260.0,
    gap: 20.0,
    supply_h: 56.0,
    volume_h: 56.0,
};
/// Room right of the plot for the price labels, and under it for the times.
const CHART_LABELS_W: f64 = 76.0;
const CHART_LABELS_H: f64 = 22.0;
/// The charts for a phone: a narrower plot, so the same labels come out larger when it's
/// scaled to the screen, with room for them a size up (`.narrow` in the stylesheet).
const NARROW_CHART_SIZE: candles::Size = candles::Size {
    plot_w: 320.0,
    price_h: 170.0,
    gap: 16.0,
    supply_h: 40.0,
    volume_h: 40.0,
};
const NARROW_HOURS_SIZE: time_of_day::Size = time_of_day::Size {
    plot_w: 320.0,
    price_h: 150.0,
    gap: 16.0,
    sold_h: 44.0,
};
const NARROW_LABELS_W: f64 = 84.0;
const NARROW_LABELS_H: f64 = 24.0;
const NARROW_HEAT_ROW_H: f64 = 17.0;
const NARROW_HEAT_LABELS_W: f64 = 72.0;

const HOURS_SIZE: time_of_day::Size = time_of_day::Size {
    plot_w: 720.0,
    price_h: 200.0,
    gap: 20.0,
    sold_h: 64.0,
};
/// A heatmap row's height, and the room left of it for the days.
const HEAT_ROW_H: f64 = 20.0;
const HEAT_LABELS_W: f64 = 76.0;

/// How much longer ago than a change says its first price may be: enough for the snapshot
/// before, or a few missed ones. Older than that and there's no change to show.
const CHANGE_SLACK: i64 = 6 * 3_600;
/// How far before the last snapshot an item page reads prices for its tiles: the longest
/// change (7 days).
const TILE_REACH: i64 = 7 * auctions::DAY + CHANGE_SLACK;

/// The cookie the page's script keeps the browser's time zone in (`static/time-zone.js`).
const TZ_COOKIE: &str = "zesquad_tz";

/// Hours of the day are read over the snapshots kept.
const HOURS_DAYS: i64 = crate::auctions::KEEP_DAYS;

/// The clock an item page reads hours on.
struct Clock {
    zone: Zone,
    /// Picked on the page (`?tz=`), kept in its links.
    picked: Option<Zone>,
    /// The browser's, from the cookie.
    browser: Option<Zone>,
}

impl Clock {
    /// The one picked, else the browser's, else the house's realm time.
    fn new(tz: Option<&str>, headers: &HeaderMap, region: Region) -> Self {
        let picked = tz.and_then(Zone::get);
        let browser = crate::auth::cookie(headers, TZ_COOKIE).and_then(Zone::get);
        let zone = picked
            .clone()
            .or_else(|| browser.clone())
            .unwrap_or_else(|| Zone::realm(region));
        Self {
            zone,
            picked,
            browser,
        }
    }
}

/// The item page's link for a house and resolution, and the clock its hours are read on when
/// one was picked.
fn item_href(
    item: u32,
    house: auctions::House,
    res: candles::Resolution,
    zone: Option<&Zone>,
) -> String {
    let mut href = format!(
        "/auctions/items/{item}?region={}&house={}&res={}",
        house.region.as_str(),
        house.id,
        res.slug()
    );
    if let Some(z) = zone {
        href.push_str("&tz=");
        href.push_str(&urlencode(z.slug()));
    }
    href
}

async fn item_page(
    State(state): State<AppState>,
    nav: Nav,
    Path(id): Path<u32>,
    Query(query): Query<ItemQuery>,
    headers: HeaderMap,
) -> Result<Response> {
    use candles::Resolution;
    if !db::item_seen(&state.db, id).await? {
        return Err(AppError::NotFound);
    }
    let now = db::now();
    let found = db::items_by_id(&state.db, &[id]).await?.pop();
    let res = Resolution::parse(query.res.as_deref());

    let pool = &state.db;
    let houses: Vec<_> =
        futures_util::future::try_join_all(auctions::followed().map(|house| async move {
            let prices = db::item_now(pool, house.region, house.id, id).await?;
            anyhow::Ok((house, prices))
        }))
        .await?;
    // The house asked for, else in the region asked for (or the default) where most is on
    // sale now: among the houses the overview was filtered to, if any is.
    let region = overview_region(query.region.as_deref(), state.default_region);
    let scope = auctions::Scope::parse(query.faction.as_deref(), query.ruleset.as_deref());
    let most_on_sale = |in_scope: bool| {
        houses
            .iter()
            .filter(|(h, _)| h.region == region && (!in_scope || scope.contains(*h)))
            .max_by_key(|(_, p)| p.map_or(0, |(_, p)| p.quantity))
    };
    let house = houses
        .iter()
        .find(|(h, _)| h.region == region && Some(h.id) == query.house)
        .or_else(|| most_on_sale(true))
        .or_else(|| most_on_sale(false))
        .map(|&(h, _)| h)
        .ok_or(AppError::NotFound)?;
    let (taken, current) = houses
        .iter()
        .find(|(h, _)| *h == house)
        .and_then(|(_, p)| *p)
        .unzip();
    let clock = Clock::new(query.tz.as_deref(), &headers, house.region);
    let card_at = taken.unwrap_or(0);
    // When the snapshot the figures are from was taken, on the page's clock.
    let taken_note = taken.map(|at| vec![format!("{},", clock.zone.time(at)), ago(now - at)]);
    let picked = clock.picked.as_ref();
    let search = query.q.as_deref().and_then(items::search);
    let head = ItemHead {
        back: overview_href(house.region, scope),
        ..item_head(
            id,
            found.as_ref(),
            (house, res, picked),
            search.clone().unwrap_or_default(),
        )
    };
    if let Some(query) = search {
        let found = item_search(&state.db, &head, (query, house), now).await?;
        return Ok(ItemSearchPage { nav, head, found }.into_response());
    }

    let (history, candles) = item_history(&state.db, house, id, res, (taken, now)).await?;
    let sold = db::sales_since(
        &state.db,
        house.region,
        house.id,
        Some(&[id]),
        now - PRICE_DAYS * auctions::DAY,
    )
    .await?;
    let (hours, selling) = item_hours_and_selling(
        &state.db,
        house,
        id,
        found.as_ref().and_then(db::FoundItem::vendor),
        &clock.zone,
        now,
    )
    .await?;

    // Few auctions or sales: its moves and hours are a seller's or buyer's whim, so they're
    // shown muted or not at all.
    let thin = market::thin(current.map(|p| p.auctions), sold_a_day(&sold, id));
    let hours = hours.filter(|_| !thin);
    let tiles = item_stats(current, taken_note, &history.readings, &sold, (id, thin));
    let price = current.map(|p| p.median_price);
    let preview = item_preview(&nav, (&head.name, id), (house, card_at, price), &tiles);
    Ok(ItemPage {
        nav,
        head,
        preview,
        filters: item_filters(id, house, res, &clock),
        stats: tiles,
        chart: item_chart(&candles, res),
        span: match res {
            Resolution::Hour => "the last 7 days, a candle an hour".to_owned(),
            Resolution::Day => "the last 90 days, a candle a day".to_owned(),
            Resolution::Week => "the last two years, a candle a week".to_owned(),
        },
        selling,
        crafting: crafting(pool, house, id, (res, picked)).await?,
        hours,
        thin,
        zone: clock.zone.name(),
        zone_guessed: clock.picked.is_none() && clock.browser.is_none(),
        houses: houses_now(houses, id, house, res, picked, now),
    }
    .into_response())
}

/// A search from an item's page (`head`, on `house`): led by that house, another search
/// linked from the page as it is.
async fn item_search(
    db: &SqlitePool,
    head: &ItemHead,
    (query, house): (String, auctions::House),
    now: i64,
) -> anyhow::Result<PriceSearch> {
    let here = head.here();
    let href = |q: &str| format!("{here}&q={}", urlencode(q));
    price_search(
        db,
        (query, Lead::house(house)),
        (head.back.clone(), href),
        now,
    )
    .await
}

/// Item `id`'s readings in `house`, from a week before the snapshot at `taken` (its last, if
/// it's on sale) for the tiles, and its candles at `res` over the chart's span.
async fn item_history(
    db: &SqlitePool,
    house: auctions::House,
    id: u32,
    res: candles::Resolution,
    (taken, now): (Option<i64>, i64),
) -> Result<(db::ItemHistory, Vec<candles::Candle>)> {
    let since = res.start(now - res.span());
    // The 7 days tile needs a price from a week before the last snapshot, which is before the
    // hourly chart's first candle: read from then, but chart from `since`.
    let from = taken.map_or(since, |at| since.min(at - TILE_REACH));
    let history = db::item_history(db, house.region, house.id, id, from).await?;
    let charted = |at: i64| at >= since;
    let readings: Vec<_> = history
        .readings
        .iter()
        .filter(|r| charted(r.at))
        .copied()
        .collect();
    let sales: Vec<_> = history
        .sales
        .iter()
        .filter(|(at, _)| charted(*at))
        .copied()
        .collect();
    let candles = candles::candles(&readings, &sales, res);
    Ok((history, candles))
}

/// What a link to item `id`'s page previews as: its card in `house` as of its snapshot at
/// `at`, and a line of its `price` there and the `stats` the page starts with.
fn item_preview(
    nav: &Nav,
    (name, id): (&str, u32),
    (house, at, price): (auctions::House, i64, Option<u64>),
    stats: &[Stat],
) -> Preview {
    let place = format!("{} ({})", house.label(), house.region.name());
    let stat = |label: &str| {
        stats
            .iter()
            // A thin market's change isn't news to put in a preview.
            .find(|s| s.label == label && s.text != "–" && s.class != "thin")
            .map(|s| s.text.clone())
    };
    let mut parts = vec![match price {
        Some(copper) => format!("{} in {place}", auctions::money(copper)),
        None => format!("Not on sale in {place}"),
    }];
    parts.extend(stat("24 hours").map(|c| format!("{c} in 24 hours")));
    parts.extend(stat("Sold a day").map(|n| format!("{n} sold a day")));
    let description = format!("{}.", parts.join(", "));
    Preview {
        card: nav.card(
            &item_card_path(id, house, at),
            format!("{name}: {description} With its price over the last 7 days."),
        ),
        description,
    }
}

/// What a link to a page previews as, beyond its title.
struct Preview {
    card: Option<CardMeta>,
    description: String,
}

/// The top of item `id`'s page, on `house` with `res` and the clock picked, and what was
/// searched for from it.
fn item_head(
    id: u32,
    found: Option<&db::FoundItem>,
    (house, res, picked): (auctions::House, candles::Resolution, Option<&Zone>),
    query: String,
) -> ItemHead {
    ItemHead {
        id,
        name: found.map_or_else(|| format!("Item {id}"), |f| f.name.clone()),
        quality: found.map_or_else(String::new, |f| items::quality_class(&f.quality)),
        icon: items::icon_url(found.and_then(|f| f.icon), 56),
        vendor: found
            .and_then(db::FoundItem::vendor)
            .map(Money::from_copper),
        wowhead: format!("{}{id}", zesquad_core::armory::WOWHEAD_ITEM),
        place: format!("{} · {}", house.region.name(), house.label()),
        keep: [
            ("region", Some(house.region.as_str().to_owned())),
            ("house", Some(house.id.to_string())),
            ("res", Some(res.slug().to_owned())),
            ("tz", picked.map(|z| z.slug().to_owned())),
        ]
        .into_iter()
        .filter_map(|(k, v)| Some((k, v?)))
        .collect(),
        query,
        back: "/auctions".to_owned(),
    }
}

/// Each house's row of the item page's table, from its latest snapshot (`None` when the item
/// isn't in it); `house` is the one shown.
fn houses_now(
    houses: Vec<(auctions::House, Option<(i64, auctions::ItemPrices)>)>,
    id: u32,
    house: auctions::House,
    res: candles::Resolution,
    picked: Option<&Zone>,
    now: i64,
) -> Vec<HouseNow> {
    houses
        .into_iter()
        .map(|(h, latest)| HouseNow {
            region: h.region.name(),
            label: h.label(),
            faction: h.faction.slug(),
            href: item_href(id, h, res, picked),
            on: h == house,
            now: latest.map(|(at, p)| {
                (
                    Money::from_copper(p.median_price),
                    Money::from_copper(p.min_price),
                    p.quantity,
                    ago(now - at),
                )
            }),
        })
        .collect()
}

/// An item's hours of the day on `zone`'s clock and what to list it at, both from the
/// snapshots kept in `house`.
async fn item_hours_and_selling(
    db: &SqlitePool,
    house: auctions::House,
    id: u32,
    vendor: Option<u64>,
    zone: &Zone,
    now: i64,
) -> Result<(Option<HoursChart>, Listed)> {
    // Half a day before too, if still kept, so the first hours can be measured.
    let kept = now - HOURS_DAYS * auctions::DAY;
    let (points, compared) = db::item_hours(
        db,
        house.region,
        house.id,
        id,
        kept - time_of_day::HALF_WINDOW,
    )
    .await?;
    let hours = time_of_day::profile(&points, &compared, zone, kept)
        .and_then(|p| hours_chart(&p, zone, now));
    let reach = db::item_reach(db, house.region, house.id, id, kept).await?;
    // The whole house's dump is decoded for one item's auctions: off the threads serving pages.
    let listed = match db::last_listings(db, house.region, house.id).await? {
        Some((taken, packed)) => {
            let span = tracing::info_span!("decode listings", bytes = packed.len());
            tokio::task::spawn_blocking(move || span.in_scope(|| item_listings(&packed, id)))
                .await?
                .map(|mine| (taken, mine))
        }
        None => None,
    };
    Ok((hours, selling(listed, &compared, reach, vendor, now)))
}

/// `item`'s auctions in a house's packed dump, as [`db::last_listings`] keeps it; `None` when
/// it can't be read.
fn item_listings(packed: &[u8], item: u32) -> Option<Vec<sales::Listing>> {
    let bytes = zstd::stream::decode_all(packed).ok()?;
    let mut listings = sales::decode(&bytes).ok()?;
    listings.retain(|l| l.item == item);
    Some(listings)
}

fn item_filters(
    id: u32,
    house: auctions::House,
    res: candles::Resolution,
    clock: &Clock,
) -> Vec<ItemFilter> {
    let zone = clock.picked.as_ref();
    let in_region = |region: Region| {
        auctions::followed()
            .find(|h| h.region == region && h.id == house.id)
            .unwrap_or(house)
    };
    vec![
        ItemFilter {
            label: "Region",
            choices: auctions::REGIONS
                .iter()
                .map(|&r| ItemChoice {
                    label: r.name().to_owned(),
                    href: item_href(id, in_region(r), res, zone),
                    on: r == house.region,
                })
                .collect(),
        },
        ItemFilter {
            label: "House",
            choices: auctions::followed()
                .filter(|h| h.region == house.region)
                .map(|h| ItemChoice {
                    label: h.label(),
                    href: item_href(id, h, res, zone),
                    on: h == house,
                })
                .collect(),
        },
        ItemFilter {
            label: "Candles",
            choices: candles::Resolution::ALL
                .iter()
                .map(|&r| ItemChoice {
                    label: r.label().to_owned(),
                    href: item_href(id, house, r, zone),
                    on: r == res,
                })
                .collect(),
        },
        ItemFilter {
            label: "Hours in",
            choices: zone_choices(id, house, res, clock),
        },
    ]
}

/// The clocks to read hours on: the browser's when known (the default then), one picked from
/// a shared link, and the presets. Without the browser's, realm time is the default.
fn zone_choices(
    id: u32,
    house: auctions::House,
    res: candles::Resolution,
    clock: &Clock,
) -> Vec<ItemChoice> {
    let realm = Zone::realm(house.region);
    let mut choices = Vec::new();
    if let Some(b) = &clock.browser {
        choices.push(ItemChoice {
            label: format!("{} (yours)", b.label()),
            href: item_href(id, house, res, None),
            on: clock.picked.as_ref().is_none_or(|p| p == b),
        });
    }
    if let Some(p) = clock
        .picked
        .as_ref()
        .filter(|p| !p.is_preset() && clock.browser.as_ref() != Some(*p))
    {
        choices.push(ItemChoice {
            label: p.label(),
            href: item_href(id, house, res, Some(p)),
            on: true,
        });
    }
    for z in Zone::presets() {
        // Without the browser's, realm time needs no `tz`, as before there was a choice.
        let default = clock.browser.is_none() && z == realm;
        choices.push(ItemChoice {
            label: z.label(),
            href: item_href(id, house, res, (!default).then_some(&z)),
            on: match &clock.picked {
                Some(p) => *p == z && clock.browser.as_ref() != Some(p),
                None => default,
            },
        });
    }
    choices
}

/// `item`'s units sold a day in `sold`; `None` until enough was compared.
fn sold_a_day(sold: &sales::Sales, item: u32) -> Option<f64> {
    if sold.seconds < market::MIN_COMPARED {
        return None;
    }
    let units = sold
        .items
        .iter()
        .find(|s| s.item == item)
        .map_or(0, |s| s.sold);
    sales::per_day(units, sold.seconds)
}

/// The price a change over `ago` seconds up to `last` starts from: the newest of `prices`
/// (time and price, oldest first) at least that long before. `None` when that's over
/// [`CHANGE_SLACK`] older still, as when the item wasn't on sale in between.
fn price_before(
    prices: impl DoubleEndedIterator<Item = (i64, u64)>,
    last: i64,
    ago: i64,
) -> Option<u64> {
    let then = last - ago;
    prices
        .rev()
        .find(|&(at, _)| at <= then)
        .filter(|&(at, _)| at >= then - CHANGE_SLACK)
        .map(|(_, price)| price)
}

/// The figures above the chart: the item in the house now, how it moved, how it sells. In a
/// `thin` market the moves are muted and say so.
fn item_stats(
    now: Option<auctions::ItemPrices>,
    taken: Option<Vec<String>>,
    readings: &[candles::Reading],
    sold: &sales::Sales,
    (item, thin): (u32, bool),
) -> Vec<Stat> {
    let money = |label, copper: Option<u64>| Stat {
        label,
        money: copper.map(Money::from_copper),
        text: if copper.is_some() {
            String::new()
        } else {
            "–".to_owned()
        },
        class: "",
        about: "",
        note: Vec::new(),
    };
    // Not on sale now, it has no price to have changed.
    let last = readings.last().filter(|_| now.is_some());
    let change = |label: &'static str, ago: i64| {
        let prices = || readings.iter().map(|r| (r.at, r.median));
        let before = last.and_then(|l| price_before(prices(), l.at, ago));
        match (before, last) {
            (Some(before), Some(l)) => Stat {
                label,
                money: None,
                text: market::change(before, l.median),
                class: match l.median.cmp(&before) {
                    _ if thin => "thin",
                    std::cmp::Ordering::Greater => "up",
                    std::cmp::Ordering::Less => "down",
                    std::cmp::Ordering::Equal => "",
                },
                about: "",
                note: if thin {
                    vec!["thin market".to_owned()]
                } else {
                    Vec::new()
                },
            },
            // Prices are only kept while it's on sale: none from about that long before the last.
            _ => Stat {
                label,
                money: None,
                text: "–".to_owned(),
                class: "",
                about: "",
                note: if last.is_some() {
                    vec!["no price from".to_owned(), format!("{} before", label)]
                } else {
                    Vec::new()
                },
            },
        }
    };
    let per_day = sold_a_day(sold, item).map(sales::rate);
    // The median of what's on sale: the price the chart draws, and the overview's typical.
    let mut typical = money("Typical price", now.map(|p| p.median_price));
    if now.is_some() {
        typical.about = "half on sale cost less";
    }
    typical.note = taken.unwrap_or_default();
    // How many, then in how many auctions under it.
    let (on_sale, auctions) = now.map_or_else(
        || ("none".to_owned(), Vec::new()),
        |p| {
            let s = if p.auctions == 1 { "" } else { "s" };
            (
                p.quantity.to_string(),
                vec![format!("in {} auction{s}", p.auctions)],
            )
        },
    );
    vec![
        typical,
        money("Lowest listing", now.map(|p| p.min_price)),
        Stat {
            label: "On sale",
            money: None,
            text: on_sale,
            class: "",
            about: "",
            note: auctions,
        },
        change("24 hours", auctions::DAY),
        change("7 days", 7 * auctions::DAY),
        Stat {
            label: "Sold a day",
            money: None,
            text: per_day.map_or_else(|| "–".to_owned(), estimated),
            class: "",
            about: "",
            note: Vec::new(),
        },
    ]
}

fn item_chart(candles: &[candles::Candle], res: candles::Resolution) -> Option<ItemChart> {
    let c = candles::chart(candles, res, CHART_SIZE)?;
    let narrow = candles::chart(candles, res, NARROW_CHART_SIZE)?;
    let figures = candles
        .iter()
        .rev()
        .take(FIGURE_CANDLES)
        .map(|k| CandleFigures {
            when: res.describe(k.start),
            open: Money::from_copper(k.open),
            high: Money::from_copper(k.high),
            low: Money::from_copper(k.low),
            close: Money::from_copper(k.close),
            lowest: Money::from_copper(k.lowest),
            on_sale: k.quantity,
            sold: k.sold,
        })
        .collect();
    let tips = candles
        .iter()
        .map(|k| {
            format!(
                "{}\nopen {} · high {} · low {} · close {}\nlowest listing {} · {} on sale · {} sold",
                res.describe(k.start),
                auctions::money(k.open),
                auctions::money(k.high),
                auctions::money(k.low),
                auctions::money(k.close),
                auctions::money(k.lowest),
                k.quantity,
                k.sold,
            )
        })
        .collect();
    #[allow(clippy::cast_precision_loss)] // a count far below 2^52
    let (on_sale, sold) = (
        format!("{} on sale", market::short(c.most_on_sale as f64)),
        format!("{} sold", market::short(c.most_sold as f64)),
    );
    Some(ItemChart {
        wide: Drawn {
            c,
            size: CHART_SIZE,
            width: CHART_SIZE.plot_w + CHART_LABELS_W,
            height: CHART_SIZE.bottom() + CHART_LABELS_H,
            label_x: CHART_SIZE.plot_w + 6.0,
        },
        narrow: Drawn {
            c: narrow,
            size: NARROW_CHART_SIZE,
            width: NARROW_CHART_SIZE.plot_w + NARROW_LABELS_W,
            height: NARROW_CHART_SIZE.bottom() + NARROW_LABELS_H,
            label_x: NARROW_CHART_SIZE.plot_w + 6.0,
        },
        on_sale,
        sold,
        tips,
        figures,
        candles: candles.len(),
    })
}

/// The selling panel for an item: its auctions in the house's latest dump (`listed`, with when
/// that was taken), how many it sold over the `compared` snapshots, how far buying reached
/// (`reach`, per comparison) and what a vendor pays. Priced only for commodities.
fn selling(
    listed: Option<(i64, Vec<sales::Listing>)>,
    compared: &[time_of_day::Compared],
    mut reach: Vec<u64>,
    vendor: Option<u64>,
    now: i64,
) -> Listed {
    let Some((taken, mine)) = listed else {
        return Listed::NotOnSale;
    };
    if mine.iter().any(|l| !l.commodity) {
        let mut buyouts: Vec<u64> = mine.iter().filter_map(|l| l.unit_price).collect();
        buyouts.sort_unstable();
        let shown = buyouts.len().min(GEAR_CHEAPEST);
        let gone = (reach.len() >= GEAR_GONE_MIN)
            .then(|| {
                let low = pricing::quantile(&mut reach, 0.25)?;
                let high = pricing::quantile(&mut reach, 0.75)?;
                // Brief: a rough guide's copper is noise.
                Some((Money::brief(low), Money::brief(high)))
            })
            .flatten();
        return Listed::Gear(Gear {
            cheapest: buyouts[..shown].iter().map(|&p| Money::brief(p)).collect(),
            more: mine.len() - shown,
            taken: ago(now - taken),
            gone,
        });
    }
    let steps = pricing::ladder(
        mine.iter()
            .filter_map(|l| Some((l.unit_price?, l.quantity))),
    );
    if steps.is_empty() {
        return Listed::NotOnSale;
    }
    let seconds: i64 = compared.iter().map(|c| c.seconds).sum();
    let sold: u64 = compared.iter().map(|c| c.sold).sum();
    #[allow(clippy::cast_precision_loss)] // units and seconds, far below 2^52
    let per_hour =
        (seconds >= market::MIN_COMPARED).then(|| sold as f64 * 3_600.0 / seconds as f64);
    let market = pricing::Market {
        per_hour,
        // Most hours' dearest sale: one buyer's odd purchase doesn't make a price.
        reach: pricing::quantile(&mut reach, 0.9),
        vendor,
    };
    let picks = pricing::suggest(&steps, market);
    let fewer = pricing::fewer(&steps, market, &picks);
    // The first steps, then only the picks', so a pick far up the ladder still shows.
    let pick_steps: Vec<usize> = picks
        .iter()
        .filter_map(|p| steps.iter().position(|s| s.price == p.price))
        .collect();
    let shown = pricing::shown(steps.len(), LADDER_HEAD, &pick_steps);
    let after = shown.last().map_or(0, |row| match *row {
        pricing::Shown::Step(i) => i + 1,
        pricing::Shown::Gap { to, .. } => to,
    });
    #[allow(clippy::cast_precision_loss)] // units, far below 2^52
    let rows = shown
        .iter()
        .map(|row| match *row {
            pricing::Shown::Gap { from, to } => LadderLine::Gap {
                units: steps[from..to].iter().map(|s| s.units).sum(),
                from: Money::from_copper(steps[from].price),
                to: Money::from_copper(steps[to - 1].price),
            },
            pricing::Shown::Step(i) => {
                let s = &steps[i];
                LadderLine::Step(LadderRow {
                    money: Money::from_copper(s.price),
                    units: s.units,
                    below: s.below,
                    wait: per_hour.map_or_else(String::new, |r| {
                        if s.below == 0 {
                            "first in line".to_owned()
                        } else if r <= 0.0 {
                            "no telling: none sold".to_owned()
                        } else {
                            pricing::wait(s.below as f64 / r)
                        }
                    }),
                    picks: picks
                        .iter()
                        .filter(|p| p.price == s.price)
                        .map(|p| p.pace.label())
                        .collect::<Vec<_>>()
                        .join(", "),
                })
            }
        })
        .collect();
    Listed::Priced(Selling {
        picks: picks
            .into_iter()
            .map(|p| Pick {
                label: p.pace.label(),
                money: Money::from_copper(p.price),
                why: p.why,
                vendor_better: p.vendor_better,
            })
            .collect(),
        more: steps[after..].iter().map(|s| s.units).sum(),
        rows,
        per_day: per_hour.map(|r| sales::rate(r * 24.0)),
        taken: ago(now - taken),
        fewer,
    })
}

/// What crafting `product` costs in `house` now, if its recipe is one priced; `now` is the
/// product on sale there, `view` the page's resolution and clock, for links to the reagents.
async fn crafting(
    db: &SqlitePool,
    house: auctions::House,
    product: u32,
    view: (candles::Resolution, Option<&Zone>),
) -> Result<Option<Crafting>> {
    use zesquad_core::crafting::{self as craft, Source};
    let Some(recipe) = craft::recipe_for(product) else {
        return Ok(None);
    };
    let ids: Vec<u32> = recipe.reagents.iter().map(|r| r.item).collect();
    let found = db::items_by_id(db, &ids).await?;
    let vendor = db::buy_prices(db, &ids).await?;
    // The house's last listings however old, like the rest of the page.
    let on_sale = db::on_sale(
        db,
        house.region,
        house.id,
        &craft::items([recipe]),
        i64::MIN,
    )
    .await?
    .map_or_else(Default::default, |(_, s)| s);
    let costing = craft::price_on(recipe, &on_sale, |item| vendor.get(&item).copied());
    let rows = costing
        .reagents
        .iter()
        .map(|&(r, total)| {
            let f = found.iter().find(|f| f.id == r.item);
            ReagentRow {
                name: f.map_or_else(|| format!("Item {}", r.item), |f| f.name.clone()),
                quality: f.map_or_else(String::new, |f| items::quality_class(&f.quality)),
                icon: items::icon_url(f.and_then(|f| f.icon), 36),
                href: item_href(r.item, house, view.0, view.1),
                count: r.count,
                from: match r.source {
                    Source::AuctionHouse => "cheapest on sale",
                    Source::Vendor => "vendor",
                },
                // Buying several can climb past the cheapest: the average.
                each: total.map(|t| Money::from_copper(t / r.count.max(1))),
                total: total.map(Money::from_copper),
            }
        })
        .collect();
    Ok(Some(Crafting {
        skill: recipe.made_by(),
        makes: recipe.makes,
        rows,
        cost: costing.cost.map(Money::from_copper),
        sells_for: costing.sells_for.map(Money::from_copper),
        buying: costing.buying.map(Figure::signed),
        own: costing.own.map(Figure::signed),
    }))
}

/// The time of day chart's figures as tables: each hour's, and the heatmap's a row a day.
/// `rate` writes a rate to so many digits.
fn hour_figures(
    p: &time_of_day::Profile,
    rate: impl Fn(Option<f64>, usize) -> String,
) -> (Vec<HourFigures>, Vec<(String, Vec<String>)>) {
    use time_of_day::percent;
    let middle = |s: Option<time_of_day::Spread>| {
        s.map_or_else(
            || ("–".to_owned(), String::new()),
            |s| {
                (
                    percent(s.mid),
                    format!("{} to {}", percent(s.low), percent(s.high)),
                )
            },
        )
    };
    let hour_figures = p
        .hours
        .iter()
        .map(|h| HourFigures {
            hour: format!("{:02}:00", h.hour),
            lowest: middle(h.lowest),
            median: middle(h.median),
            on_sale: h.on_sale.map_or_else(|| "–".to_owned(), |n| n.to_string()),
            sold: rate(h.sold, 1),
            house_sold: rate(h.house_sold, 0),
        })
        .collect();
    let heat_figures = p
        .days
        .iter()
        .map(|&day| {
            let mut hours = vec![String::new(); 24];
            for c in p.cells.iter().filter(|c| c.day == day) {
                if let Some(cell) = usize::try_from(c.hour).ok().and_then(|h| hours.get_mut(h)) {
                    *cell = percent(c.pct);
                }
            }
            (auctions::day_label(day), hours)
        })
        .collect();
    (hour_figures, heat_figures)
}

/// `rate` an hour as a sold pane's top, short, between `before` and `after`; empty when none.
fn short_rate(before: &str, rate: f64, after: &str) -> String {
    if rate > 0.0 {
        format!("{before}{}{after}", market::short(rate))
    } else {
        String::new()
    }
}

/// The band chart drawn at `size`, with room for its labels.
fn drawn_band(
    c: time_of_day::BandChart,
    size: time_of_day::Size,
    labels_w: f64,
    labels_h: f64,
) -> Drawn<time_of_day::BandChart, time_of_day::Size> {
    Drawn {
        c,
        size,
        width: size.plot_w + labels_w,
        height: size.bottom() + labels_h,
        label_x: size.plot_w + 6.0,
    }
}

/// The heatmap drawn with `left` room for the days and `below` for the hours.
fn drawn_heat(h: time_of_day::Heatmap, left: f64, below: f64) -> Drawn<time_of_day::Heatmap, f64> {
    Drawn {
        size: left,
        width: left + h.width,
        height: h.height + below,
        label_x: left - 6.0,
        c: h,
    }
}

/// The hours of the day laid out, with each hour's and each cell's tooltip.
fn hours_chart(p: &time_of_day::Profile, zone: &Zone, now: i64) -> Option<HoursChart> {
    use time_of_day::percent;
    let band = time_of_day::band_chart(p, HOURS_SIZE);
    let heat = time_of_day::heatmap(p, HOURS_SIZE.plot_w, HEAT_ROW_H);
    if band.is_none() && heat.is_none() {
        return None;
    }
    let (sold, house) = band.as_ref().map_or_else(Default::default, |b| {
        (
            short_rate("", b.most_sold, " sold/h"),
            short_rate("house ", b.most_house, "/h"),
        )
    });
    let band = band
        .zip(time_of_day::band_chart(p, NARROW_HOURS_SIZE))
        .map(|(wide, narrow)| {
            (
                drawn_band(wide, HOURS_SIZE, CHART_LABELS_W, CHART_LABELS_H),
                drawn_band(narrow, NARROW_HOURS_SIZE, NARROW_LABELS_W, NARROW_LABELS_H),
            )
        });
    let spread = |s: Option<time_of_day::Spread>| {
        s.map_or_else(
            || "too few days".to_owned(),
            |s| {
                format!(
                    "{} (middle half {} to {}, {} days)",
                    percent(s.mid),
                    percent(s.low),
                    percent(s.high),
                    s.n
                )
            },
        )
    };
    let rate = |r: Option<f64>, digits: usize| {
        r.map_or_else(|| "–".to_owned(), |r| format!("{r:.digits$}"))
    };
    let tips = p
        .hours
        .iter()
        .map(|h| {
            format!(
                "{:02}:00–{:02}:59 {}\nlowest listing {}\nmedian {}\n{} on sale · {} sold an hour · house {} an hour",
                h.hour,
                h.hour,
                zone.abbrev(now),
                spread(h.lowest),
                spread(h.median),
                h.on_sale.map_or_else(|| "–".to_owned(), |n| n.to_string()),
                rate(h.sold, 1),
                rate(h.house_sold, 0),
            )
        })
        .collect();
    let (hour_figures, heat_figures) = hour_figures(p, rate);
    let heat_tips = heat.as_ref().map_or_else(Vec::new, |h| {
        h.cells
            .iter()
            .map(|c| {
                format!(
                    "{} {:02}:00 {}\nlowest listing {}, {} against the 24 hours around it",
                    auctions::day_label(c.cell.day),
                    c.cell.hour,
                    // The local time read as UTC: off by the offset, which only matters in
                    // the hours around a change of clock.
                    zone.abbrev(c.cell.day * auctions::DAY + i64::from(c.cell.hour) * 3_600),
                    auctions::money(c.cell.lowest),
                    percent(c.cell.pct),
                )
            })
            .collect()
    });
    let narrow_heat = time_of_day::heatmap(p, NARROW_HOURS_SIZE.plot_w, NARROW_HEAT_ROW_H);
    Some(HoursChart {
        sold,
        house,
        tips,
        hour_figures,
        heat_scale: heat
            .as_ref()
            .map_or_else(String::new, |h| percent(h.scale).replace('+', "±")),
        heat_tips,
        heat_figures,
        band,
        heat: heat.zip(narrow_heat).map(|(wide, narrow)| {
            (
                drawn_heat(wide, HEAT_LABELS_W, CHART_LABELS_H),
                drawn_heat(narrow, NARROW_HEAT_LABELS_W, NARROW_LABELS_H),
            )
        }),
    })
}

// ---- auction overview ----

/// The method docs the auction pages link to, on GitHub as the repo is public.
mod docs {
    pub const SELLING: &str = "https://github.com/tinnet/zesquad/blob/main/docs/selling.md";
    pub const TIME_OF_DAY: &str = "https://github.com/tinnet/zesquad/blob/main/docs/time-of-day.md";
    pub const CRAFTING: &str = "https://github.com/tinnet/zesquad/blob/main/docs/crafting.md";
    pub const PRICES: &str =
        "https://github.com/tinnet/zesquad/blob/main/docs/architecture.md#auction-prices";
    pub const ITEM_PAGE: &str =
        "https://github.com/tinnet/zesquad/blob/main/docs/architecture.md#an-items-page";
    pub const MATERIALS: &str = "https://github.com/tinnet/zesquad/blob/main/docs/materials.md";
    pub const WAYLAID: &str = "https://github.com/tinnet/zesquad/blob/main/docs/waylaid.md";
    pub const SALES: &str =
        "https://github.com/tinnet/zesquad/blob/main/docs/architecture.md#sales";
    pub const BATTLENET: &str =
        "https://github.com/tinnet/zesquad/blob/main/docs/battlenet-api.md#auction-houses";
}

/// A list's note: one sentence on how to read it, and how it's worked out folded under it.
struct Hint {
    read: String,
    /// Behind "How it's worked out"; empty when there's nothing more to say.
    method: String,
    /// The doc that explains it in full: its link and what it explains.
    doc: Option<(&'static str, &'static str)>,
}

impl Hint {
    fn read(read: impl Into<String>) -> Self {
        Self {
            read: read.into(),
            method: String::new(),
            doc: None,
        }
    }

    fn none() -> Self {
        Self::read(String::new())
    }
}

/// What's going on in some of a region's houses, when nothing was searched.
struct Overview {
    /// Links to the other auction pages.
    sections: Vec<Filter>,
    /// Region, faction and ruleset, each a row of choices.
    filters: Vec<Filter>,
    /// How fresh it is: when the latest snapshot of its houses was taken, and the days
    /// rising and falling compare; empty before any snapshot.
    fresh: String,
    /// Rising and falling, side by side under the hint they share.
    moves: Moves,
    /// The other lists, each with its own hint.
    lists: Vec<OverviewList>,
}

/// The overview's rising and falling lists, read the same way: one hint for both.
struct Moves {
    hint: Hint,
    lists: [OverviewList; 2],
}

/// One of the overview's filters: a name and its choices, one of them picked.
struct Filter {
    label: &'static str,
    choices: Vec<Choice>,
}

struct Choice {
    label: std::borrow::Cow<'static, str>,
    /// The overview with this picked and the other filters as they are.
    href: String,
    on: bool,
}

/// The overview's link for `region` and `scope`; a filter left at all is left out.
fn overview_href(region: Region, scope: auctions::Scope) -> String {
    format!("/auctions?{}", scope_query(region, scope))
}

/// `region` and `scope` as a link's query: `region=eu&faction=horde&ruleset=pvp`, what doesn't
/// narrow it left out.
fn scope_query(region: Region, scope: auctions::Scope) -> String {
    let mut query = format!("region={}", region.as_str());
    if let Some(f) = scope.faction {
        query.push_str("&faction=");
        query.push_str(f.slug());
    }
    if let Some(p) = scope.pool {
        query.push_str("&ruleset=");
        query.push_str(p.slug());
    }
    query
}

/// Where an overview row's item page opens, so it shows what the row was about.
#[derive(Clone, Copy)]
enum Opens {
    /// On the house the row is about.
    House(auctions::House),
    /// In a region, on the house with the most on sale among those in the scope.
    Scope(Region, auctions::Scope),
}

impl Opens {
    fn href(self, item: u32) -> String {
        match self {
            Self::House(h) => format!(
                "/auctions/items/{item}?region={}&house={}",
                h.region.as_str(),
                h.id
            ),
            Self::Scope(region, scope) => {
                format!("/auctions/items/{item}?{}", scope_query(region, scope))
            }
        }
    }
}

/// The filters of the auction page at `path`, with `region` and `scope` picked.
fn scope_filters(path: &str, region: Region, scope: auctions::Scope) -> Vec<Filter> {
    use auctions::{Faction, Pool, Scope};
    let overview_href = |region, scope| format!("{path}?{}", scope_query(region, scope));
    let regions = auctions::REGIONS
        .into_iter()
        .map(|r| Choice {
            label: r.name().into(),
            href: overview_href(r, scope),
            on: r == region,
        })
        .collect();
    let factions = [None, Some(Faction::Alliance), Some(Faction::Horde)]
        .into_iter()
        .map(|faction| Choice {
            label: faction.map_or("Both", Faction::name).into(),
            href: overview_href(region, Scope { faction, ..scope }),
            on: faction == scope.faction,
        })
        .collect();
    let pools = [None, Some(Pool::Pvp), Some(Pool::Pve)]
        .into_iter()
        .map(|pool| Choice {
            label: pool.map_or("All", Pool::name).into(),
            href: overview_href(region, Scope { pool, ..scope }),
            on: pool == scope.pool,
        })
        .collect();
    vec![
        Filter {
            label: "Region",
            choices: regions,
        },
        Filter {
            label: "Faction",
            choices: factions,
        },
        Filter {
            label: "Ruleset",
            choices: pools,
        },
    ]
}

struct OverviewList {
    /// Names it in links (`?more=rising`) and its section's id (`list-rising`).
    key: &'static str,
    title: &'static str,
    /// Under the title; empty when a shared one says it (see [`Moves`]).
    hint: Hint,
    /// Said when the list is empty.
    empty: &'static str,
    /// The figure columns' headers.
    heads: Vec<&'static str>,
    rows: Vec<OverviewRow>,
    /// The link to more of its rows, or back to fewer; `None` when it has no more.
    toggle: Option<Toggle>,
    /// The auction page that says more, and what its link says.
    page: Option<(String, String)>,
}

/// A link that shows more of a list or fewer again: `href` reloads the overview at the list,
/// `get` is what htmx fetches to swap just the list in.
struct Toggle {
    label: String,
    href: String,
    get: String,
}

/// Rows an overview list shows until more are asked for; [`ranking::ROWS`] are kept.
const LIST_ROWS: usize = 8;

impl OverviewList {
    /// Cuts the list to [`LIST_ROWS`] unless `more` names it, with the link to the other way.
    fn fold(&mut self, (region, scope): (Region, auctions::Scope), more: Option<&str>) {
        let n = self.rows.len();
        if n <= LIST_ROWS {
            return;
        }
        let overview = overview_href(region, scope);
        let anchor = format!("#list-{}", self.key);
        self.toggle = Some(if more == Some(self.key) {
            Toggle {
                label: format!("Show the top {LIST_ROWS}"),
                href: format!("{overview}{anchor}"),
                get: overview,
            }
        } else {
            self.rows.truncate(LIST_ROWS);
            let get = format!("{overview}&more={}", self.key);
            Toggle {
                // A full list may have been cut where it's kept.
                label: if n < ranking::ROWS {
                    format!("Show all {n}")
                } else {
                    format!("Show the top {n}")
                },
                href: format!("{get}{anchor}"),
                get,
            }
        });
    }
}

struct OverviewRow {
    name: String,
    /// For the `q-<quality>` class; empty when unknown.
    quality: String,
    icon: String,
    /// The item's page.
    link: String,
    /// Under the name, before `place`: more about the item (a craft's reagents), or empty.
    /// Unlike `place` it wraps, as it can be long.
    note: String,
    /// Under the name: where (a house, a pool), or empty.
    place: String,
    /// Colours `place` (`faction-alliance`), or empty.
    place_class: &'static str,
    /// One per header.
    figures: Vec<Figure>,
}

/// A number in an overview row: money, or text such as a change; money's text goes before it
/// (a sign).
struct Figure {
    money: Option<Money>,
    text: String,
    /// `up`, `down`, or empty.
    class: &'static str,
    /// A change's starting price, shown under it on a phone, where its own column is left out.
    was: Option<Money>,
    /// A line under it; may be empty.
    sub: String,
    /// Money in a line under it, between a sign and words: `−2s 40c a day`.
    sub_money: Option<(&'static str, Money, &'static str)>,
}

impl Figure {
    fn money(copper: u64) -> Self {
        Self::coins(Money::from_copper(copper), "")
    }

    fn coins(money: Money, class: &'static str) -> Self {
        Self {
            money: Some(money),
            text: String::new(),
            class,
            was: None,
            sub: String::new(),
            sub_money: None,
        }
    }

    /// A gain or, with a minus sign, a loss; brief (see [`Money::brief`]).
    fn signed(copper: i64) -> Self {
        let coins = Money::brief(copper.unsigned_abs());
        if copper < 0 {
            Self {
                text: "−".to_owned(),
                ..Self::coins(coins, "down")
            }
        } else {
            Self::coins(coins, "up")
        }
    }

    fn text(text: String, class: &'static str) -> Self {
        Self {
            money: None,
            text,
            class,
            was: None,
            sub: String::new(),
            sub_money: None,
        }
    }
}

/// The region the overview shows: the one asked for if it's followed, else the default one if
/// that is, else the first followed.
fn overview_region(asked: Option<&str>, default: Region) -> Region {
    let followed = |r: &Region| auctions::REGIONS.contains(r);
    asked
        .and_then(|r| r.parse::<Region>().ok())
        .filter(followed)
        .or(Some(default).filter(followed))
        .unwrap_or(auctions::REGIONS[0])
}

/// The overview of `region`'s houses in `scope`, with the items' names; the list `more`
/// names shows all its rows kept.
async fn overview(
    db: &SqlitePool,
    (region, scope): (Region, auctions::Scope),
    (remembered, more): (Option<auctions::House>, Option<&str>),
    now: i64,
) -> anyhow::Result<Overview> {
    let ranked = ranking::load(db, region, scope, now).await?;
    let known: HashMap<u32, db::FoundItem> = db::items_by_id(db, &ranked.items())
        .await?
        .into_iter()
        .map(|f| (f.id, f))
        .collect();
    let mut latest_at = Vec::new();
    for house in auctions::followed().filter(|h| h.region == region) {
        latest_at.push((house, db::latest_snapshot_at(db, region, house.id).await?));
    }
    let newest = latest_at.iter().filter_map(|&(_, at)| at).max();
    latest_at.retain(|&(house, _)| scope.contains(house));
    let latest = latest_at.iter().filter_map(|&(_, at)| at).max();
    let mut fresh = freshness(latest, ranked.last_day, now);
    for (house, at) in latest_at {
        if let Some(at) = at.filter(|&at| newest.is_some_and(|n| at < n - ranking::MAX_BEHIND)) {
            let _ = write!(
                fresh,
                " {} is left out: its latest snapshot is from {}.",
                house.label(),
                ago(now - at)
            );
        }
    }
    let mut lists_for = remembered.filter(|h| h.region == region && scope.contains(*h));
    let picked = lists_for.is_some();
    lists_for = lists_for
        .or_else(|| auctions::followed().find(|h| h.region == region && scope.contains(*h)));
    let (mut moves, mut lists) = overview_lists(&ranked, (region, scope), &known);
    lists.extend(lists_for.map(|h| crafts_list(&ranked, (h, picked), &known)));
    for l in moves.lists.iter_mut().chain(&mut lists) {
        l.fold((region, scope), more);
    }
    Ok(Overview {
        sections: auction_pages::sections(auction_pages::Section::Overview, region, scope),
        filters: scope_filters("/auctions", region, scope),
        fresh,
        moves,
        lists,
    })
}

/// The overview's freshness line: how long ago the `latest` snapshot was taken, and the
/// `last_day` rising and falling compare with the one before. Empty without a snapshot.
fn freshness(latest: Option<i64>, last_day: Option<i64>, now: i64) -> String {
    let Some(at) = latest else {
        return String::new();
    };
    let taken = auctions::day_label(auctions::day(at));
    let clock = zesquad_core::archive::Utc::from_unix(at);
    let mut line = format!(
        "Latest snapshot {} ({taken}, {:02}:{:02} UTC).",
        ago(now - at),
        clock.hour,
        clock.minute
    );
    if let Some(day) = last_day {
        let label = auctions::day_label;
        let _ = write!(
            line,
            " Rising and falling compare {} with {}, UTC days.",
            label(day),
            label(day - 1)
        );
    }
    line
}

/// A row for `item`, its page opening as `opens` says, with `place` under its name coloured
/// by `place_class`.
fn item_row(
    known: &HashMap<u32, db::FoundItem>,
    item: u32,
    opens: Opens,
    (place, place_class): (String, &'static str),
    figures: Vec<Figure>,
) -> OverviewRow {
    let found = known.get(&item);
    OverviewRow {
        name: item_name(known, item),
        quality: found.map_or_else(String::new, |f| items::quality_class(&f.quality)),
        icon: items::icon_url(found.and_then(|f| f.icon), ICON_SIZE),
        link: opens.href(item),
        note: String::new(),
        place,
        place_class,
        figures,
    }
}

/// The overview's gaps hint, with [`market::MIN_AUCTIONS`] and [`market::MIN_SOLD`].
fn gaps_hint() -> Hint {
    Hint {
        read: "The same item now on both factions' houses of a ruleset, whatever the faction \
               filter, and the side where it's cheaper. A neutral auction house can carry it \
               across."
            .to_owned(),
        method: format!(
            "Biggest first by the difference times the units on sale. Only items with {} \
             auctions up and {} sold a day on each side.",
            market::MIN_AUCTIONS,
            market::MIN_SOLD,
        ),
        doc: Some((docs::PRICES, "how the overview's lists are made")),
    }
}

fn overview_lists(
    r: &Ranked,
    (region, scope): (Region, auctions::Scope),
    known: &HashMap<u32, db::FoundItem>,
) -> (Moves, Vec<OverviewList>) {
    let on = |house: usize| Opens::House(r.houses[house]);
    let move_row = |m: &market::Move| {
        let way = if m.now > m.before { "up" } else { "down" };
        item_row(
            known,
            m.item,
            on(m.house),
            r.house(m.house),
            vec![
                Figure::money(m.before),
                Figure::money(m.now),
                Figure {
                    was: Some(Money::from_copper(m.before)),
                    ..Figure::text(market::change(m.before, m.now), way)
                },
            ],
        )
    };
    let moves_hint = Hint {
        read: "The typical price over a whole day against the day before, biggest first by \
               the money involved."
            .to_owned(),
        method: format!(
            "The money involved is the change times the units on sale. Only items with {} \
             units in {} auctions up and {} sold on both days. A rise to {big} times the price \
             or more reads ×{big} and up rather than a percentage.",
            market::MIN_UNITS,
            market::MIN_AUCTIONS,
            market::MIN_SOLD,
            big = market::BIG_RISE,
        ),
        doc: Some((docs::PRICES, "how the overview's lists are made")),
    };
    let no_days = "Nothing yet: this needs two whole days of prices.";
    let moves = Moves {
        hint: moves_hint,
        lists: [
            ("rising", "Rising", &r.rising),
            ("falling", "Falling", &r.falling),
        ]
        .map(|(key, title, moves)| OverviewList {
            key,
            title,
            hint: Hint::none(),
            empty: no_days,
            heads: vec!["Day before", "Last day", "Change"],
            rows: moves.iter().map(move_row).collect(),
            toggle: None,
            page: None,
        }),
    };
    let lists = vec![
        gaps_list(r, (region, scope), known),
        vendor_list(r, known),
        OverviewList {
            key: "biggest",
            title: "Biggest markets",
            hint: Hint::read(format!(
                "What's on sale now in {}, by its worth at the median price. Only items with \
                 {} auctions up.",
                scope.houses(),
                market::MIN_AUCTIONS,
            )),
            empty: "No prices yet.",
            heads: vec!["Units", "Worth"],
            rows: r
                .biggest
                .iter()
                .map(|m| {
                    let worth = Figure::coins(Money::brief(m.value), "");
                    let units = Figure::text(m.quantity.to_string(), "");
                    let opens = Opens::Scope(region, scope);
                    item_row(
                        known,
                        m.item,
                        opens,
                        (String::new(), ""),
                        vec![units, worth],
                    )
                })
                .collect(),
            toggle: None,
            page: None,
        },
        sold_list(r, (region, scope), known),
    ];
    (moves, lists)
}

/// The overview's list of listings under the vendor price.
fn vendor_list(r: &Ranked, known: &HashMap<u32, db::FoundItem>) -> OverviewList {
    OverviewList {
        key: "vendor",
        title: "Under the vendor price",
        hint: Hint::read(
            "Listings in the latest snapshot that cost less than a vendor pays for them.",
        ),
        empty: "Nothing is listed below what a vendor pays right now.",
        heads: vec!["Cheapest", "Vendor pays", "Profit"],
        rows: r
            .bargains
            .iter()
            .map(|b| {
                let profit = Figure::coins(Money::from_copper(b.profit()), "up");
                let figures = vec![Figure::money(b.price), Figure::money(b.vendor), profit];
                let on = Opens::House(r.houses[b.house]);
                item_row(known, b.item, on, r.house(b.house), figures)
            })
            .collect(),
        toggle: None,
        page: None,
    }
}

/// The overview's list of faction gaps.
fn gaps_list(
    r: &Ranked,
    (region, scope): (Region, auctions::Scope),
    known: &HashMap<u32, db::FoundItem>,
) -> OverviewList {
    OverviewList {
        key: "gaps",
        title: "Faction gaps",
        hint: gaps_hint(),
        empty: "No item is on sale on both sides with enough auctions and sales.",
        heads: vec!["Alliance", "Horde", "Cheaper"],
        rows: r
            .gaps
            .iter()
            .map(|g| {
                let (side, class) = if g.horde < g.alliance {
                    ("Horde", "faction-horde")
                } else {
                    ("Alliance", "faction-alliance")
                };
                let dear = g.alliance.max(g.horde);
                let cheap = g.alliance.min(g.horde);
                // Brief, so three columns fit beside the name on a phone.
                let figures = vec![
                    Figure::coins(Money::brief(g.alliance), ""),
                    Figure::coins(Money::brief(g.horde), ""),
                    Figure {
                        sub: format!("by {}", market::cheaper(dear, cheap)),
                        ..Figure::text(side.to_owned(), class)
                    },
                ];
                // Both factions' houses of the ruleset: the item page opens on the one
                // with the most on sale, of the faction filtered by if any.
                let pool = ranking::POOLS[g.pool];
                let gap_scope = auctions::Scope {
                    pool: Some(pool),
                    ..scope
                };
                item_row(
                    known,
                    g.item,
                    Opens::Scope(region, gap_scope),
                    (format!("{} houses", pool.name()), ""),
                    figures,
                )
            })
            .collect(),
        toggle: None,
        page: None,
    }
}

/// The overview's list of what sold most.
fn sold_list(
    r: &Ranked,
    (region, scope): (Region, auctions::Scope),
    known: &HashMap<u32, db::FoundItem>,
) -> OverviewList {
    OverviewList {
        key: "sold",
        title: "Most sold",
        hint: Hint {
            read: format!(
                "What sold for the most over the last 24 hours in {}, per day. An estimate: \
                 Battle.net doesn't say what sold.",
                scope.houses()
            ),
            method: "Units in all of them together (an item's page counts one house, over a \
                     week), worth the typical price now or what they asked, whichever is less. \
                     Sold means gone from one hourly dump to the next while it still had hours \
                     left, so bought or cancelled (gear relisted counts again); ones bought \
                     within the hour aren't seen."
                .to_owned(),
            doc: Some((docs::SALES, "how sales are estimated")),
        },
        empty: "Nothing yet: this needs a few hours of hourly dumps to compare.",
        heads: vec!["Units a day", "Worth a day"],
        rows: r
            .sold
            .iter()
            .map(|s| {
                let worth = Figure::coins(Money::brief(s.value), "");
                let units = Figure::text(s.units.to_string(), "");
                let opens = Opens::Scope(region, scope);
                item_row(
                    known,
                    s.item,
                    opens,
                    (String::new(), ""),
                    vec![units, worth],
                )
            })
            .collect(),
        toggle: None,
        page: None,
    }
}

/// The overview's list of what cooldown crafts make in `house`, which the visitor `picked`
/// on an auction page (else it's the first in the overview's houses).
fn crafts_list(
    r: &Ranked,
    (house, picked): (auctions::House, bool),
    known: &HashMap<u32, db::FoundItem>,
) -> OverviewList {
    let which = if picked {
        "the house you picked last"
    } else {
        "the first of these houses until you pick one on the Cooldowns page"
    };
    OverviewList {
        key: "crafts",
        title: "Cooldown crafts",
        hint: Hint {
            read: format!(
                "Crafts that can only be made every day or few, in {}: {which}.",
                house.label()
            ),
            method: format!(
                "The reagents bought from the cheapest listings up, against the result sold \
                 at its cheapest listing, less the auction house's {}% cut.",
                crafting::CUT_PERCENT
            ),
            doc: Some((docs::CRAFTING, "how a craft's profit is worked out")),
        },
        empty: "This house doesn't have these crafts' reagents and results on sale.",
        heads: vec!["Reagents", "Sells for", "Profit"],
        rows: r
            .crafts
            .iter()
            .filter(|m| r.houses[m.house] == house)
            .map(|m| {
                // Brief, so three columns of gold fit beside the name and reagents.
                let figures = vec![
                    Figure::coins(Money::brief(m.cost), ""),
                    Figure::coins(Money::brief(m.price), ""),
                    Figure::signed(m.profit()),
                ];
                OverviewRow {
                    note: crafting::recipe_for(m.craft)
                        .map_or_else(String::new, |recipe| reagents_note(recipe, known)),
                    ..item_row(
                        known,
                        m.craft,
                        Opens::House(house),
                        (String::new(), ""),
                        figures,
                    )
                }
            })
            .collect(),
        toggle: None,
        page: Some((
            format!(
                "{}?{}",
                auction_pages::Section::Cooldowns.path(),
                scope_query(house.region, auction_pages::only(house))
            ),
            "What each makes a day, on the Cooldowns page".to_owned(),
        )),
    }
}

/// `from 2 × Linen Cloth, Salt (vendor)`, with `makes 2, ` first for a recipe that makes more
/// than one.
fn reagents_note(recipe: &crafting::Recipe, known: &HashMap<u32, db::FoundItem>) -> String {
    let parts: Vec<String> = recipe
        .reagents
        .iter()
        .map(|r| {
            let name = item_name(known, r.item);
            let name = match r.source {
                crafting::Source::AuctionHouse => name,
                crafting::Source::Vendor => format!("{name} (vendor)"),
            };
            match r.count {
                1 => name,
                n => format!("{n} × {name}"),
            }
        })
        .collect();
    let makes = match recipe.makes {
        1 => String::new(),
        n => format!("makes {n}, "),
    };
    format!("{makes}from {}", parts.join(", "))
}

/// An item's name, or `Item 1234` while its details aren't known.
fn item_name(known: &HashMap<u32, db::FoundItem>, item: u32) -> String {
    known
        .get(&item)
        .map_or_else(|| format!("Item {item}"), |f| f.name.clone())
}

// ---- link-preview cards ----

/// A page's link-preview card (Open Graph's `og:image`): its full URL, and what it shows, for
/// people who can't see it.
pub struct CardMeta {
    pub url: String,
    pub alt: String,
}

/// A card's URL names the data it shows: `at`, an item's snapshot, or `v`, a digest of a
/// squad's card. Asked for with anything else, it redirects to the current one.
#[derive(Deserialize)]
struct CardQuery {
    region: Option<String>,
    house: Option<u32>,
    at: Option<i64>,
    v: Option<String>,
}

/// A card's PNG: kept for good by Cloudflare and the apps, as its URL never shows anything
/// else.
fn png_response(png: &[u8]) -> Response {
    (
        [
            (header::CONTENT_TYPE, "image/png"),
            (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
        ],
        png.to_vec(),
    )
        .into_response()
}

/// To the card as it is now, kept only briefly: it'll be another one soon.
fn card_moved(to: &str) -> Response {
    (
        StatusCode::FOUND,
        [
            (header::LOCATION, to.to_owned()),
            (header::CACHE_CONTROL, "public, max-age=300".to_owned()),
        ],
    )
        .into_response()
}

/// The card kept for `key`, else `svg` drawn (off the async threads: it takes a while).
async fn draw_card(
    state: &AppState,
    key: String,
    svg: impl FnOnce() -> String,
    icon: Option<Arc<Vec<u8>>>,
) -> Result<Response> {
    if let Some(png) = state.cards.kept(&key) {
        return Ok(png_response(&png));
    }
    let svg = svg();
    let cards = state.cards.clone();
    let png = tokio::task::spawn_blocking(move || cards.draw(&key, &svg, icon))
        .await
        .map_err(anyhow::Error::from)??;
    Ok(png_response(&png))
}

async fn site_card(State(state): State<AppState>, Query(q): Query<CardQuery>) -> Result<Response> {
    let version = version::short();
    if q.v.as_deref() != Some(version) {
        return Ok(card_moved(&format!("/card.png?v={}", urlencode(version))));
    }
    draw_card(&state, format!("site/{version}"), card::site, None).await
}

/// Item `id`'s card in `house` as of its snapshot at `at` (0 when it's in none).
fn item_card_path(id: u32, house: auctions::House, at: i64) -> String {
    format!(
        "/auctions/items/{id}/card.png?region={}&house={}&at={at}",
        house.region.as_str(),
        house.id
    )
}

async fn item_card(
    State(state): State<AppState>,
    Path(id): Path<u32>,
    Query(q): Query<CardQuery>,
) -> Result<Response> {
    let region = q.region.as_deref().and_then(|r| r.parse::<Region>().ok());
    let house = auctions::followed()
        .find(|h| Some(h.region) == region && Some(h.id) == q.house)
        .ok_or(AppError::NotFound)?;
    if !db::item_seen(&state.db, id).await? {
        return Err(AppError::NotFound);
    }
    let latest = db::item_now(&state.db, house.region, house.id, id).await?;
    let at = latest.map_or(0, |(at, _)| at);
    if q.at != Some(at) {
        return Ok(card_moved(&item_card_path(id, house, at)));
    }
    let key = format!("item/{id}/{}/{}/{at}", house.region.as_str(), house.id);
    if let Some(png) = state.cards.kept(&key) {
        return Ok(png_response(&png));
    }
    let found = db::items_by_id(&state.db, &[id]).await?.pop();
    let since = db::now() - PRICE_DAYS * auctions::DAY;
    let ids = [id];
    let (series, sold) = tokio::try_join!(
        db::price_series(&state.db, house.region, house.id, &ids, since),
        db::sales_since(&state.db, house.region, house.id, Some(&ids), since),
    )?;
    let icon = state
        .cards
        .icon(&items::icon_url(found.as_ref().and_then(|f| f.icon), 56))
        .await;
    let missing = icon.is_none() && state.cards.has_icons();
    let card = item_card_of(
        id,
        house,
        found.as_ref(),
        latest,
        (&series, &sold),
        icon.is_some(),
    );
    if missing {
        // Drawn without the icon it should have: not this URL's card for good.
        let mut response =
            draw_card(&state, format!("{key}/no-icon"), || card::item(&card), None).await?;
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            header::HeaderValue::from_static("public, max-age=60"),
        );
        return Ok(response);
    }
    draw_card(&state, key, || card::item(&card), icon).await
}

/// What item `id`'s card shows: its `latest` prices in `house`, and its prices and sales since
/// a week ago.
fn item_card_of(
    id: u32,
    house: auctions::House,
    found: Option<&db::FoundItem>,
    latest: Option<(i64, auctions::ItemPrices)>,
    (series, sold): (&[db::PricePoint], &sales::Sales),
    icon: bool,
) -> card::ItemCard {
    let points: Vec<(i64, u64)> = series.iter().map(|p| (p.at, p.median)).collect();
    // Not on sale now, it has no price to have changed.
    let last = points.last().filter(|_| latest.is_some());
    let change = last.and_then(|&(last_at, last)| {
        let before = price_before(points.iter().copied(), last_at, auctions::DAY)?;
        Some((market::change(before, last), last >= before))
    });
    let mut facts = Vec::new();
    if sold.seconds >= market::MIN_COMPARED {
        let units = sold
            .items
            .iter()
            .find(|s| s.item == id)
            .map_or(0, |s| s.sold);
        if let Some(n) = sales::per_day(units, sold.seconds).map(sales::rate) {
            facts.push(format!("{} sold a day", estimated(n)));
        }
    }
    if let Some((_, p)) = latest {
        facts.push(format!("{} on sale", p.quantity));
    }
    let line = match (points.first(), points.last()) {
        (Some(&(from, _)), Some(_)) => sparkline(
            &points,
            from.min(db::now() - PRICE_DAYS * auctions::DAY),
            latest.map_or_else(db::now, |(at, _)| at),
            card::LINE_WIDTH,
            card::LINE_HEIGHT,
            6.0,
        ),
        _ => None,
    };
    let zone = Zone::realm(house.region);
    card::ItemCard {
        name: found.map_or_else(|| format!("Item {id}"), |f| f.name.clone()),
        quality: found.map_or_else(String::new, |f| f.quality.clone()),
        icon,
        place: format!("{} · {}", house.region.name(), house.label()),
        price: latest.map(|(_, p)| Money::from_copper(p.median_price)),
        change,
        facts,
        line,
        taken: latest.map_or_else(String::new, |(at, _)| {
            let day = (at + zone.offset(at)).div_euclid(auctions::DAY);
            format!("{}, {}", auctions::day_label(day), zone.time(at))
        }),
    }
}

async fn squad_card(
    State(state): State<AppState>,
    CanView(access): CanView,
    Query(q): Query<CardQuery>,
) -> Result<Response> {
    // As with the page's previews, a private squad's name isn't shown.
    if access.squad.visibility == Visibility::Private {
        return Err(AppError::NotFound);
    }
    let roster = build_roster(&state, &access, None, Sort::default(), Outcome::default()).await?;
    let svg = card::squad(&squad_card_of(&access.squad.name, &roster));
    let v = digest(&svg);
    if q.v.as_deref() != Some(v.as_str()) {
        return Ok(card_moved(&squad_card_path(&access.squad.id, &v)));
    }
    draw_card(
        &state,
        format!("squad/{}/{v}", access.squad.id),
        || svg,
        None,
    )
    .await
}

fn squad_card_path(squad: &str, v: &str) -> String {
    format!("{}/card.png?v={v}", squad_path(squad))
}

/// What a squad's card shows: its name, `roster`'s summary and how many of each class it has.
fn squad_card_of(name: &str, roster: &Roster) -> card::SquadCard {
    let mut classes: Vec<(String, String, usize)> = Vec::new();
    for m in &roster.members {
        let Some(class) = &m.profile.class else {
            continue;
        };
        match classes.iter_mut().find(|(_, c, _)| c == class) {
            Some((_, _, n)) => *n += 1,
            None => classes.push((m.class_key.clone(), class.clone(), 1)),
        }
    }
    classes.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(&b.1)));
    card::SquadCard {
        name: name.to_owned(),
        summary: roster.summary.clone(),
        classes,
    }
}

/// A character's card: its newest render beside what it is. As with the page's previews, none
/// for a private squad's.
async fn character_card(
    State(state): State<AppState>,
    CanView(access): CanView,
    Path(path): Path<PagePath>,
    Query(q): Query<CardQuery>,
) -> Result<Response> {
    let squad = &access.squad;
    if squad.visibility == Visibility::Private {
        return Err(AppError::NotFound);
    }
    let (character, m) = character_of(&state, squad, &path.page, db::now()).await?;
    let newest = visible_renders(
        db::renders(&state.db, character.region, &character.key).await?,
        character.added_at,
    )
    .first()
    .map(|r| r.id);
    let card = character_card_of(&m, &squad.name, None);
    let v = character_card_digest(&card, newest);
    if q.v.as_deref() != Some(v.as_str()) {
        return Ok(card_moved(&format!(
            "{}/card.png?v={v}",
            character_path(&squad.id, &m.page_id)
        )));
    }
    let key = format!("character/{}/{}/{v}", squad.id, m.page_id);
    if let Some(png) = state.cards.kept(&key) {
        return Ok(png_response(&png));
    }
    let picture = match newest {
        Some(id) => db::render_png(&state.db, character.region, &character.key, Some(id))
            .await?
            .map(Arc::new),
        None => None,
    };
    let card = card::CharacterCard {
        picture: picture
            .as_deref()
            .and_then(|png| crate::cards::png_size(png)),
        ..card
    };
    draw_card(&state, key, || card::character(&card), picture).await
}

/// What a character's card shows, with its render when it has one (`picture`, its size).
fn character_card_of(
    m: &MemberView,
    squad: &str,
    picture: Option<(u32, u32)>,
) -> card::CharacterCard {
    let p = &m.profile;
    let headline = [
        p.level.map(|l| format!("Level {l}")),
        p.race.clone(),
        p.class.clone(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" ");
    let place = [p.faction.as_deref().map(title_case), p.ruleset.clone()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
    let talents = p
        .talents
        .iter()
        .filter(|(_, points)| *points > 0)
        .map(|(tree, points)| format!("{tree} {points}"))
        .collect::<Vec<_>>()
        .join(" · ");
    let professions = p
        .professions
        .iter()
        .map(|pr| format!("{} {}", pr.name, pr.skill))
        .collect::<Vec<_>>()
        .join(" · ");
    card::CharacterCard {
        name: m.name.clone(),
        surname: m.surname.clone(),
        class: m.class_key.clone(),
        headline,
        guild: p.guild.clone(),
        place,
        talents,
        professions,
        squad: squad.to_owned(),
        picture,
    }
}

/// What a character's card URL is named by: what it says, and which render it shows (whose
/// size the page doesn't know, so it's left out).
fn character_card_digest(card: &card::CharacterCard, render: Option<i64>) -> String {
    let words = card::CharacterCard {
        picture: None,
        ..card.clone()
    };
    digest(&format!("{}{render:?}", card::character(&words)))
}

/// A short digest of what a card shows, for its URL.
fn digest(svg: &str) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;
    Sha256::digest(svg.as_bytes())
        .iter()
        .take(6)
        .fold(String::new(), |mut hex, b| {
            let _ = write!(hex, "{b:02x}");
            hex
        })
}

// ---- guilds ----

#[derive(Deserialize)]
struct GuildQuery {
    q: Option<String>,
    class: Option<String>,
    level: Option<String>,
    rank: Option<String>,
    sort: Option<String>,
    page: Option<String>,
}

/// One roster member as the guild page shows them.
pub struct GuildMemberView {
    pub name: String,
    pub surname: String,
    pub rank: String,
    pub level: Option<u64>,
    pub race: Option<&'static str>,
    pub class: Option<&'static str>,
    pub class_key: String,
}

/// A class to filter on, with its colour and how many members have it.
pub struct ClassChip {
    pub label: &'static str,
    pub key: String,
    pub count: usize,
    pub paint: Paint,
}

#[derive(Template, WebTemplate)]
#[template(path = "guild.html")]
struct GuildPage {
    nav: Nav,
    region: Region,
    slug: Slug,
    status: Status,
    /// When the Armory was last asked, as "5 minutes ago".
    checked: Option<String>,
    guild: guild::Guild,
    /// The Armory has answered for this guild.
    answered: bool,
    /// Every member, before the search.
    total: usize,
    classes: Vec<ClassChip>,
    /// How many match apart from the class, for the "All classes" filter.
    any_class: usize,
    /// The rank numbers in the roster, for the rank filter.
    ranks: Vec<u64>,
    query: guild::Query,
    members: Vec<GuildMemberView>,
    matched: usize,
    /// Of those matched, how many are at level 60 and how many below.
    at_max: usize,
    levelling: usize,
    page: usize,
    pages: usize,
    /// What its link-preview card shows, when it has one.
    card_of: Option<card::GuildCard>,
}

impl GuildPage {
    #[must_use]
    pub fn base(&self) -> String {
        guild_path(self.region, &self.slug)
    }

    /// The guild's name, or a guess from its slug until the Armory says.
    #[must_use]
    pub fn title(&self) -> String {
        self.guild
            .name
            .clone()
            .unwrap_or_else(|| self.slug.name_guess())
    }

    /// The guild's link-preview card, once the Armory has sent its roster.
    #[must_use]
    pub fn card(&self) -> Option<CardMeta> {
        let shown = self.card_of.as_ref()?;
        let path = guild_card_path(self.region, &self.slug, &digest(&card::guild(shown)));
        self.nav
            .card(&path, format!("{}: {}", shown.name, shown.summary))
    }

    /// The title is only a guess from the link.
    #[must_use]
    pub fn guessed(&self) -> bool {
        self.guild.name.is_none()
    }

    /// The same guild's page in the other regions, for a guild that was never in this one.
    #[must_use]
    pub fn elsewhere(&self) -> Vec<(&'static str, String)> {
        Region::ALL
            .into_iter()
            .filter(|r| *r != self.region)
            .map(|r| (r.name(), guild_path(r, &self.slug)))
            .collect()
    }

    /// "61 members · Alliance · founded 12 days ago · Europe", for previews.
    #[must_use]
    pub fn about(&self) -> String {
        self.describe(true)
    }

    /// Under the heading: [`Self::about`] without the member count when the roster's summary
    /// says it.
    #[must_use]
    pub fn facts(&self) -> String {
        self.describe(self.total == 0)
    }

    /// The count is the roster's when there is one, so it agrees with the summary; the guild
    /// document's `member_count` until then.
    fn describe(&self, count: bool) -> String {
        let g = &self.guild;
        let members = if self.total > 0 {
            u64::try_from(self.total).ok()
        } else {
            g.member_count
        };
        [
            members
                .filter(|_| count)
                .map(|n| format!("{n} member{}", if n == 1 { "" } else { "s" })),
            g.faction.as_deref().map(title_case),
            g.achievement_points
                .filter(|p| *p > 0)
                .map(|p| format!("{p} achievement points")),
            g.created_ms
                .map(|ms| format!("founded {}", ago(db::now() - ms / 1000))),
            Some(self.region.name().to_owned()),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
    }

    /// While the first lookup is waiting, the page polls for it.
    #[must_use]
    pub fn polling(&self) -> bool {
        self.status == Status::Pending && !self.answered
    }

    /// "12 of 61 members · 4 at level 60 · 8 levelling" with a filter, else "61 members · …",
    /// each part with a link to show just those when it isn't already.
    #[must_use]
    pub fn summary(&self) -> Vec<(String, Option<String>)> {
        let plural = if self.total == 1 { "" } else { "s" };
        let count = if self.matched == self.total && !self.query.narrows() {
            format!("{} member{plural}", self.total)
        } else {
            format!("{} of {} member{plural}", self.matched, self.total)
        };
        let band = |n: usize, text: String, level: guild::Level| {
            (n > 0).then(|| {
                (
                    text,
                    (!self.is_level(level)).then(|| self.level_link(level)),
                )
            })
        };
        [
            Some((count, None)),
            band(
                self.at_max,
                format!("{} at level {}", self.at_max, guild::MAX_LEVEL),
                guild::Level::Max,
            ),
            band(
                self.levelling,
                format!("{} levelling", self.levelling),
                guild::Level::Levelling,
            ),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// This page with the query changed by `change` and back on its first page; defaults are
    /// left out.
    fn link(&self, change: impl FnOnce(&mut guild::Query)) -> String {
        let mut q = self.query.clone();
        q.page = 1;
        change(&mut q);
        let parts: Vec<String> = [
            Some(&q.search)
                .filter(|s| !s.is_empty())
                .map(|s| format!("q={}", urlencode(s))),
            q.class.map(|c| format!("class={}", urlencode(&c))),
            (q.level != guild::Level::All).then(|| format!("level={}", q.level.as_str())),
            q.rank.map(|r| format!("rank={r}")),
            (q.sort != guild::Sort::default()).then(|| format!("sort={}", q.sort.as_str())),
            (q.page > 1).then(|| format!("page={}", q.page)),
        ]
        .into_iter()
        .flatten()
        .collect();
        if parts.is_empty() {
            self.base()
        } else {
            format!("{}?{}", self.base(), parts.join("&"))
        }
    }

    #[must_use]
    pub fn class_link(&self, key: Option<&str>) -> String {
        self.link(|q| q.class = key.map(str::to_owned))
    }

    #[must_use]
    pub fn sort_link(&self, sort: guild::Sort) -> String {
        self.link(|q| q.sort = sort)
    }

    #[must_use]
    pub fn level_link(&self, level: guild::Level) -> String {
        self.link(|q| q.level = level)
    }

    #[must_use]
    pub fn rank_link(&self, rank: Option<u64>) -> String {
        self.link(|q| q.rank = rank)
    }

    #[must_use]
    pub fn page_link(&self, page: usize) -> String {
        self.link(|q| q.page = page)
    }

    /// The pages to jump to, `None` for a run left out.
    #[must_use]
    pub fn page_numbers(&self) -> Vec<Option<usize>> {
        zesquad_core::paging::numbers(self.page, self.pages)
    }

    #[must_use]
    pub fn is_class(&self, key: Option<&str>) -> bool {
        self.query.class.as_deref() == key
    }

    #[must_use]
    pub fn is_sort(&self, sort: guild::Sort) -> bool {
        self.query.sort == sort
    }

    #[must_use]
    pub fn is_level(&self, level: guild::Level) -> bool {
        self.query.level == level
    }

    #[must_use]
    pub fn is_rank(&self, rank: Option<u64>) -> bool {
        self.query.rank == rank
    }

    /// When nothing matches: what was looked for, as "No one called "ash" among the Priests."
    #[must_use]
    pub fn nobody(&self) -> String {
        let q = &self.query;
        let class = q.class.as_deref().map(|key| {
            let label = self
                .classes
                .iter()
                .find(|c| c.key == key)
                .map_or_else(|| title_case(key), |c| c.label.to_owned());
            format!(" among the {label}s")
        });
        let level = match q.level {
            guild::Level::All => None,
            guild::Level::Max => Some(format!(" at level {}", guild::MAX_LEVEL)),
            guild::Level::Levelling => Some(" still levelling".to_owned()),
        };
        let said: String = [
            Some(&q.search)
                .filter(|s| !s.is_empty())
                .map(|s| format!(" called \u{201c}{s}\u{201d}")),
            class,
            level,
            q.rank.map(|r| format!(" at rank {r}")),
        ]
        .into_iter()
        .flatten()
        .collect();
        format!("No one{said}.")
    }

    /// Links that widen a search that found nobody: one for each thing it narrowed by, then
    /// one for everyone when it narrowed by more than one.
    #[must_use]
    pub fn widen(&self) -> Vec<(&'static str, String)> {
        let q = &self.query;
        let searching = !q.search.is_empty();
        let ways: Vec<(&'static str, String)> = [
            q.class.is_some().then(|| {
                let text = if searching {
                    "Search all classes"
                } else {
                    "All classes"
                };
                (text, self.class_link(None))
            }),
            searching.then(|| ("Clear search", self.link(|q| q.search.clear()))),
            (q.level != guild::Level::All)
                .then(|| ("All levels", self.level_link(guild::Level::All))),
            q.rank.map(|_| ("All ranks", self.rank_link(None))),
        ]
        .into_iter()
        .flatten()
        .collect();
        if ways.len() > 1 {
            let sort = q.sort;
            let everyone = self.link(|q| {
                *q = guild::Query {
                    sort,
                    ..guild::Query::default()
                };
            });
            ways.into_iter()
                .chain([("Show everyone", everyone)])
                .collect()
        } else {
            ways
        }
    }

    /// The query's filters other than the search, as hidden fields of the search form, so a
    /// search keeps them. They sit with the roster (tied to the form by `form=`), so they're
    /// swapped in with it when a filter changes.
    #[must_use]
    pub fn kept(&self) -> Vec<(&'static str, String)> {
        let q = &self.query;
        [
            q.class.clone().map(|c| ("class", c)),
            (q.level != guild::Level::All).then(|| ("level", q.level.as_str().to_owned())),
            q.rank.map(|r| ("rank", r.to_string())),
            (q.sort != guild::Sort::default()).then(|| ("sort", q.sort.as_str().to_owned())),
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

/// `ALLIANCE` → `Alliance`.
fn title_case(s: &str) -> String {
    let lower = s.to_lowercase();
    let mut chars = lower.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// A guild's details and roster. The first time anyone opens a guild it's looked up in the
/// background (and counts towards the new-guild limit); the page polls until it's there.
async fn guild_page(
    State(state): State<AppState>,
    nav: Nav,
    headers: HeaderMap,
    connect: Option<axum::Extension<axum::extract::ConnectInfo<std::net::SocketAddr>>>,
    Path((region, slug)): Path<(String, String)>,
    Query(q): Query<GuildQuery>,
) -> Result<Response> {
    let region = Region::try_from(region).map_err(|_| AppError::NotFound)?;
    let slug = Slug::parse(&slug).map_err(|_| AppError::NotFound)?;
    if !state.armory_enabled {
        return Err(AppError::NotFound);
    }
    let stored =
        if let Some(stored) = db::guild(&state.db, &state.guild_cache, region, &slug).await? {
            db::viewed_guild(&state.db, region, &slug).await?;
            stored
        } else {
            state
                .limiter
                .new_guild(&headers, connect.map(|c| c.0.0.ip()))?;
            if db::add_guild(&state.db, region, &slug).await? {
                state.wake.notify_one();
            }
            db::guild(&state.db, &state.guild_cache, region, &slug)
                .await?
                .ok_or(AppError::NotFound)?
        };
    let query = guild::Query::new(
        q.q.as_deref(),
        q.class.as_deref(),
        q.sort.as_deref(),
        q.page.as_deref(),
    )
    .filtered(q.level.as_deref(), q.rank.as_deref());
    let data = &stored.data;
    let shown = guild::page(&data.members, &query);
    let members = shown
        .members
        .iter()
        .map(|m| GuildMemberView {
            name: m.name.clone(),
            surname: m.surname.clone(),
            rank: m.rank_label(),
            level: m.level,
            race: m.race,
            class: m.class,
            class_key: m.class_key(),
        })
        .collect();
    let classes = guild::classes(&data.members, &query)
        .into_iter()
        .map(|(label, count)| {
            let key = label.to_lowercase();
            // Only the chosen class is filled in its colour; the others show it as a dot.
            let chosen = query.class.as_deref() == Some(key.as_str());
            ClassChip {
                paint: Paint(tags::default_colour(&key).filter(|_| chosen)),
                label,
                key,
                count,
            }
        })
        .collect();
    let status = if stored.status == Status::NotFound && !data.answered {
        StatusCode::NOT_FOUND
    } else {
        StatusCode::OK
    };
    let card_of = guild_card_of(region, &stored);
    let page = GuildPage {
        card_of,
        nav,
        region,
        status: stored.status,
        checked: stored.fetched_at.map(|t| ago(db::now() - t)),
        guild: data.guild.clone(),
        answered: data.answered,
        total: data.members.len(),
        any_class: guild::count(
            &data.members,
            &guild::Query {
                class: None,
                ..query.clone()
            },
        ),
        classes,
        ranks: guild::ranks(&data.members),
        matched: shown.matched,
        at_max: shown.at_max,
        levelling: shown.levelling,
        page: shown.page,
        pages: shown.pages,
        members,
        query,
        slug,
    };
    Ok((status, page).into_response())
}

/// A guild's link-preview card: its name, faction and region, how many members and how
/// many of each class. Named by what it shows, like a squad's; guilds nobody opened have none
/// (asking for one doesn't look it up).
async fn guild_card(
    State(state): State<AppState>,
    Path((region, slug)): Path<(String, String)>,
    Query(q): Query<CardQuery>,
) -> Result<Response> {
    let region = Region::try_from(region).map_err(|_| AppError::NotFound)?;
    let slug = Slug::parse(&slug).map_err(|_| AppError::NotFound)?;
    if !state.armory_enabled {
        return Err(AppError::NotFound);
    }
    let stored = db::guild(&state.db, &state.guild_cache, region, &slug)
        .await?
        .ok_or(AppError::NotFound)?;
    let shown = guild_card_of(region, &stored).ok_or(AppError::NotFound)?;
    let svg = card::guild(&shown);
    let v = digest(&svg);
    if q.v.as_deref() != Some(v.as_str()) {
        return Ok(card_moved(&guild_card_path(region, &slug, &v)));
    }
    draw_card(
        &state,
        format!("guild/{}/{slug}/{v}", region.as_str()),
        || svg,
        None,
    )
    .await
}

fn guild_card_path(region: Region, slug: &Slug, v: &str) -> String {
    format!("{}/card.png?v={v}", guild_path(region, slug))
}

/// What a guild's card shows, once the Armory has sent its roster: "801 members · 421 at 60 ·
/// 380 levelling" and its classes, most first.
fn guild_card_of(region: Region, stored: &db::GuildPage) -> Option<card::GuildCard> {
    let data = &stored.data;
    if data.members.is_empty() {
        return None;
    }
    let everyone = guild::Query::default();
    let shown = guild::page(&data.members, &everyone);
    let total = data.members.len();
    let summary = [
        Some(format!(
            "{total} member{}",
            if total == 1 { "" } else { "s" }
        )),
        (shown.at_max > 0).then(|| format!("{} at {}", shown.at_max, guild::MAX_LEVEL)),
        (shown.levelling > 0).then(|| format!("{} levelling", shown.levelling)),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");
    let mut classes: Vec<(String, String, usize)> = guild::classes(&data.members, &everyone)
        .into_iter()
        .filter(|(_, n)| *n > 0)
        .map(|(label, n)| (label.to_lowercase(), label.to_owned(), n))
        .collect();
    classes.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(&b.1)));
    let g = &data.guild;
    let place = [
        g.faction.as_deref().map(title_case),
        Some(region.name().to_owned()),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");
    Some(card::GuildCard {
        name: g.name.clone()?,
        faction: g.faction.clone().unwrap_or_default(),
        place,
        summary,
        classes,
    })
}

async fn healthz(State(state): State<AppState>) -> Response {
    match db::check(&state.db).await {
        Ok(()) => (StatusCode::OK, "ok").into_response(),
        Err(e) => {
            tracing::error!("health check failed: {e:#}");
            (StatusCode::SERVICE_UNAVAILABLE, "database unavailable").into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_history_is_cut_but_keeps_its_start_and_says_so() {
        // A level every 12 hours from level 1: two a day, 69 level-ups.
        let levels: Vec<(i64, u64)> = (0..70u64)
            .map(|i| (i64::try_from(i).unwrap() * 43_200 + 100, i + 1))
            .collect();
        let kept = db::CharacterSnapshots {
            levels,
            equipment: Vec::new(),
            professions: Vec::new(),
        };
        let now = 69 * 43_200 + 200;
        let (shown, earlier) = history_view(&kept, (0, "Raiders"), now);
        assert_eq!(shown.len(), HISTORY_SHOWN);
        assert_eq!(earlier, 70 - HISTORY_SHOWN);
        assert_eq!(shown[0].text, "Reached level 70");
        assert_eq!(shown.last().unwrap().text, "Added to Raiders at level 1");
        // Each day is said once, on its first entry: two a day, so about half are blank.
        assert_eq!(shown[0].when, "today");
        let said: Vec<&str> = shown
            .iter()
            .map(|e| e.when.as_str())
            .filter(|w| !w.is_empty())
            .collect();
        let unique: std::collections::HashSet<&&str> = said.iter().collect();
        assert_eq!(said.len(), unique.len(), "no day twice: {said:?}");
        assert!(said.len() < shown.len() / 2 + 2, "{said:?}");
    }

    #[test]
    fn an_items_card_shows_a_change_only_from_about_a_day_before() {
        let last = 100 * auctions::DAY;
        let house = auctions::followed().next().unwrap();
        let change = |before: i64, on_sale: bool| {
            let series = [(before, 100), (last, 500)].map(|(at, median)| db::PricePoint {
                item: 1,
                at,
                median,
            });
            let latest = on_sale.then_some((
                last,
                auctions::ItemPrices {
                    item: 1,
                    min_price: 500,
                    median_price: 500,
                    quantity: 5,
                    auctions: 5,
                },
            ));
            let sold = sales::Sales::default();
            item_card_of(1, house, None, latest, (&series, &sold), false).change
        };
        let day_before = last - auctions::DAY;
        let up = Some(("+400%".to_owned(), true));
        assert_eq!(change(day_before, true), up);
        // A few snapshots missed.
        assert_eq!(change(day_before - CHANGE_SLACK, true), up);
        assert_eq!(change(day_before - CHANGE_SLACK - 1, true), None);
        assert_eq!(change(day_before + 1, true), None);
        // Sold out since.
        assert_eq!(change(day_before, false), None);
    }

    #[test]
    fn ago_reads_naturally() {
        assert_eq!(ago(5), "just now");
        assert_eq!(ago(60), "1 minute ago");
        assert_eq!(ago(7200), "2 hours ago");
        assert_eq!(ago(86_400 * 3), "3 days ago");
    }

    #[test]
    fn armory_urls() {
        assert_eq!(
            armory_url(Region::Eu, "Aldric", "Thornwood"),
            "https://worldofwarcraft.blizzard.com/en-gb/forever/eu/armory/character/aldric-thornwood"
        );
        assert_eq!(
            armory_url(Region::Us, "Älva", "McIntyre"),
            "https://worldofwarcraft.blizzard.com/en-us/forever/us/armory/character/%C3%A4lva-mcintyre"
        );
    }

    #[test]
    fn urlencode_escapes_reserved() {
        assert_eq!(urlencode("main tank&co"), "main%20tank%26co");
        assert_eq!(urlencode("ä"), "%C3%A4");
    }
}
