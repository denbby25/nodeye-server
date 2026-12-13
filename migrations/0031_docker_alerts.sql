ALTER TABLE agent ADD COLUMN last_prune_reminder_date TEXT;

CREATE TABLE container_update_notice (
    agent_id TEXT NOT NULL REFERENCES agent(id) ON DELETE CASCADE,
    container TEXT NOT NULL,
    digest TEXT NOT NULL,
    PRIMARY KEY (agent_id, container, digest)
);
