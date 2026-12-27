use laravel::prelude::*;
use laravel::queue::{IntoMiddleware, Queueable, job};
use serde_json::Value;

use super::middleware::give_up_when_refused;
use crate::models::{ArmoryCharacter, Squad};
use crate::services::discord::Discord;

/// Posts a card about a character to a squad's Discord channel. The webhook is a secret: it's
/// read from the squad when the card is posted, never kept in the queue.
#[derive(Queueable)]
pub struct PostCard {
    pub squad: Squad,
    pub character: ArmoryCharacter,
    /// The message's JSON; the character's render is added when it's posted.
    pub card: Value,
}

#[job(tries = 5, backoff = [10.seconds(), 1.minutes(), 5.minutes(), 15.minutes()])]
impl PostCard {
    #[expect(clippy::unused_self, reason = "the queue calls it on the job")]
    fn middleware(&self) -> impl IntoMiddleware {
        give_up_when_refused
    }

    async fn handle(self, discord: Inject<Discord>) -> laravel::Result<()> {
        // The channel may have gone away since.
        let Some(webhook) = self.squad.webhook() else {
            return Ok(());
        };

        discord
            .post_card(&webhook, &self.character, self.card)
            .await
    }
}
