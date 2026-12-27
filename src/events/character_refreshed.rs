use std::collections::HashSet;
use std::sync::Arc;

use laravel::event::Event;
use zesquad_core::armory::Profile;

use crate::models::ArmoryCharacter;

/// The Armory answered for a character, and it's stored.
#[derive(Event)]
pub struct CharacterRefreshed {
    pub character: ArmoryCharacter,
    /// What was known about it until now.
    pub before: Arc<Profile>,
    pub after: Arc<Profile>,
    /// The ids of everything it was seen wearing until now.
    pub worn: HashSet<u64>,
}
