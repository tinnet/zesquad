//! Squads: the list, starting one, its page, its name, deleting it.

pub mod card;
pub mod characters;
pub mod invite;
pub mod members;
pub mod membership;
pub mod roster;
pub mod settings;
pub mod tags;
pub mod visibility;
pub mod webhook;

use std::collections::BTreeMap;

use laravel::auth::Auth;
use laravel::config::Section;
use laravel::model::update;
use laravel::prelude::*;
use laravel::view::minijinja::Value;
use zesquad_core::{Region, SquadName, items};

use crate::config::services::BattleNet;
use crate::config::site::Site;
use crate::http::presenters::{Roster, RosterView};
use crate::http::recent::{self, RecentSquads};
use crate::http::rules::parsed_by;
use crate::links;
use crate::models::{Squad, User};
use crate::policies::{SquadAccess, SquadPolicy};

/// Your squads shown a page.
const MINE_PER_PAGE: u64 = 10;
/// Public squads shown a page.
const PUBLIC_PER_PAGE: u64 = 20;

#[laravel::query]
pub struct Search {
    /// What the public squads are searched for.
    q: Option<String>,
}

#[laravel::input]
#[validate(anyone)]
pub struct NewSquad {
    #[validate(parsed_by(SquadName::new))]
    name: String,
    /// Missing means the default region.
    #[validate(parsed_by(str::parse::<Region>).if_given())]
    region: Option<String>,
}

#[laravel::input]
#[validate(authorize(SquadPolicy::configure, route))]
pub struct NewName {
    #[validate(parsed_by(SquadName::new))]
    name: String,
}

/// The tag and order the roster is asked for with.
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

/// The squads page: yours, starting one, and the public ones.
pub async fn index(
    auth: Auth<User>,
    Query(search): Query<Search>,
    config: Section<BattleNet>,
    site: Section<Site>,
    request: Request,
) -> laravel::Result<Response> {
    let user = auth.user().await?;
    let mine = match &user {
        Some(user) => {
            let mine = user.joined_squads().paginate(MINE_PER_PAGE);
            let mine = mine
                .page_name("mine")
                .await?
                .with_path("/squads")
                .with_query_string();
            if mine.current_page() > mine.last_page() {
                return Ok(Redirect::to(mine.url(mine.last_page())).into_response());
            }
            Some(mine)
        }
        None => None,
    };
    let recent = RecentSquads::of(&request, user.as_ref()).await?;
    let search = search.q.as_deref().and_then(items::search);
    let search = search.unwrap_or_default();
    // With logging in off, no squad is public.
    let public = if config.has_login() {
        let public = Squad::query()
            .filter(Squad::listed(&search))
            .with_count(Squad::characters)
            .order_by(Squad::name)
            .order_by(Squad::id)
            .paginate(PUBLIC_PER_PAGE)
            .await?
            .with_path("/squads")
            .with_query_string();
        if public.current_page() > public.last_page() {
            return Ok(Redirect::to(public.url(public.last_page())).into_response());
        }
        Some(public)
    } else {
        None
    };
    let regions: BTreeMap<_, _> = Region::ALL
        .into_iter()
        .map(|region| (region.as_str(), region.name()))
        .collect();
    let has_mine = mine.as_ref().is_some_and(|mine| mine.total() > 0);
    let page = view(
        "squads",
        data! {
            has_own => has_mine || !recent.squads.is_empty(),
            mine,
            recent => &recent.squads,
            public,
            search,
            regions,
            default_region => site.region()?.as_str(),
        },
    );

    Ok(recent.remember(&request, page.into_response()))
}

/// Starts a squad. With accounts on it belongs to whoever starts it, so that takes a login.
pub async fn store(
    auth: Auth<User>,
    config: Section<BattleNet>,
    site: Section<Site>,
    Valid(form): Valid<NewSquad>,
) -> laravel::Result<Redirect> {
    let user = auth.user().await?;
    if config.has_login() && user.is_none() {
        return Ok(Redirect::to(links::login("/squads")));
    }

    let region = match form.region {
        Some(region) => region.parse()?,
        None => site.region()?,
    };
    let squad = Squad::start(&SquadName::new(&form.name)?, region, user.as_ref()).await?;

    Ok(redirect!(show, &squad))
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
    let roster = Roster::of(&squad, access.edit, query.view()).await?;
    let version = (!squad.is_private()).then(|| roster.card_version(&squad));
    let total = roster.total;
    let preview = format!(
        "{total} character{} in {} on zesquad, friend squads for WoW: Forever.",
        if total == 1 { "" } else { "s" },
        squad.region.name()
    );
    let page = view(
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
    .with_value("roster", Value::from_serialize(&roster));

    let mut recent = recent::opened(&request);
    recent.visit(&squad.id);

    Ok(recent::remember(&request, page.into_response(), &recent))
}

pub async fn update(mut squad: Squad, Valid(form): Valid<NewName>) -> laravel::Result<Redirect> {
    let name = SquadName::new(&form.name)?;
    update!(squad {
        name: name.as_str()
    })
    .await?;

    Ok(redirect!(settings::edit, &squad))
}

/// Deletes it and, through the foreign keys, its characters, tags, colours and members.
pub async fn destroy(auth: Auth<User>, squad: Squad) -> laravel::Result<Redirect> {
    auth.authorize(SquadPolicy::own, &squad).await?;

    tracing::info!(squad = squad.id, "squad deleted");
    squad.delete().await?;

    Ok(redirect!(index))
}
