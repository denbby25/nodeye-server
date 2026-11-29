ALTER TABLE uptime_probe ADD COLUMN tags TEXT NOT NULL DEFAULT '[]' CHECK (json_type(tags) = 'array');
ALTER TABLE uptime_probe ADD COLUMN maintenance INTEGER NOT NULL DEFAULT false;
