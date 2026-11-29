ALTER TABLE agent ADD COLUMN ready INTEGER NOT NULL DEFAULT 1 CHECK (ready IN (0, 1));

CREATE INDEX agent_draft_expiry ON agent (enrolled_at) WHERE NOT ready;
