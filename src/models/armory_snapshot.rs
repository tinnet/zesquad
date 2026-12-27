use laravel::model::model;
use laravel::time::Timestamp;
use serde_json::Value;
use zesquad_core::armory::Endpoint;

use super::Text;

/// A version of a document: one is kept each time the Armory says something else than before.
#[model]
pub struct ArmorySnapshot {
    pub id: i64,
    pub armory_character_id: i64,
    pub endpoint: Text<Endpoint>,
    pub body: Value,
    pub fetched_at: Timestamp,
}
