use laravel::prelude::*;
use laravel::queue::{IntoMiddleware, Queueable, job};

use super::middleware::give_up_when_refused;
use crate::models::{ArmoryRender, StaleCard};
use crate::services::discord::Discord;

/// Gives a card posted with a character's old look the new one, then forgets it.
#[derive(Queueable)]
pub struct UpdateCard {
    pub card: StaleCard,
}

#[job(
    tries = 5,
    backoff = [10.seconds(), 1.minutes(), 5.minutes(), 15.minutes()],
    unique_for = 1.hours(),
)]
impl UpdateCard {
    fn unique_id(&self) -> i64 {
        self.card.id
    }

    #[expect(clippy::unused_self, reason = "the queue calls it on the job")]
    fn middleware(&self) -> impl IntoMiddleware {
        give_up_when_refused
    }

    async fn handle(self, discord: Inject<Discord>) -> laravel::Result<()> {
        let png = ArmoryRender::newest_png(self.card.armory_character_id).await?;
        if let Some(png) = png {
            discord.edit_picture(&self.card, png).await?;
        }

        self.card.delete().await.map(drop)
    }

    async fn failed(self, _error: &laravel::Error) -> laravel::Result<()> {
        self.card.delete().await.map(drop)
    }
}
