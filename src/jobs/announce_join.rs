use laravel::model::update;
use laravel::prelude::*;
use laravel::queue::{IntoMiddleware, Queueable, job};

use super::middleware::give_up_when_refused;
use crate::models::Character;
use crate::services::discord::Discord;

/// Tells a squad's Discord channel who joined, once their first look-up is done.
#[derive(Queueable)]
pub struct AnnounceJoin {
    pub character: Character,
}

#[job(
    tries = 5,
    backoff = [10.seconds(), 1.minutes(), 5.minutes(), 15.minutes()],
    unique_for = 1.hours(),
)]
impl AnnounceJoin {
    fn unique_id(&self) -> i64 {
        self.character.id
    }

    #[expect(clippy::unused_self, reason = "the queue calls it on the job")]
    fn middleware(&self) -> impl IntoMiddleware {
        give_up_when_refused
    }

    async fn handle(mut self, discord: Inject<Discord>) -> laravel::Result<()> {
        if !self.character.announce_join {
            return Ok(());
        }
        discord.announce_join(&mut self.character).await?;

        announced(self.character).await
    }

    async fn failed(self, _error: &laravel::Error) -> laravel::Result<()> {
        announced(self.character).await
    }
}

async fn announced(mut character: Character) -> laravel::Result<()> {
    update!(character {
        announce_join: false
    })
    .await
}
