CREATE TABLE docker_prune (
    id TEXT PRIMARY KEY,
    agent_id TEXT NOT NULL REFERENCES agent(id) ON DELETE CASCADE,
    actor TEXT NOT NULL,
    actor_ip TEXT,
    request BLOB NOT NULL,
    result BLOB,
    created_at INTEGER NOT NULL DEFAULT (unixepoch())
);

CREATE INDEX docker_prune_unconfirmed_agent ON docker_prune (agent_id, id)
    WHERE result IS NULL;
