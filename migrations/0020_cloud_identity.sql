CREATE TABLE cloud_identity (
    origin TEXT PRIMARY KEY NOT NULL,
    seed BLOB NOT NULL CHECK (length(seed) = 32),
    instance_id TEXT NOT NULL REFERENCES local_instance(id) ON DELETE CASCADE
);
