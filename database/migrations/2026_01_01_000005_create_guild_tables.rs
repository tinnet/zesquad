use laravel::db::Transaction;

/// Guilds whose page someone opened, and what Battle.net's Armory said about them.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("guilds", |table| {
            table.id();
            table.string("region");
            table.string("slug");
            table.string("status").default("pending");
            table.timestamp("fetched_at").nullable();
            table.text("error").nullable();
            table.timestamp("viewed_at");
            table.timestamps();

            table.unique(["region", "slug"]);
        })
        .await?;

    tx.schema()
        .create("guild_documents", |table| {
            table.id();
            table.foreign_id("guild_id").constrained().cascade_on_delete();
            table.string("endpoint");
            table.json("body");

            table.unique(["guild_id", "endpoint"]);
        })
        .await
}
