DROP TABLE main.metric_sample;
DROP TABLE main.probe_result;
DROP TABLE main.telemetry_gap;
ALTER TABLE main.agent DROP COLUMN metrics;

CREATE INDEX agent_ready_order ON agent (-priority, enrolled_at, id) WHERE ready;
