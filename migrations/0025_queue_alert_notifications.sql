CREATE TABLE notification_outbox (
    event_id INTEGER PRIMARY KEY,
    source TEXT NOT NULL CHECK (source IN ('SERVER', 'UPTIME'))
);

CREATE TRIGGER queue_alert_notification AFTER INSERT ON alert_event
BEGIN
    INSERT INTO notification_outbox (event_id, source) VALUES (NEW.id, NEW.source);
END;
