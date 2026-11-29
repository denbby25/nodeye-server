ALTER TABLE local_instance ADD COLUMN server_url TEXT;

CREATE TABLE cloud_plan (
    cloud_id INTEGER PRIMARY KEY,
    display_order INTEGER NOT NULL,
    data TEXT NOT NULL
);
