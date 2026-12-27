use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("squads", |table| {
            // Random: it's the squad's link.
            table.text("id").primary();
            table.text("name").collation("nocase");
            table.text("region");
            table
                .enumeration("visibility", ["open", "private", "unlisted", "public"])
                .default("open");
            table.text("invite_token").nullable().unique();
            table.text("discord_webhook").nullable();
            table.timestamps();
        })
        .await?;

    tx.schema()
        .create("squad_members", |table| {
            table.id();
            table.text("squad_id").references("squads").cascade_on_delete();
            table.foreign_id("user_id").constrained().cascade_on_delete();
            table.enumeration("role", ["owner", "member"]);
            table.timestamps();

            table.unique(["squad_id", "user_id"]);
            table.index(["user_id"]);
        })
        .await?;

    // A squad has one owner. The schema builder has no indexes on some of the rows.
    tx.query(
        "CREATE UNIQUE INDEX squad_members_owner ON squad_members (squad_id) WHERE role = 'owner'",
    )
    .statement()
    .await
    .map(drop)
}
