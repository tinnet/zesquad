use laravel::db::Transaction;

/// What Battle.net's Armory said about guilds, kept as it said it.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("guilds", |table| {
            table.text("region");
            table.text("slug");
            table.text("status").default("pending");
            table.big_integer("fetched_at").nullable();
            table.text("error").nullable();
            // Guilds nobody opens any more stop being refreshed.
            table.big_integer("viewed_at");

            table.primary(["region", "slug"]);
        })
        .await?;

    tx.schema()
        .create("guild_documents", |table| {
            table.text("region");
            table.text("slug");
            table.text("endpoint");
            table.text("body");

            table.primary(["region", "slug", "endpoint"]);
            table
                .foreign(["region", "slug"])
                .references("guilds", ["region", "slug"])
                .cascade_on_delete();
        })
        .await
}
