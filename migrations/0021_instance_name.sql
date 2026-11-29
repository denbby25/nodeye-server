ALTER TABLE local_instance ADD COLUMN instance_name TEXT
    CHECK (instance_name IS NULL OR length(instance_name) BETWEEN 1 AND 80);
