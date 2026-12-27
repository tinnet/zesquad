//! Where a squad's news goes on Discord.

use laravel::auth::Auth;
use laravel::http::StatusCode;
use laravel::model::update;
use laravel::prelude::*;
use zesquad_core::discord::{Webhook, hello};

use super::squad_settings::{self, Problems};
use crate::links;
use crate::models::{Squad, User};
use crate::policies::SquadPolicy;
use crate::services::discord::Discord;

#[laravel::input]
pub struct NewWebhook {
    webhook: Option<String>,
}

/// Keeps the squad's webhook, after posting a hello there so whoever pastes it sees it works. A
/// bad URL or one Discord refuses comes back as an error and isn't kept.
pub async fn store(
    auth: Auth<User>,
    mut squad: Squad,
    discord: Inject<Discord>,
    request: Request,
) -> laravel::Result<Response> {
    auth.authorize(SquadPolicy::configure, &squad).await?;

    let input: NewWebhook = request.parse()?;
    let error = match Webhook::parse(&input.webhook.unwrap_or_default()) {
        Err(error) => error.to_string(),
        Ok(hook) => {
            let hello = hello(&squad.name, Some(&discord.squad_link(&squad.id)));
            match discord.post(&hook, &hello.into()).await {
                Ok(_) => {
                    update!(squad {
                        discord_webhook: Some(hook.path())
                    })
                    .await?;
                    return Ok(Redirect::to(links::settings(&squad.id)).into_response());
                }
                Err(error) => {
                    tracing::info!(%error, "discord webhook refused");
                    "Discord didn't take a message on that webhook: check it still exists, or \
                     copy its URL again"
                        .to_owned()
                }
            }
        }
    };
    let problems = Problems {
        discord: Some(error),
        ..Problems::default()
    };
    let page = squad_settings::page(&auth, &squad, problems).await?;

    Ok((StatusCode::UNPROCESSABLE_ENTITY, page).into_response())
}

pub async fn destroy(auth: Auth<User>, mut squad: Squad) -> laravel::Result<Redirect> {
    auth.authorize(SquadPolicy::configure, &squad).await?;

    update!(squad {
        discord_webhook: None
    })
    .await?;

    Ok(Redirect::to(links::settings(&squad.id)))
}
