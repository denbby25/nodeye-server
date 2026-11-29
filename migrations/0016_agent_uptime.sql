ALTER TABLE uptime_probe ADD COLUMN settings TEXT CHECK (settings IS NULL OR json_valid(settings));
ALTER TABLE uptime_probe ADD COLUMN last_checked_at TEXT;
ALTER TABLE uptime_probe ADD COLUMN last_message TEXT;
ALTER TABLE uptime_probe ADD COLUMN certificate_days INTEGER;
ALTER TABLE uptime_probe ADD COLUMN certificate_alert_day TEXT;
DROP INDEX uptime_probe_schedule;
ALTER TABLE uptime_probe DROP COLUMN next_run_at;
