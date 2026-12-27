use laravel::model::model;
use laravel::time::Timestamp;

/// A level a character reached, as far as anyone looked: one is kept each time it's another than
/// the last time.
#[model]
pub struct ArmoryLevel {
    pub id: i64,
    pub armory_character_id: i64,
    pub level: u64,
    pub seen_at: Timestamp,
}
