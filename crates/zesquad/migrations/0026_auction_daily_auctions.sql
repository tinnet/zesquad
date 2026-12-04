-- Auctions on sale, on average over the day's snapshots that had the item: the overview's
-- moves need several, so one seller's stack doesn't lead Rising. NULL for days condensed
-- before it was kept and whose snapshots are gone.
ALTER TABLE auction_daily ADD COLUMN auctions INTEGER;

UPDATE auction_daily SET auctions = kept.auctions
FROM (
    SELECT region, house, at / 86400 AS day, item, SUM(auctions) / COUNT(*) AS auctions
    FROM auction_snapshots
    GROUP BY region, house, day, item
) AS kept
WHERE auction_daily.region = kept.region
  AND auction_daily.house = kept.house
  AND auction_daily.day = kept.day
  AND auction_daily.item = kept.item;
