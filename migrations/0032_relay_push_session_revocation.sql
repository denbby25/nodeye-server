ALTER TABLE operator_session ADD COLUMN push_session_id TEXT;

CREATE TABLE push_session_revocation (
    session_id TEXT PRIMARY KEY NOT NULL,
    expires_at TEXT NOT NULL
);

CREATE TRIGGER operator_session_revoke_push
AFTER DELETE ON operator_session
WHEN OLD.push_session_id IS NOT NULL
    AND OLD.expires_at > strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')
BEGIN
    INSERT INTO push_session_revocation (session_id, expires_at)
    VALUES (OLD.push_session_id, OLD.expires_at);
END;
