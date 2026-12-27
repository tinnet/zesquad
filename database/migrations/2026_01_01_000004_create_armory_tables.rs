use laravel::db::Transaction;

/// What Battle.net's Armory said about characters, kept as it said it.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("armory_characters", |table| {
            table.id();
            table.text("region");
            // Lower-case name-surname, see CharacterName::key.
            table.text("key");
            table.text("status").default("pending");
            table.timestamp("fetched_at").nullable();
            table.text("error").nullable();
            table.timestamps();

            table.unique(["region", "key"]);
        })
        .await?;

    tx.schema()
        .create("armory_documents", |table| {
            table.id();
            table
                .foreign_id("armory_character_id")
                .constrained()
                .cascade_on_delete();
            table.text("endpoint");
            table.json("body");

            table.unique(["armory_character_id", "endpoint"]);
        })
        .await?;

    // Every version of a document, oldest first, for a character's history.
    tx.schema()
        .create("armory_snapshots", |table| {
            table.id();
            table
                .foreign_id("armory_character_id")
                .constrained()
                .cascade_on_delete();
            table.text("endpoint");
            table.json("body");
            table.timestamp("fetched_at");

            table.index(["armory_character_id", "endpoint", "id"]);
        })
        .await?;

    // The levels a character was seen at: rosters ask for them, and reading them out of the
    // snapshots would mean parsing one for every login.
    tx.schema()
        .create("armory_levels", |table| {
            table.id();
            table
                .foreign_id("armory_character_id")
                .constrained()
                .cascade_on_delete();
            table.integer("level");
            table.timestamp("seen_at");

            table.index(["armory_character_id", "id"]);
        })
        .await?;

    tx.schema()
        .create("armory_renders", |table| {
            table.id();
            table
                .foreign_id("armory_character_id")
                .constrained()
                .cascade_on_delete();
            table.integer("level").nullable();
            table.timestamp("fetched_at");

            table.index(["armory_character_id", "id"]);
        })
        .await?;

    // Apart from the renders, so listing those doesn't read the pictures.
    tx.schema()
        .create("render_pictures", |table| {
            table.id();
            table
                .foreign_id("armory_render_id")
                .unique()
                .constrained()
                .cascade_on_delete();
            table.binary("png");
        })
        .await?;

    // Characters whose new look Blizzard hasn't drawn yet, and the Discord cards that wait for it.
    tx.schema()
        .create("render_waits", |table| {
            table.id();
            table
                .foreign_id("armory_character_id")
                .unique()
                .constrained()
                .cascade_on_delete();
            table.timestamp("since");
            table.timestamp("until");
            table.text("last_modified").nullable();
        })
        .await?;

    tx.schema()
        .create("stale_cards", |table| {
            table.id();
            table
                .foreign_id("armory_character_id")
                .index()
                .constrained()
                .cascade_on_delete();
            table.text("webhook");
            table.text("message_id");
            table.json("body");
        })
        .await
}
