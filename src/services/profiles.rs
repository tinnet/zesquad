//! What the Armory said about characters, parsed. A squad's page asks every 3 seconds while a
//! lookup runs, so documents are only read and parsed again once newer ones are stored.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use laravel::container::singleton;
use laravel::time::Timestamp;
use zesquad_core::refresh::Status;

use crate::models::{Armory, ArmoryCharacter, ArmoryDocument};

/// When the documents were fetched, and what came of it.
type Version = (Timestamp, Status);

/// By the character's id; one entry per character ever shown, a few KB parsed.
#[derive(Default)]
pub struct Profiles(Mutex<HashMap<i64, (Version, Armory)>>);

#[singleton]
async fn profiles() -> laravel::Result<Profiles> {
    Ok(Profiles::default())
}

impl Profiles {
    /// What the stored documents of these characters say, by the character's id. The ones never
    /// fetched have none and are left out.
    pub async fn of(
        &self,
        characters: impl IntoIterator<Item = &ArmoryCharacter>,
    ) -> laravel::Result<HashMap<i64, Armory>> {
        let mut armories = HashMap::new();
        let mut newer = HashMap::new();
        for character in characters {
            let Some(fetched_at) = character.fetched_at else {
                continue;
            };
            let version = (fetched_at, *character.status);
            if let Some(armory) = self.kept(character.id, version) {
                armories.insert(character.id, armory);
            } else {
                newer.insert(character.id, (version, Vec::new()));
            }
        }
        if newer.is_empty() {
            return Ok(armories);
        }

        let documents = ArmoryDocument::query()
            .filter(ArmoryDocument::armory_character_id.is_in(newer.keys()))
            .get()
            .await?;
        for document in documents {
            if let Some((_, documents)) = newer.get_mut(&document.armory_character_id) {
                documents.push((document.endpoint.0, document.body));
            }
        }
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        for (id, (version, documents)) in newer {
            let armory = Armory::parse(documents);
            kept.insert(id, (version, armory.clone()));
            armories.insert(id, armory);
        }

        Ok(armories)
    }

    fn kept(&self, id: i64, version: Version) -> Option<Armory> {
        let kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);

        kept.get(&id)
            .filter(|(of, _)| *of == version)
            .map(|(_, armory)| armory.clone())
    }
}
