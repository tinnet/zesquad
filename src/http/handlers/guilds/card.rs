//! A guild's link-preview card.

use laravel::prelude::*;
use zesquad_core::guild::Slug;
use zesquad_core::{Region, card};

use crate::http::handlers::site_card::CardQuery;
use crate::http::presenters::{digest, guild_card};
use crate::links;
use crate::models::{Guild, Text};
use crate::services::cards::{self, Cards};
use crate::services::guild_rosters::GuildRosters;

/// Guilds nobody opened have none; asking for one doesn't look it up.
pub async fn show(
    Params((region, slug)): Params<(Text<Region>, Text<Slug>)>,
    Query(query): Query<CardQuery>,
    rosters: Inject<GuildRosters>,
    cards: Inject<Cards>,
) -> laravel::Result<Response> {
    let guild = Guild::query()
        .filter(Guild::at(*region, &slug))
        .first_or_fail()
        .await?;
    let data = rosters.of(&guild).await?;
    let shown = guild_card(&guild, &data).ok_or_else(|| laravel::abort(404))?;
    let svg = card::guild(&shown);
    let version = digest(&svg);
    if query.v.as_ref() != Some(&version) {
        return Ok(cards::moved(links::to(route!(
            show,
            region = region.as_str(),
            slug = slug.as_str(),
            v = version
        ))));
    }

    cards
        .respond(
            &format!("guild/{}/{}/{version}", *region, *slug),
            || svg,
            None,
        )
        .await
}
