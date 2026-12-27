//! Guild pages.

use laravel::config::Section;
use laravel::http::StatusCode;
use laravel::prelude::*;
use laravel::view::View;
use zesquad_core::guild;
use zesquad_core::refresh::Status;

use crate::config::services::BattleNet;
use crate::http::presenters::GuildPage;
use crate::models::{Guild, GuildKey};
use crate::services::guild_rosters::GuildRosters;
use crate::services::guild_sync;

/// Which members to show, and how.
#[laravel::query]
pub struct GuildQuery {
    q: Option<String>,
    class: Option<String>,
    level: Option<String>,
    rank: Option<String>,
    sort: Option<String>,
    page: Option<String>,
}

/// A guild's details and roster. The first time anyone opens a guild it's looked up in the
/// background; the page polls until it's there.
pub async fn show(
    Params(key): Params<GuildKey>,
    Query(query): Query<GuildQuery>,
    battlenet: Section<BattleNet>,
    rosters: Inject<GuildRosters>,
) -> laravel::Result<(StatusCode, View)> {
    laravel::abort_if(!battlenet.is_enabled(), 404)?;

    let guild = if let Some(guild) = Guild::find(&key).await? {
        Guild::viewed(&key).await?;
        guild
    } else {
        Guild::follow(&key).await?;
        guild_sync::look_up_soon()?;
        Guild::default()
    };
    let data = rosters.of(&key, &guild).await?;
    let status = if guild.status() == Status::NotFound {
        StatusCode::NOT_FOUND
    } else {
        StatusCode::OK
    };

    let query = guild::Query::new(
        query.q.as_deref(),
        query.class.as_deref(),
        query.sort.as_deref(),
        query.page.as_deref(),
    )
    .filtered(query.level.as_deref(), query.rank.as_deref());
    let page = GuildPage::new(&key, &guild, &data, query);

    Ok((status, view("guild", data! { guild => page })))
}
