CREATE TABLE container_operation_next (
    id TEXT PRIMARY KEY NOT NULL,
    agent_id TEXT NOT NULL REFERENCES agent(id) ON DELETE CASCADE,
    docker_id TEXT NOT NULL,
    actor TEXT NOT NULL,
    action TEXT NOT NULL CHECK (action IN ('start','stop','restart','recreate','remove','pull_image')),
    state TEXT NOT NULL CHECK (state IN ('pending','succeeded','rejected','failed','unknown')),
    message TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    deadline_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now', '+45 seconds')),
    progress TEXT,
    progress_sequence INTEGER NOT NULL DEFAULT 0,
    replacement_id TEXT,
    automatic INTEGER NOT NULL DEFAULT false
);
INSERT INTO container_operation_next (
    id,agent_id,docker_id,actor,action,state,message,created_at,deadline_at,progress,progress_sequence,replacement_id,automatic
)
SELECT id,agent_id,docker_id,actor,action,state,message,created_at,deadline_at,progress,progress_sequence,replacement_id,automatic
FROM container_operation;
DROP TABLE container_operation;
ALTER TABLE container_operation_next RENAME TO container_operation;
CREATE INDEX container_operation_history ON container_operation (agent_id, docker_id, created_at DESC);
