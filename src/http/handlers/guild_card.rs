//! A guild's link-preview card.

use laravel::config::Section;
use laravel::prelude::*;
use zesquad_core::guild::Slug;
use zesquad_core::{Region, card};

use super::site_card::CardQuery;
use crate::config::services::BattleNet;
use crate::http::presenters::{digest, guild_card};
use crate::links;
use crate::models::{Guild, Text};
use crate::services::cards::{self, Cards};
use crate::services::guild_rosters::GuildRosters;

/// Guilds nobody opened have none; asking for one doesn't look it up.
pub async fn show(
    Params((region, slug)): Params<(Text<Region>, Text<Slug>)>,
    Query(query): Query<CardQuery>,
    battlenet: Section<BattleNet>,
    rosters: Inject<GuildRosters>,
    cards: Inject<Cards>,
) -> laravel::Result<Response> {
    laravel::abort_if(!battlenet.is_enabled(), 404)?;

    let guild = Guild::query()
        .filter(Guild::at(*region, &slug))
        .first_or_fail()
        .await?;
    let data = rosters.of(&guild).await?;
    let shown = guild_card(&guild, &data).ok_or_else(|| laravel::abort(404))?;
    let svg = card::guild(&shown);
    let version = digest(&svg);
    if query.v.as_ref() != Some(&version) {
        return Ok(cards::moved(links::guild_card(*region, &slug, &version)));
    }

    cards
        .respond(
            &format!("guild/{}/{}/{version}", *region, *slug),
            || svg,
            None,
        )
        .await
}
