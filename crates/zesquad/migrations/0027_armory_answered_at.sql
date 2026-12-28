-- When the Armory last sent a character's details, as `fetched_at` is only when it was last
-- asked: a failed fetch or a 404 moves that on and keeps the older details. Pages say how old
-- the details are by this. Unix seconds; NULL until the Armory has answered.
ALTER TABLE armory ADD COLUMN answered_at INTEGER;

-- For the others the time of the last good fetch isn't known any more; the next one sets it.
UPDATE armory SET answered_at = fetched_at WHERE status = 'found';
