use laravel::model::model;
use laravel::time::Timestamp;
use zesquad_core::Region;

use super::Text;

/// A region's stored market overview (see `services::rankings`).
#[model]
pub struct AuctionRanking {
    pub id: i64,
    pub region: Text<Region>,
    /// The format and rules it was ranked with.
    pub version: i64,
    /// What it was ranked from: the houses and how far their data went.
    pub source: String,
    pub ranked: serde_json::Value,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
