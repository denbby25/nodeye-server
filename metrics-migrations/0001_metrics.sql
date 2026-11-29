CREATE TABLE probe_result (
    probe_id TEXT NOT NULL,
    observed_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    success INTEGER NOT NULL,
    latency_ms INTEGER,
    PRIMARY KEY (probe_id, observed_at)
);
CREATE INDEX probe_result_retention ON probe_result (observed_at);

CREATE TABLE telemetry_gap (
    agent_id TEXT NOT NULL,
    boot_id TEXT NOT NULL,
    first_sequence INTEGER NOT NULL,
    last_sequence INTEGER NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    PRIMARY KEY (agent_id, boot_id, first_sequence)
);
