use laravel::model::{BelongsTo, model};
use serde_json::Value;

use super::Item;

/// All that item data says about an item, so showing another field of it needs no refetch. A few
/// KB, so it's kept apart from the items, which are read by the thousand.
#[model]
pub struct ItemDocument {
    pub id: i64,
    pub item_id: u32,
    pub body: Value,

    #[belongs_to]
    pub item: BelongsTo<Item>,
}
