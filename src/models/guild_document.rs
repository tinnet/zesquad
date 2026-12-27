use laravel::model::{BelongsTo, model};
use serde_json::Value;
use zesquad_core::guild::Endpoint;

use super::{Guild, Text};

/// One of the documents the Armory last sent about a guild, as it sent it.
#[model]
pub struct GuildDocument {
    pub id: i64,
    pub guild_id: i64,
    pub endpoint: Text<Endpoint>,
    pub body: Value,

    #[belongs_to]
    pub guild: BelongsTo<Guild>,
}
