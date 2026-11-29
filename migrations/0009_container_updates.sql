ALTER TABLE local_instance ADD COLUMN time_zone TEXT NOT NULL DEFAULT 'UTC';
ALTER TABLE local_instance ADD COLUMN image_update_checker INTEGER NOT NULL DEFAULT true;
ALTER TABLE local_instance ADD COLUMN audit_retention_days INTEGER NOT NULL DEFAULT 90;
ALTER TABLE local_instance ADD COLUMN alert_retention_days INTEGER NOT NULL DEFAULT 90;

ALTER TABLE agent ADD COLUMN auto_updates TEXT NOT NULL DEFAULT '{"enabled":false,"scheduled_at":"03:00","containers":null}';
ALTER TABLE agent ADD COLUMN last_auto_update_date TEXT;
ALTER TABLE container_operation ADD COLUMN automatic INTEGER NOT NULL DEFAULT false;

CREATE TABLE image_update (
    agent_id TEXT NOT NULL REFERENCES agent(id) ON DELETE CASCADE,
    docker_id TEXT NOT NULL,
    reference TEXT NOT NULL,
    checked_at INTEGER NOT NULL,
    PRIMARY KEY (agent_id, docker_id)
);
