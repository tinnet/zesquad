//! Where a squad's news goes on Discord.

use laravel::auth::Auth;
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::invalid;
use zesquad_core::discord::{Webhook, hello};

use super::settings;
use crate::http::rules::parsed_by;
use crate::models::{Squad, User};
use crate::policies::SquadPolicy;
use crate::services::discord::Discord;

#[laravel::input]
#[validate(authorize(SquadPolicy::configure, route))]
pub struct NewWebhook {
    #[validate(parsed_by(Webhook::parse))]
    webhook: String,
}

/// Keeps the squad's webhook, after posting a hello there so whoever pastes it sees it works. One
/// Discord refuses isn't kept.
pub async fn store(
    mut squad: Squad,
    discord: Inject<Discord>,
    Valid(form): Valid<NewWebhook>,
) -> laravel::Result<Redirect> {
    let hook = Webhook::parse(&form.webhook)?;
    let hello = hello(&squad.name, Some(&discord.squad_link(&squad.id)));
    if let Err(error) = discord.post(&hook, &hello.into()).await {
        tracing::info!(%error, "discord webhook refused");
        invalid!(
            webhook => "Discord didn't take a message on that webhook: check it still exists, or \
                        copy its URL again"
        );
    }
    update!(squad {
        discord_webhook: Some(hook.path())
    })
    .await?;

    Ok(redirect!(settings::edit, &squad))
}

pub async fn destroy(auth: Auth<User>, mut squad: Squad) -> laravel::Result<Redirect> {
    auth.authorize(SquadPolicy::configure, &squad).await?;

    update!(squad {
        discord_webhook: None
    })
    .await?;

    Ok(redirect!(settings::edit, &squad))
}
