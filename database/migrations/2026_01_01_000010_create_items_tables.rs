use laravel::db::Transaction;

/// Item details from Battle.net's static game data (see `zesquad_core::items`), for every item
/// seen at an auction house. The same in every region.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("items", |table| {
            // Battle.net's.
            table.big_integer("id").primary();
            // Last time Battle.net was asked about it; NULL until it has been.
            table.timestamp("fetched_at").nullable().index();
            // Which item data had it: 'forever' or 'classic'. NULL when none had it, or not
            // asked yet; so are the details.
            table.text("source").nullable();
            table.text("name").nullable();
            table.text("quality").nullable();
            table.big_integer("class_id").nullable();
            table.big_integer("subclass_id").nullable();
            table.big_integer("level").nullable();
            // What a vendor pays for one, copper; NULL when it can't be sold.
            table.big_integer("sell_price").nullable();
            // What a vendor charges for so many of it, copper.
            table.big_integer("purchase_price").nullable();
            table.big_integer("purchase_quantity").nullable();
            // Why the last ask failed; NULL when it worked (found or not).
            table.text("error").nullable();

            // The icon's file id. Looked up apart from the details, since Forever's media has
            // icons for items its item data lacks.
            table.big_integer("icon").nullable();
            table.timestamp("icon_fetched_at").nullable().index();
            table.text("icon_error").nullable();

            table.index(["class_id", "subclass_id"]);
        })
        .await?;

    // Each found item's whole document, so showing another field needs no refetch. A few KB
    // each: apart from the items, which are read by the thousand.
    tx.schema()
        .create("item_documents", |table| {
            table.id();
            table
                .foreign_id("item_id")
                .unique()
                .constrained()
                .cascade_on_delete();
            table.json("body");
        })
        .await
}
