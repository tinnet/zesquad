//! Squads: the list, starting one, its page, its name, deleting it.

use std::collections::BTreeMap;

use laravel::auth::Auth;
use laravel::config::Section;
use laravel::http::StatusCode;
use laravel::model::{Joined, update};
use laravel::prelude::*;
use laravel::view::View;
use laravel::view::minijinja::Value;
use serde::Serialize;
use zesquad_core::paging::Page;
use zesquad_core::{Region, SquadName, items};

use crate::config::services::BattleNet;
use crate::config::site::Site;
use crate::http::presenters::{Outcome, Roster, RosterView};
use crate::http::recent::{self, RecentSquads};
use crate::links;
use crate::models::{Membership, Squad, User};
use crate::policies::{SquadAccess, SquadPolicy};

/// Your squads shown a page.
const MINE_PER_PAGE: u32 = 10;
/// Public squads shown a page.
const PUBLIC_PER_PAGE: u32 = 20;

#[laravel::query]
#[derive(Default)]
pub struct SquadsQuery {
    /// The page of your squads.
    mine: Option<u32>,
    /// The page of the public squads.
    page: Option<u32>,
    /// What the public squads are searched for.
    q: Option<String>,
}

/// Links to the pages around this one; nothing shows when everything fits on one.
#[derive(Serialize)]
struct Pager {
    number: u32,
    count: u32,
    previous: Option<String>,
    next: Option<String>,
}

/// A page of the public squads, maybe searched.
#[derive(Serialize)]
struct PublicSquads {
    search: String,
    squads: Vec<Squad>,
    /// How many there are, on every page.
    total: u64,
    pages: Option<Pager>,
}

/// The new-squad form as it was sent, when something was wrong with it.
#[derive(Default)]
struct Draft {
    error: Option<String>,
    name: String,
    region: Option<Region>,
}

#[laravel::input]
pub struct NewSquad {
    name: Option<String>,
    /// Missing means the default region.
    region: Option<String>,
}

#[laravel::input]
pub struct NewName {
    name: Option<String>,
}

impl Pager {
    /// `page`'s links, made by `href` from a page number.
    fn new(page: Page, href: impl Fn(u32) -> String) -> Option<Self> {
        (!page.single()).then(|| Self {
            number: page.number,
            count: page.count,
            previous: page.previous().map(&href),
            next: page.next().map(&href),
        })
    }
}

pub async fn index(
    auth: Auth<User>,
    Query(query): Query<SquadsQuery>,
    request: Request,
) -> laravel::Result<Response> {
    let user = auth.user().await?;

    list(&request, user.as_ref(), &query, Draft::default()).await
}

/// The squads page: yours, starting one, and the public ones.
async fn list(
    request: &Request,
    user: Option<&User>,
    query: &SquadsQuery,
    draft: Draft,
) -> laravel::Result<Response> {
    let mine = match user {
        Some(user) => user.joined_squads().await?,
        None => Vec::new(),
    };
    let recent = RecentSquads::of(request, &mine).await?;
    let search = query
        .q
        .as_deref()
        .and_then(items::search)
        .unwrap_or_default();

    let page = Page::new(mine.len() as u64, MINE_PER_PAGE, query.mine);
    let public_page = query.page.unwrap_or(1);
    let mine_pages = Pager::new(page, |n| links::squads(n, public_page, &search));
    let mine: Vec<Joined<Squad, Membership>> = mine
        .into_iter()
        .skip(usize::try_from(page.offset).unwrap_or(usize::MAX))
        .take(MINE_PER_PAGE as usize)
        .collect();

    let config = laravel::config::config();
    // With logging in off, no squad is public.
    let public = if config.section::<BattleNet>().has_login() {
        Some(public_squads(search, query.page, page.number).await?)
    } else {
        None
    };
    let picked = match draft.region {
        Some(region) => region,
        None => config.section::<Site>().region()?,
    };
    let regions: Vec<_> = Region::ALL
        .into_iter()
        .map(|r| data! { id => r.as_str(), name => r.name(), picked => r == picked })
        .collect();
    let region_names: BTreeMap<_, _> = Region::ALL
        .into_iter()
        .map(|r| (r.as_str(), r.name()))
        .collect();
    let view = view(
        "squads",
        data! {
            has_own => !mine.is_empty() || !recent.squads.is_empty(),
            mine,
            mine_pages,
            mine_page => page.number,
            recent => &recent.squads,
            public,
            regions,
            region_names,
            error => draft.error,
            name_input => draft.name,
        },
    );

    Ok(recent.remember(request, view.into_response()))
}

