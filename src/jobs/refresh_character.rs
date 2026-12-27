use laravel::prelude::*;
use laravel::queue::{Queueable, job};

use crate::models::ArmoryCharacter;
use crate::services::armory::ArmorySync;

/// Asks the Armory about a character.
#[derive(Queueable)]
pub struct RefreshCharacter {
    pub character: ArmoryCharacter,
}

#[job(
    tries = 3,
    backoff = 10.seconds(),
    timeout = 3.minutes(),
    unique_for = 15.minutes()
)]
impl RefreshCharacter {
    fn unique_id(&self) -> i64 {
        self.character.id
    }

    async fn handle(mut self, armory: Inject<ArmorySync>) -> laravel::Result<()> {
        armory.refresh(&mut self.character).await
    }

    /// Else it would be due again at once.
    async fn failed(mut self, error: &laravel::Error) -> laravel::Result<()> {
        self.character.failed(&error.to_string()).await
    }
}
