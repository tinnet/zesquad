use laravel::model::model;
use laravel::time::Timestamp;

/// A character's render is behind: Blizzard hasn't drawn its new look yet.
#[model]
pub struct RenderWait {
    pub id: i64,
    pub armory_character_id: i64,
    /// Wanted is a render drawn since then.
    pub since: Timestamp,
    /// When to give up.
    pub until: Timestamp,
    /// The old render's, so it isn't downloaded again.
    pub last_modified: Option<String>,
}
