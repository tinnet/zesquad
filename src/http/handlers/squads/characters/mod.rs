//! A squad's characters: adding one, its page, fixing its name, removing it.

pub mod card;
pub mod looks;
pub mod lookups;
pub mod tags;

use laravel::auth::Auth;
use laravel::config::Section;
use laravel::prelude::*;
use laravel::validation::invalid;
use laravel::view::View;
use zesquad_core::discord::joined;
use zesquad_core::{CharacterName, parse_tags};

use crate::config::services::BattleNet;
use crate::http::presenters::{CHANGES_DAYS, Look, Member, Sheet, Story};
use crate::http::rules::parsed_by;
use crate::links;
use crate::models::{Character, Squad, User};
use crate::policies::SquadPolicy;
use crate::services::armory::look_up_soon;
use crate::services::discord::Discord;

#[laravel::input]
#[validate(authorize(SquadPolicy::edit, route))]
pub struct NewCharacter {
    #[validate(parsed_by(str::parse::<CharacterName>).message("Check “:typed”: :error."))]
    character: String,
    #[validate(parsed_by(parse_tags).message("Check the tags: :error."))]
    tags: Option<String>,
}

#[laravel::input]
#[validate(authorize(SquadPolicy::edit, route))]
pub struct NewName {
    #[validate(parsed_by(str::parse::<CharacterName>))]
    character: String,
}

pub async fn store(
    squad: Squad,
    battlenet: Section<BattleNet>,
    discord: Inject<Discord>,
    Valid(form): Valid<NewCharacter>,
) -> laravel::Result<Redirect> {
    let name: CharacterName = form.character.parse()?;
    let tags = parse_tags(form.tags.as_deref().unwrap_or_default())?;
    // With Armory lookups on, the sync posts the join once it knows who it is.
    let hook = squad.webhook();
    let announce = hook.is_some() && battlenet.is_enabled();
    if !Character::add(&squad, &name, &tags, announce).await? {
        invalid!(character => format!("{name} is already in this squad."));
    }

    let who = format!("{} {}", name.name(), name.surname());
    look_up_soon()?;
    if let Some(hook) = hook.filter(|_| !announce) {
        let link = discord.squad_link(&squad.id);
        let message = joined(&who, &squad.name, Some(&link));
        discord.send(hook, message.into())?;
    }

    Ok(Redirect::back().with("added", who))
}

/// A character's page. It shows only what happened since the squad added the character.
pub async fn show(
    auth: Auth<User>,
    mut squad: Squad,
    mut character: Character,
) -> laravel::Result<View> {
    auth.authorize(SquadPolicy::view, &squad).await?;

    character.load_member().await?;
    squad.load(Squad::coloured_tags).await?;
    let member = Member::alone(&squad, &character).await?;
    let kept = character.armory.history().await?;
    let story = Story::new(&kept, &member.profile, &character, &squad.name);
    let sheet = Sheet::of(&character.armory, &member.profile, &story.new_items).await?;
    let renders = character.visible_renders().get().await?;

    let path = links::character(&squad.id, &character.page_id);
    let looks: Vec<Look> = renders.iter().map(|r| Look::new(r, &path)).collect();
    let card = member.card(&squad.name, None);
    let version = (!squad.is_private())
        .then(|| member.card_version(&squad.name, renders.first().map(|r| r.id)));

    Ok(view(
        "character",
        data! {
            squad,
            private => squad.is_private(),
            squad_path => links::squad(&squad.id),
            freshness => member.freshness(),
            m => member,
            sheet,
            story,
            looks,
            card_path => version.map(|v| format!("{path}/card.png?v={v}")),
            card_alt => format!("{}: {}", card.name, card.headline),
            path,
            changes_days => CHANGES_DAYS,
        },
    ))
}

/// Fixes a character's name, typically one the Armory didn't know: its tags stay.
pub async fn update(
    squad: Squad,
    mut character: Character,
    Valid(form): Valid<NewName>,
) -> laravel::Result<Redirect> {
    let name: CharacterName = form.character.parse()?;
    if !character.rename(&squad, &name).await? {
        invalid!(character => format!("{name} is already in this squad"));
    }
    look_up_soon()?;

    Ok(Redirect::back())
}

pub async fn destroy(
    auth: Auth<User>,
    squad: Squad,
    character: Character,
) -> laravel::Result<Redirect> {
    auth.authorize(SquadPolicy::edit, &squad).await?;

    character.delete().await?;

    Ok(Redirect::back())
}
