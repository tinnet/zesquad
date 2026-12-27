use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("characters", |table| {
            table.id();
            // The id in its page's URL.
            table.text("page_id").unique();
            table.text("squad_id").references("squads").cascade_on_delete();
            table.foreign_id("armory_character_id").constrained();
            table.text("name");
            table.text("surname");
            table.timestamp("added_at");
            // Its joining still has to be posted to Discord.
            table.boolean("announce_join").default(false);
            table.timestamps();

            table.unique(["squad_id", "armory_character_id"]);
            table.index(["armory_character_id"]);
        })
        .await?;

    tx.schema()
        .create("tags", |table| {
            table.id();
            table.text("squad_id").references("squads").cascade_on_delete();
            // Lower-case, for comparing; the label is as first entered.
            table.text("key");
            table.text("label");
            table.text("colour").nullable();
            table.timestamps();

            table.unique(["squad_id", "key"]);
        })
        .await?;

    tx.schema()
        .create("character_tag", |table| {
            table
                .foreign_id("character_id")
                .constrained()
                .cascade_on_delete();
            table.foreign_id("tag_id").constrained().cascade_on_delete();

            table.unique(["character_id", "tag_id"]);
            table.index(["tag_id"]);
        })
        .await
}
