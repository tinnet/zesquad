use laravel::model::model;
use serde_json::Value;
use zesquad_core::armory::Endpoint;

use super::Text;

/// What the Armory last said about a character at one endpoint. Tens of KB, so nothing loads
/// these along with a character; `services::profiles` keeps them parsed.
#[model]
pub struct ArmoryDocument {
    pub id: i64,
    pub armory_character_id: i64,
    pub endpoint: Text<Endpoint>,
    pub body: Value,
}
