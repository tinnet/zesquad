use laravel::db::Transaction;

/// What Battle.net's Armory said about characters, kept as it said it.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("armory", |table| {
            table.text("region");
            table.text("char_key");
            table.text("status").default("pending");
            table.big_integer("fetched_at").nullable();
            table.text("error").nullable();

            table.primary(["region", "char_key"]);
        })
        .await?;

    tx.schema()
        .create("armory_documents", |table| {
            table.text("region");
            table.text("char_key");
            table.text("endpoint");
            table.text("body");

            table.primary(["region", "char_key", "endpoint"]);
            table
                .foreign(["region", "char_key"])
                .references("armory", ["region", "char_key"])
                .cascade_on_delete();
        })
        .await?;

    // Every version of a document, oldest first, for a character's history.
    tx.schema()
        .create("armory_snapshots", |table| {
            table.id();
            table.text("region");
            table.text("char_key");
            table.text("endpoint");
            table.big_integer("fetched_at");
            table.text("body");

            table.index(["region", "char_key", "endpoint", "id"]);
        })
        .await?;

    tx.schema()
        .create("armory_renders", |table| {
            table.id();
            table.text("region");
            table.text("char_key");
            table.big_integer("fetched_at");
            table.big_integer("level").nullable();
            table.binary("png");

            table.index(["region", "char_key", "id"]);
        })
        .await?;

    // Characters whose new look Blizzard hasn't drawn yet, and the Discord cards that wait for it.
    tx.schema()
        .create("render_waits", |table| {
            table.text("region");
            table.text("char_key");
            table.big_integer("since");
            table.big_integer("until");
            table.text("last_modified").nullable();

            table.primary(["region", "char_key"]);
        })
        .await?;

    tx.schema()
        .create("stale_cards", |table| {
            table.id();
            table.text("region");
            table.text("char_key");
            table.text("webhook");
            table.text("message_id");
            table.text("body");

            table.index(["region", "char_key"]);
        })
        .await
}
