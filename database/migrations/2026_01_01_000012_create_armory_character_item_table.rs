use laravel::db::Transaction;

/// Every item a character was ever seen wearing.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("armory_character_item", |table| {
            table
                .foreign_id("armory_character_id")
                .constrained()
                .cascade_on_delete();
            table.foreign_id("item_id").constrained();

            table.unique(["armory_character_id", "item_id"]);
        })
        .await
}
