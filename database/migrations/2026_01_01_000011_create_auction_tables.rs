use laravel::db::Transaction;

/// Auction house prices, per house (see `zesquad_core::auctions`). Prices are copper per unit,
/// days are counted since the epoch (UTC).
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // Where following each house stands.
    tx.schema()
        .create("auction_houses", |table| {
            table.id();
            table.string("region");
            // Battle.net's id of the house, the same in every region.
            table.integer("number");
            // Last time the house was asked for, successfully or not.
            table.timestamp("checked_at").nullable();
            // The last stored snapshot's fingerprint: a dump with the same one isn't stored again.
            table.string("fingerprint").nullable();
            // The last day condensed into auction_days.
            table.big_integer("condensed_through").nullable();
            // Why the last check failed; NULL when it worked.
            table.text("error").nullable();
            // Battle.net's Last-Modified of each dump in the last stored snapshot, sent back as
            // If-Modified-Since so a dump that hasn't changed isn't downloaded again.
            table.string("items_modified").nullable();
            table.string("commodities_modified").nullable();

            table.unique(["region", "number"]);
        })
        .await?;

    // About hourly, kept for two weeks.
    tx.schema()
        .create("auction_snapshots", |table| {
            table.id();
            table
                .foreign_id("auction_house_id")
                .constrained()
                .cascade_on_delete();
            table.timestamp("taken_at");
            table.integer("items_count");
            // How many seconds before it the snapshot it was compared with was taken, and the
            // units the whole house sold in between; NULL when it wasn't compared (the first, or
            // after a gap).
            table.big_integer("compared").nullable();
            table.big_integer("sold").nullable();

            table.unique(["auction_house_id", "taken_at"]);
        })
        .await?;

    // A finished day of a house, kept for good.
    tx.schema()
        .create("auction_days", |table| {
            table.id();
            table
                .foreign_id("auction_house_id")
                .constrained()
                .cascade_on_delete();
            table.big_integer("day");
            // How many of its seconds were compared, so its sales can be read as a rate; NULL
            // when none were.
            table.big_integer("compared").nullable();

            table.unique(["auction_house_id", "day"]);
        })
        .await?;

    for table in PER_ITEM {
        tx.query(table).statement().await?;
    }

    // The auctions in each house's last stored snapshot, to compare the next dump with:
    // zesquad_core::sales::encode, zstd-compressed, a few MB for a big house.
    tx.schema()
        .create("auction_listings", |table| {
            table.id();
            table
                .foreign_id("auction_house_id")
                .unique()
                .constrained()
                .cascade_on_delete();
            // When Battle.net made the dumps.
            table.timestamp("taken_at");
            table.binary("listings");
        })
        .await?;

    // Each region's overview, ranked after its data changes, so the page reads a few kilobytes
    // instead of ranking ~90k rows on every visit. Rows can be deleted at any time and are
    // ranked again (see services::rankings).
    tx.schema()
        .create("auction_rankings", |table| {
            table.id();
            table.string("region").unique();
            // The format and rules it was ranked with (services::rankings::VERSION).
            table.integer("version");
            // What it was ranked from: each house's latest snapshot and last condensed day, and
            // when item details last changed (JSON, compared as is).
            table.text("source");
            table.json("ranked");
            table.timestamps();
        })
        .await
}

/// The big tables, a row per item: tens of millions. Raw SQL for `WITHOUT ROWID`, which the
/// schema builder doesn't have: without an id and an index beside it they're half the size, and
/// each snapshot's rows are next to each other on disk, as they're written, read and pruned.
///
/// `item_id` is an item's, but no foreign key: every row written or pruned would look its item up
/// among the items' documents, which makes pruning four times slower. Items are never deleted.
const PER_ITEM: [&str; 4] = [
    // What's on sale in a snapshot.
    "CREATE TABLE auction_prices (
        auction_snapshot_id INTEGER NOT NULL REFERENCES auction_snapshots (id) ON DELETE CASCADE,
        item_id INTEGER NOT NULL,
        min_price INTEGER NOT NULL,
        median_price INTEGER NOT NULL,
        quantity INTEGER NOT NULL,
        auctions INTEGER NOT NULL,
        PRIMARY KEY (auction_snapshot_id, item_id)
    ) WITHOUT ROWID",
    // What sold since the snapshot before, estimated by matching auction ids from one dump to
    // the next (see zesquad_core::sales).
    "CREATE TABLE auction_sales (
        auction_snapshot_id INTEGER NOT NULL REFERENCES auction_snapshots (id) ON DELETE CASCADE,
        item_id INTEGER NOT NULL,
        sold INTEGER NOT NULL,
        value INTEGER NOT NULL,
        -- The dearest unit sold, 0 when none had a price: for a commodity, how far up its
        -- listings buying reached.
        high INTEGER NOT NULL,
        PRIMARY KEY (auction_snapshot_id, item_id)
    ) WITHOUT ROWID",
    // A day's prices, condensed from its snapshots.
    "CREATE TABLE auction_day_prices (
        auction_day_id INTEGER NOT NULL REFERENCES auction_days (id) ON DELETE CASCADE,
        item_id INTEGER NOT NULL,
        -- The lowest listing, then the typical, lowest and highest of the snapshots' medians.
        min_price INTEGER NOT NULL,
        median_price INTEGER NOT NULL,
        low_price INTEGER NOT NULL,
        max_price INTEGER NOT NULL,
        -- On sale, on average over the snapshots that had the item: the overview's moves need
        -- several auctions, so one seller's stack doesn't lead Rising.
        quantity INTEGER NOT NULL,
        auctions INTEGER NOT NULL,
        snapshots INTEGER NOT NULL,
        PRIMARY KEY (auction_day_id, item_id)
    ) WITHOUT ROWID",
    // A day's sales, summed from its snapshots'.
    "CREATE TABLE auction_day_sales (
        auction_day_id INTEGER NOT NULL REFERENCES auction_days (id) ON DELETE CASCADE,
        item_id INTEGER NOT NULL,
        sold INTEGER NOT NULL,
        value INTEGER NOT NULL,
        PRIMARY KEY (auction_day_id, item_id)
    ) WITHOUT ROWID",
];
