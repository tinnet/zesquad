use laravel::event::{Event, listener};
use laravel::prelude::*;
use zesquad_core::discord;

use crate::events::CharacterRefreshed;
use crate::jobs::PostCard;
use crate::models::{Character, Squad};
use crate::services::discord::Discord;

/// Tells every squad with the character and a Discord channel what's new about it, if anything.
#[listener]
pub async fn post_news(
    event: Event<CharacterRefreshed>,
    discord: Inject<Discord>,
) -> laravel::Result<()> {
    let Some(news) = discord::news(&event.before, &event.after, &event.worn) else {
        return Ok(());
    };
    let characters = event
        .character
        .characters()
        .with_required_where(Character::squad, Squad::discord_webhook.is_not_null())
        .order_by(Character::squad_id)
        .get()
        .await?;

    for character in &characters {
        let squad = Squad::clone(&character.squad);
        let card = discord.card(character, &squad, &event.after, |post| {
            discord::message(&news, post)
        });
        PostCard {
            squad,
            character: event.character.clone(),
            card,
        }
        .dispatch()
        .await?;
    }

    Ok(())
}
