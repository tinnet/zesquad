-- Where a squad's history of a character starts, when it isn't simply the last snapshot from
-- before the squad added it. That one can be months old if no squad had the character in
-- between, and all the progress since would look new. Set to `added_at` when nobody was
-- following the character at the time (it counts from its first fetch after that), NULL when
-- another squad was. Unix seconds.
--
-- NULL for the characters there are: which of them were followed before isn't known any more.
ALTER TABLE characters ADD COLUMN history_from INTEGER;
