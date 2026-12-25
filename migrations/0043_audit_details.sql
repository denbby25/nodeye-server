ALTER TABLE audit_event ADD COLUMN details TEXT;
ALTER TABLE container_operation ADD COLUMN audit_details TEXT;
