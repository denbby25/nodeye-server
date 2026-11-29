DROP TABLE alert_rule;
DROP TABLE alert_incident;
ALTER TABLE local_instance DROP COLUMN settings;
ALTER TABLE local_instance ADD COLUMN alert_settings TEXT NOT NULL DEFAULT '{"enabled":true,"server_offline":true,"cpu":{"enabled":true,"threshold":95},"memory":{"enabled":true,"threshold":90},"storage":{"enabled":true,"threshold":95},"swap":{"enabled":true,"threshold":95},"container_unhealthy":true,"container_restart":true}';

CREATE TABLE alert_event (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    message TEXT NOT NULL,
    source TEXT NOT NULL CHECK (source IN ('SERVER', 'UPTIME')),
    agent_id TEXT
);
CREATE INDEX alert_event_time ON alert_event (created_at DESC, id DESC);
CREATE INDEX alert_event_agent_time ON alert_event (agent_id, created_at DESC, id DESC);

ALTER TABLE uptime_probe ADD COLUMN alert_day TEXT;

CREATE TABLE agent_alert_state (
    agent_id TEXT PRIMARY KEY NOT NULL REFERENCES agent(id) ON DELETE CASCADE,
    state TEXT NOT NULL
);
