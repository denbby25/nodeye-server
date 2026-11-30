CREATE TRIGGER expire_queued_notification AFTER DELETE ON alert_event
BEGIN
    DELETE FROM notification_outbox WHERE event_id = OLD.id;
END;
