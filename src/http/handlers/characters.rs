//! A squad's characters: adding one, its page, fixing its name, removing it.

use laravel::auth::Auth;
use laravel::config::Section;
use laravel::prelude::*;
use laravel::view::View;
use serde::Deserialize;
use zesquad_core::discord::joined;
use zesquad_core::{CharacterName, parse_tags};

use super::rosters;
use crate::config::services::BattleNet;
use crate::http::presenters::{Look, Member, Outcome, RowError, Sheet, Story};
use crate::models::{Character, Squad, User};
use crate::policies::SquadPolicy;
use crate::services::armory::look_up_soon;
use crate::services::discord::Discord;

#[derive(Deserialize)]
pub struct CharacterParam {
    pub character: i64,
}

#[derive(Deserialize)]
pub struct PageParam {
    pub page: String,
}

#[laravel::input]
pub struct NewCharacter {
    character: Option<String>,
    tags: Option<String>,
}

#[laravel::input]
pub struct NewName {
    character: Option<String>,
}

pub async fn store(
    auth: Auth<User>,
    squad: Squad,
    battlenet: Section<BattleNet>,
    discord: Inject<Discord>,
    request: Request,
) -> laravel::Result<Response> {
    auth.authorize(SquadPolicy::edit, &squad).await?;

    let input: NewCharacter = request.parse()?;
    let typed = input.character.unwrap_or_default();
    let tags = input.tags.unwrap_or_default();
    let (error_on, error) = match (typed.parse::<CharacterName>(), parse_tags(&tags)) {
        (Err(error), _) => ("character", format!("Check “{}”: {error}.", typed.trim())),
        (_, Err(error)) => ("tags", format!("Check the tags: {error}.")),
        (Ok(name), Ok(tags)) => {
            // With Armory lookups on, the sync posts the join once it knows who it is.
            let hook = squad.webhook();
            let announce = hook.is_some() && battlenet.is_enabled();
            if Character::add(&squad, &name, &tags, announce).await? {
                let who = format!("{} {}", name.name(), name.surname());
                look_up_soon()?;
                if let Some(hook) = hook.filter(|_| !announce) {
                    let link = discord.squad_link(&squad.id);
                    let message = joined(&who, &squad.name, Some(&link));
                    discord.send(hook, message.into())?;
                }
                let outcome = Outcome {
                    added: Some(who),
                    ..Outcome::default()
                };

                return rosters::changed(&request, &auth, squad, outcome).await;
            }
            ("character", format!("{name} is already in this squad."))
        }
    };
    let outcome = Outcome {
        error: Some(error),
        error_on,
        character_input: typed,
        tags_input: tags,
        ..Outcome::default()
    };

    rosters::changed(&request, &auth, squad, outcome).await
}

/// A character's page. It shows only what happened since the squad added the character.
pub async fn show(
    auth: Auth<User>,
    mut squad: Squad,
    Params(PageParam { page }): Params<PageParam>,
) -> laravel::Result<View> {
    auth.authorize(SquadPolicy::view, &squad).await?;

    let on_page = squad.characters().filter(Character::page_id.eq(&page));
    let mut character = on_page.first_or_fail().await?;
    character.load_member().await?;
    squad.load(Squad::coloured_tags).await?;
    let member = Member::alone(&squad, &character).await?;
    let kept = character.armory.history().await?;
    let story = Story::new(&kept, &member.profile, &character, &squad.name);
    let sheet = Sheet::of(&character.armory, &member.profile, &story.new_items).await?;
    let renders = character.visible_renders().get().await?;

    let path = member.link.clone().unwrap_or_default();
    let looks: Vec<Look> = renders.iter().map(|r| Look::new(r, &path)).collect();
    let card = member.card(&squad.name, None);
    let version = (!squad.is_private())
        .then(|| member.card_version(&squad.name, renders.first().map(|r| r.id)));

    Ok(view(
        "character",
        data! {
            squad,
            private => squad.is_private(),
            squad_path => crate::links::squad(&squad.id),
            freshness => member.freshness(),
            m => member,
            sheet,
            story,
            looks,
            card_path => version.map(|v| format!("{path}/card.png?v={v}")),
            card_alt => format!("{}: {}", card.name, card.headline),
            path,
            changes_days => crate::http::presenters::CHANGES_DAYS,
        },
    ))
}

/// Fixes a character's name, typically one the Armory didn't know: its tags stay.
pub async fn update(
    auth: Auth<User>,
    squad: Squad,
    Params(CharacterParam { character: id }): Params<CharacterParam>,
    request: Request,
) -> laravel::Result<Response> {
    auth.authorize(SquadPolicy::edit, &squad).await?;

    let input: NewName = request.parse()?;
    let typed = input.character.unwrap_or_default();
    let error = match typed.parse::<CharacterName>() {
        Ok(name) => {
            let renamed = match squad.characters().find(id).await? {
                Some(mut character) => character.rename(&squad, &name).await?,
                None => true,
            };
            (!renamed).then(|| format!("{name} is already in this squad"))
        }
        Err(error) => Some(error.to_string()),
    };
    if error.is_none() {
        look_up_soon()?;
    }
    let outcome = Outcome {
        row_error: error.map(|message| RowError {
            id,
            field: "name",
            message,
            input: typed,
        }),
        ..Outcome::default()
    };

    rosters::changed(&request, &auth, squad, outcome).await
}

pub async fn destroy(
    auth: Auth<User>,
    squad: Squad,
    Params(CharacterParam { character: id }): Params<CharacterParam>,
    request: Request,
) -> laravel::Result<Response> {
    auth.authorize(SquadPolicy::edit, &squad).await?;

    if let Some(character) = squad.characters().find(id).await? {
        character.delete().await?;
    }

    rosters::changed(&request, &auth, squad, Outcome::default()).await
}
