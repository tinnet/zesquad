-- When Discord said the squad's webhook was deleted there, which is when zesquad stopped
-- posting to it. The squad's pages say so until someone sets up a new webhook or says they
-- don't want one. Unix seconds; NULL: it wasn't, or it's settled.
ALTER TABLE squads ADD COLUMN discord_webhook_deleted_at INTEGER;
