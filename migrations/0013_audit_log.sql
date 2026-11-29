ALTER TABLE audit_event ADD COLUMN module TEXT NOT NULL DEFAULT 'LEGACY';
ALTER TABLE audit_event ADD COLUMN ip_address TEXT;
ALTER TABLE audit_event ADD COLUMN search_text TEXT;

UPDATE audit_event SET module = CASE
    WHEN action IN ('Completed setup', 'Logged in') THEN 'AUTHENTICATION'
    WHEN action IN ('Updated display name', 'Changed password') THEN 'ACCOUNT'
    WHEN action IN ('Updated general settings', 'Updated server URL') THEN 'SETTINGS'
    WHEN action IN ('Updated server settings', 'Updated server', 'Removed server', 'Added server', 'Replaced agent enrollment token') THEN 'SERVERS'
    WHEN action IN ('Added uptime check', 'Updated uptime check', 'Removed uptime check') THEN 'UPTIME'
    WHEN action IN ('Muted alert', 'Unmuted alert', 'Updated alert rules') THEN 'ALERTS'
    WHEN action IN ('Started container', 'Stopped container', 'Restarted container', 'Removed container',
                    'Pulled Docker image', 'Recreated container', 'Pruned Docker') THEN 'DOCKER'
    ELSE 'LEGACY'
END;

CREATE INDEX audit_event_time ON audit_event (created_at DESC, id DESC);
CREATE INDEX audit_event_module_time ON audit_event (module, created_at DESC, id DESC);
CREATE INDEX audit_event_pending_search ON audit_event (id) WHERE search_text IS NULL;

ALTER TABLE container_operation ADD COLUMN actor_ip TEXT;
