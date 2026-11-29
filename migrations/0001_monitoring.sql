CREATE TABLE local_instance (
    singleton INTEGER PRIMARY KEY DEFAULT 1 CHECK (singleton = 1),
    id TEXT UNIQUE NOT NULL,
    name TEXT NOT NULL,
    password_hash TEXT NOT NULL,
    settings TEXT NOT NULL DEFAULT '{"host_alerts":true,"uptime_alerts":true,"container_alerts":true}'
);

CREATE TABLE operator_session (
    token_hash BLOB PRIMARY KEY NOT NULL,
    expires_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now', '+30 days'))
);
CREATE INDEX operator_session_expiry ON operator_session (expires_at);

CREATE TABLE audit_event (
    id INTEGER PRIMARY KEY,
    actor TEXT NOT NULL,
    action TEXT NOT NULL,
    target TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now'))
);

CREATE TABLE agent (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    token_hash BLOB NOT NULL,
    priority INTEGER NOT NULL DEFAULT 0,
    enabled INTEGER NOT NULL DEFAULT true,
    enrolled_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    last_seen_at TEXT,
    inventory TEXT,
    metrics TEXT
);

CREATE TABLE agent_cursor (
    agent_id TEXT NOT NULL REFERENCES agent(id) ON DELETE CASCADE,
    boot_id TEXT NOT NULL,
    acknowledged INTEGER NOT NULL DEFAULT 0 CHECK (acknowledged >= 0),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    PRIMARY KEY (agent_id, boot_id)
);

CREATE TABLE metric_sample (
    agent_id TEXT NOT NULL REFERENCES agent(id) ON DELETE CASCADE,
    boot_id TEXT NOT NULL,
    sequence INTEGER NOT NULL,
    observed_at TEXT NOT NULL,
    collected_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    data TEXT NOT NULL,
    PRIMARY KEY (agent_id, boot_id, sequence)
);
CREATE INDEX metric_sample_history ON metric_sample (agent_id, observed_at DESC);
CREATE INDEX metric_sample_retention ON metric_sample (collected_at);

CREATE TABLE container_operation (
    id TEXT PRIMARY KEY NOT NULL,
    agent_id TEXT NOT NULL REFERENCES agent(id) ON DELETE CASCADE,
    docker_id TEXT NOT NULL,
    actor TEXT NOT NULL,
    action TEXT NOT NULL CHECK (action IN ('start','stop','restart')),
    state TEXT NOT NULL CHECK (state IN ('pending','succeeded','rejected','failed','unknown')),
    message TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    deadline_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now', '+45 seconds'))
);
CREATE INDEX container_operation_history ON container_operation (agent_id, docker_id, created_at DESC);

CREATE TABLE uptime_probe (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    target TEXT NOT NULL,
    interval_seconds INTEGER NOT NULL CHECK (interval_seconds BETWEEN 10 AND 3600),
    enabled INTEGER NOT NULL DEFAULT true,
    failures INTEGER NOT NULL DEFAULT 0,
    successes INTEGER NOT NULL DEFAULT 0,
    status TEXT NOT NULL DEFAULT 'pending',
    latency_ms INTEGER,
    next_run_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    version INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX uptime_probe_schedule ON uptime_probe (next_run_at) WHERE enabled;

CREATE TABLE probe_result (
    probe_id TEXT NOT NULL REFERENCES uptime_probe(id) ON DELETE CASCADE,
    observed_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    success INTEGER NOT NULL,
    latency_ms INTEGER,
    PRIMARY KEY (probe_id, observed_at)
);
CREATE INDEX probe_result_retention ON probe_result (observed_at);

CREATE TABLE alert_rule (
    family TEXT NOT NULL,
    resource_id TEXT NOT NULL,
    muted_until TEXT NOT NULL,
    PRIMARY KEY (family, resource_id)
);

CREATE TABLE alert_incident (
    id TEXT PRIMARY KEY NOT NULL,
    family TEXT NOT NULL,
    resource_id TEXT NOT NULL,
    name TEXT NOT NULL,
    opened_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    resolved_at TEXT
);
CREATE UNIQUE INDEX alert_open_resource ON alert_incident (family, resource_id) WHERE resolved_at IS NULL;
CREATE INDEX alert_incident_history ON alert_incident (opened_at DESC);

CREATE TABLE telemetry_gap (
    agent_id TEXT NOT NULL REFERENCES agent(id) ON DELETE CASCADE,
    boot_id TEXT NOT NULL,
    first_sequence INTEGER NOT NULL,
    last_sequence INTEGER NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    PRIMARY KEY (agent_id, boot_id, first_sequence)
);
