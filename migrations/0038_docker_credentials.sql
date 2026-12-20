CREATE TABLE docker_credential (
    registry TEXT PRIMARY KEY NOT NULL,
    username TEXT NOT NULL,
    encrypted_password TEXT NOT NULL
) STRICT;
