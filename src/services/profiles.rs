//! What the Armory said about characters, parsed. A squad's page asks every 3 seconds while a
//! lookup runs, so documents are only read and parsed again once newer ones are stored.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use laravel::container::singleton;

use crate::models::{Armory, ArmoryCharacter};

/// When the documents were fetched, in seconds, and the status, which tells apart two fetches
/// in the same second that stored different results (found, then not found).
type Version = (i64, Option<String>);

/// One entry per character ever shown; a character is a few KB parsed.
#[derive(Default)]
pub struct Profiles(Mutex<HashMap<ArmoryCharacter, (Version, Armory)>>);

#[singleton]
async fn profiles() -> laravel::Result<Profiles> {
    Ok(Profiles::default())
}

impl Profiles {
    pub async fn of(&self, who: ArmoryCharacter, version: Version) -> laravel::Result<Armory> {
        if let Some(armory) = self.kept(&who, &version) {
            return Ok(armory);
        }

        let armory = who.load().await?;
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(who, (version, armory.clone()));

        Ok(armory)
    }

    fn kept(&self, who: &ArmoryCharacter, version: &Version) -> Option<Armory> {
        let kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);

        kept.get(who)
            .filter(|(of, _)| of == version)
            .map(|(_, armory)| armory.clone())
    }
}
