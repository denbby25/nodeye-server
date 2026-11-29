CREATE TABLE probe_daily (
    probe_id TEXT NOT NULL,
    day TEXT NOT NULL,
    checks INTEGER NOT NULL,
    successes INTEGER NOT NULL,
    latency_total INTEGER NOT NULL,
    PRIMARY KEY (probe_id, day)
);
CREATE INDEX probe_daily_retention ON probe_daily (day);

CREATE TABLE probe_event (
    probe_id TEXT NOT NULL,
    observed_at TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('up', 'down')),
    message TEXT NOT NULL,
    PRIMARY KEY (probe_id, observed_at)
);
CREATE INDEX probe_event_recent ON probe_event (observed_at DESC, probe_id);
