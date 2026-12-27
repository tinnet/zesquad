use laravel::db::Transaction;

/// Auction house prices, per region and house (see `zesquad_core::auctions`). Prices are copper
/// per unit, times seconds and days counted since the epoch (UTC).
///
/// Raw SQL for `WITHOUT ROWID`: the keys start with region, house and time, so each house's rows
/// for a stretch of time are next to each other on disk. That's how they're written, condensed
/// and pruned.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    for table in TABLES {
        tx.query(table).statement().await?;
    }

    Ok(())
}

const TABLES: [&str; 9] = [
    // Where following each house stands.
    "CREATE TABLE auction_houses (
        region TEXT NOT NULL,
        house INTEGER NOT NULL,
        -- Last time the house was asked for, successfully or not.
        checked_at INTEGER,
        -- The last stored snapshot's fingerprint: a dump with the same one isn't stored again.
        fingerprint TEXT,
        -- The last day condensed into auction_daily.
        condensed_through INTEGER,
        -- Why the last check failed; NULL when it worked.
        error TEXT,
        -- Battle.net's Last-Modified of each dump in the last stored snapshot, sent back as
        -- If-Modified-Since so a dump that hasn't changed isn't downloaded again.
        items_modified TEXT,
        commodities_modified TEXT,
        PRIMARY KEY (region, house)
    ) WITHOUT ROWID",
    // A row per item per snapshot (about hourly), kept for two weeks.
    "CREATE TABLE auction_snapshots (
        region TEXT NOT NULL,
        house INTEGER NOT NULL,
        at INTEGER NOT NULL,
        item INTEGER NOT NULL,
        min_price INTEGER NOT NULL,
        median_price INTEGER NOT NULL,
        quantity INTEGER NOT NULL,
        auctions INTEGER NOT NULL,
        PRIMARY KEY (region, house, at, item)
    ) WITHOUT ROWID",
    // A row per snapshot, so pages can count snapshots and look a few items up in each by key,
    // instead of scanning two weeks of rows.
    "CREATE TABLE auction_snapshot_times (
        region TEXT NOT NULL,
        house INTEGER NOT NULL,
        at INTEGER NOT NULL,
        -- Items in the snapshot.
        items INTEGER NOT NULL,
        -- How long before it the snapshot it was compared with was taken, and the units the
        -- whole house sold in between; NULL when it wasn't compared (the first, or after a gap).
        compared INTEGER,
        sold INTEGER,
        PRIMARY KEY (region, house, at)
    ) WITHOUT ROWID",
    // A row per item per day, condensed from that day's snapshots and kept for good.
    "CREATE TABLE auction_daily (
        region TEXT NOT NULL,
        house INTEGER NOT NULL,
        day INTEGER NOT NULL,
        item INTEGER NOT NULL,
        -- The lowest listing, then the typical, highest and lowest of the snapshots' medians.
        min_price INTEGER NOT NULL,
        median_price INTEGER NOT NULL,
        max_price INTEGER NOT NULL,
        quantity INTEGER NOT NULL,
        snapshots INTEGER NOT NULL,
        low_price INTEGER,
        -- On sale, on average over the snapshots that had the item: the overview's moves need
        -- several, so one seller's stack doesn't lead Rising.
        auctions INTEGER,
        PRIMARY KEY (region, house, day, item)
    ) WITHOUT ROWID",
    // The auctions in each house's last stored snapshot, to compare the next dump with:
    // zesquad_core::sales::encode, zstd-compressed, a few MB for a big house. `taken` is when
    // Battle.net made the dumps.
    "CREATE TABLE auction_listings (
        region TEXT NOT NULL,
        house INTEGER NOT NULL,
        taken INTEGER NOT NULL,
        listings BLOB NOT NULL,
        PRIMARY KEY (region, house)
    )",
    // A row per item sold since the snapshot before, estimated by matching auction ids from one
    // dump to the next (see zesquad_core::sales). Kept as long as auction_snapshots.
    "CREATE TABLE auction_sales (
        region TEXT NOT NULL,
        house INTEGER NOT NULL,
        at INTEGER NOT NULL,
        item INTEGER NOT NULL,
        sold INTEGER NOT NULL,
        value INTEGER NOT NULL,
        -- The dearest unit sold: for a commodity, how far up its listings buying reached.
        high INTEGER,
        PRIMARY KEY (region, house, at, item)
    ) WITHOUT ROWID",
    // A day's sales per item, condensed from auction_sales and kept for good.
    "CREATE TABLE auction_daily_sales (
        region TEXT NOT NULL,
        house INTEGER NOT NULL,
        day INTEGER NOT NULL,
        item INTEGER NOT NULL,
        sold INTEGER NOT NULL,
        value INTEGER NOT NULL,
        PRIMARY KEY (region, house, day, item)
    ) WITHOUT ROWID",
    // How much of each condensed day was compared, so its sales can be read as a rate.
    "CREATE TABLE auction_days (
        region TEXT NOT NULL,
        house INTEGER NOT NULL,
        day INTEGER NOT NULL,
        compared INTEGER NOT NULL,
        PRIMARY KEY (region, house, day)
    ) WITHOUT ROWID",
    // Each region's overview, ranked after its data changes, so the page reads a few kilobytes
    // instead of ranking ~90k rows on every visit. Rows can be deleted at any time and are
    // ranked again (see services::rankings).
    "CREATE TABLE auction_rankings (
        region TEXT PRIMARY KEY,
        -- The format and rules it was ranked with (services::rankings::VERSION).
        version INTEGER NOT NULL,
        -- What it was ranked from: each house's latest snapshot and last condensed day, and when
        -- item details last changed (JSON, compared as is).
        source TEXT NOT NULL,
        ranked TEXT NOT NULL,
        ranked_at INTEGER NOT NULL
    )",
];
