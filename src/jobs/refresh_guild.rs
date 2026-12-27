use laravel::prelude::*;
use laravel::queue::{Queueable, job};

use crate::models::Guild;
use crate::services::guild_sync::GuildSync;

/// Asks the Armory about a guild.
#[derive(Queueable)]
pub struct RefreshGuild {
    pub guild: Guild,
}

#[job(
    tries = 3,
    backoff = 10.seconds(),
    timeout = 3.minutes(),
    unique_for = 15.minutes()
)]
impl RefreshGuild {
    fn unique_id(&self) -> i64 {
        self.guild.id
    }

    async fn handle(mut self, guilds: Inject<GuildSync>) -> laravel::Result<()> {
        guilds.refresh(&mut self.guild).await
    }

    /// Else it would be due again at once.
    async fn failed(mut self, error: &laravel::Error) -> laravel::Result<()> {
        self.guild.failed(error).await
    }
}
