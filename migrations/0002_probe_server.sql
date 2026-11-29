ALTER TABLE uptime_probe
    ADD COLUMN agent_id TEXT REFERENCES agent(id) ON DELETE SET NULL;

CREATE INDEX uptime_probe_agent ON uptime_probe (agent_id) WHERE agent_id IS NOT NULL;
