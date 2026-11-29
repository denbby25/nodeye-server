CREATE TABLE cloud_entitlement (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    code TEXT NOT NULL,
    name TEXT NOT NULL,
    server_count INTEGER CHECK (server_count > 0),
    uptime_monitoring BOOLEAN NOT NULL,
    valid_until INTEGER NOT NULL
);

CREATE VIEW current_entitlement AS
    SELECT code, name, server_count, uptime_monitoring
    FROM cloud_entitlement WHERE valid_until > unixepoch()
    UNION ALL
    SELECT 'FREE', 'Free', 3, TRUE
    WHERE NOT EXISTS (SELECT 1 FROM cloud_entitlement WHERE valid_until > unixepoch());
