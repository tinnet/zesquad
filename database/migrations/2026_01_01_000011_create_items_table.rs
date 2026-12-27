use laravel::db::Transaction;

/// Item details from Battle.net's static game data (see `zesquad_core::items`), for every item
/// seen at an auction house. The same in every region.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("items", |table| {
            table.big_integer("id").primary();
            // Last time Battle.net was asked about it; NULL until it has been.
            table.big_integer("fetched_at").nullable().index();
            // Which item data had it: 'forever' or 'classic'. NULL when none had it, or not
            // asked yet; so are the details.
            table.text("source").nullable();
            table.text("name").nullable();
            table.text("quality").nullable();
            table.big_integer("class_id").nullable();
            table.big_integer("subclass_id").nullable();
            // What a vendor pays, copper, so listings below it are found without reading every
            // document. NULL when it can't be sold.
            table.big_integer("sell_price").nullable();
            // The whole document, so showing another field needs no refetch.
            table.text("json").nullable();
            // Why the last ask failed; NULL when it worked (found or not).
            table.text("error").nullable();

            // The icon's file id. Looked up apart from the details, since Forever's media has
            // icons for items its item data lacks.
            table.big_integer("icon").nullable();
            table.big_integer("icon_fetched_at").nullable().index();
            table.text("icon_error").nullable();
        })
        .await
}
