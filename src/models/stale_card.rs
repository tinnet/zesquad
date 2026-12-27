use laravel::model::model;
use serde_json::Value;

/// A Discord card posted with a render that was behind, to edit when the new one comes.
#[model]
pub struct StaleCard {
    pub id: i64,
    pub armory_character_id: i64,
    /// The webhook's path.
    #[serde(skip)]
    pub webhook: String,
    pub message_id: String,
    /// The JSON it was posted with.
    pub body: Value,
}
