use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("squads", |table| {
            table.text("id").primary();
            table.text("name");
            table.text("region").nullable();
            table
                .enumeration("visibility", ["open", "private", "unlisted", "public"])
                .default("open");
            table.text("invite_token").nullable().unique();
            table.text("discord_webhook").nullable();
            table.big_integer("created_at");
        })
        .await?;

    tx.schema()
        .create("squad_members", |table| {
            table.text("squad_id").references("squads").cascade_on_delete();
            table.foreign_id("user_id").constrained().cascade_on_delete();
            table.enumeration("role", ["owner", "member"]);
            table.big_integer("joined_at");

            table.primary(["squad_id", "user_id"]);
            table.index(["user_id"]);
        })
        .await?;

    // A squad has one owner.
    tx.query(
        "CREATE UNIQUE INDEX squad_members_owner ON squad_members (squad_id) WHERE role = 'owner'",
    )
    .statement()
    .await?;

    tx.schema()
        .create("characters", |table| {
            table.id();
            // The id in its page's URL.
            table.text("page_id").nullable().unique();
            table.text("squad_id").references("squads").cascade_on_delete();
            table.text("region");
            table.text("name");
            table.text("surname");
            // Lower-case name-surname, see CharacterName::key.
            table.text("char_key");
            table.big_integer("added_at");
            // Its joining still has to be posted to Discord.
            table.boolean("announce_join").default(false);

            table.unique(["squad_id", "region", "char_key"]);
        })
        .await?;

    tx.schema()
        .create("character_tags", |table| {
            table.foreign_id("character_id").constrained().cascade_on_delete();
            // Lower-case, for comparing; the label is as first entered.
            table.text("tag_key");
            table.text("label");

            table.primary(["character_id", "tag_key"]);
        })
        .await?;

    tx.schema()
        .create("tag_colours", |table| {
            table.text("squad_id").references("squads").cascade_on_delete();
            table.text("tag_key");
            table.text("colour");

            table.primary(["squad_id", "tag_key"]);
        })
        .await
}