async fn public_squads(
    search: String,
    asked: Option<u32>,
    mine: u32,
) -> laravel::Result<PublicSquads> {
    let listed = Squad::query().filter(Squad::listed(&search));
    let total = listed.clone().count().await?;
    // A page past the last shows the last.
    let page = Page::new(total, PUBLIC_PER_PAGE, asked);
    let squads = listed
        .with_count(Squad::characters)
        .order_by(Squad::name)
        .order_by(Squad::id)
        .limit(page.per.into())
        .offset(page.offset)
        .get()
        .await?;

    Ok(PublicSquads {
        squads,
        pages: Pager::new(page, |n| links::squads(mine, n, &search)),
        total,
        search,
    })
}

pub async fn store(
    auth: Auth<User>,
    config: Section<BattleNet>,
    site: Section<Site>,
    request: Request,
) -> laravel::Result<Response> {
    let input: NewSquad = request.parse()?;
    let user = auth.user().await?;
    // With accounts on, a squad belongs to whoever starts it, so that takes a login.
    if config.has_login() && user.is_none() {
        return Ok(Redirect::to(links::login("/squads")).into_response());
    }

    let typed = input.name.unwrap_or_default();
    let region = match input.region.as_deref() {
        Some(region) => region.parse::<Region>().map_err(|e| e.to_string()),
        None => Ok(site.region()?),
    };
    let known = region.clone().ok();
    let error = match (SquadName::new(&typed), region) {
        (Ok(name), Ok(region)) => {
            let squad = Squad::start(&name, region, user.as_ref()).await?;
            return Ok(Redirect::to(links::squad(&squad.id)).into_response());
        }
        (Err(error), _) => error.to_string(),
        (_, Err(error)) => error,
    };
    let draft = Draft {
        error: Some(error),
        name: typed,
        region: known,
    };
    let page = list(&request, user.as_ref(), &SquadsQuery::default(), draft).await?;

    Ok((StatusCode::UNPROCESSABLE_ENTITY, page).into_response())
}

#[laravel::query]
pub struct RosterQuery {
    tag: Option<String>,
    sort: Option<String>,
}

impl RosterQuery {
    pub fn view(&self) -> RosterView {
        RosterView::new(self.tag.as_deref(), self.sort.as_deref())
    }
}

pub async fn show(
    auth: Auth<User>,
    mut squad: Squad,
    Query(query): Query<RosterQuery>,
    request: Request,
) -> laravel::Result<Response> {
    auth.authorize(SquadPolicy::view, &squad).await?;

    let access = SquadAccess::of(auth.user().await?.as_ref(), &squad).await?;
    squad.load_roster().await?;
    let roster = Roster::of(&squad, access.edit, query.view(), Outcome::default()).await?;
    let mut recent = recent::opened(&request);
    recent.visit(&squad.id);

    Ok(recent::remember(
        &request,
        page(&squad, access, &roster).into_response(),
        &recent,
    ))
}

/// A squad's page with `roster` on it.
pub fn page(squad: &Squad, access: SquadAccess, roster: &Roster) -> View {
    let version = (!squad.is_private()).then(|| roster.card_version(squad));
    let total = roster.total;
    let preview = format!(
        "{total} character{} in {} on zesquad, friend squads for WoW: Forever.",
        if total == 1 { "" } else { "s" },
        squad.region.name()
    );

    view(
        "squad",
        data! {
            // Not all of it: that has the loaded characters.
            squad => data! { name => squad.name },
            can => access,
            private => squad.is_private(),
            path => links::squad(&squad.id),
            region_name => squad.region.name(),
            preview,
            card_path => version.map(|v| format!("{}/card.png?v={v}", links::squad(&squad.id))),
            card_alt => format!("{}: {}", squad.name, roster.summary),
        },
    )
    // `data!` would go by JSON, which costs more than rendering it.
    .with_value("roster", Value::from_serialize(roster))
}

/// Renames it. An invalid name just keeps the old one; the field is required in the form anyway.
pub async fn update(
    auth: Auth<User>,
    mut squad: Squad,
    request: Request,
) -> laravel::Result<Redirect> {
    auth.authorize(SquadPolicy::configure, &squad).await?;

    let input: NewName = request.parse()?;
    if let Ok(name) = SquadName::new(&input.name.unwrap_or_default()) {
        update!(squad {
            name: name.as_str()
        })
        .await?;
    }

    Ok(Redirect::to(links::settings(&squad.id)))
}

/// Deletes it and, through the foreign keys, its characters, tags, colours and members.
pub async fn destroy(auth: Auth<User>, squad: Squad) -> laravel::Result<Redirect> {
    auth.authorize(SquadPolicy::own, &squad).await?;

    tracing::info!(squad = squad.id, "squad deleted");
    squad.delete().await?;

    Ok(Redirect::to("/squads"))
}
