CREATE INDEX container_operation_pending ON container_operation (deadline_at) WHERE state = 'pending';
