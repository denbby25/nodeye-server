# Security

## Report a vulnerability

Use **Security → Report a vulnerability** on the GitHub repository if private reporting is enabled. If that option is unavailable, ask a maintainer for a private contact channel before sharing details. Include the server version or commit, installation method, and affected feature. Remove enrollment tokens, TLS private keys, database files, and private host or container data from reports.

## Server access

The server stores the operator password hash, sessions, enrollment tokens, and monitoring data in SQLite. Use HTTPS when the console is reachable outside a trusted network, restrict access to the data volume and the console, and keep generated enrollment commands private.

A reverse proxy in front of the server must preserve WebSocket upgrades and HTTP/2 gRPC streams. Only trust the proxy headers described in the [configuration reference](docs/configuration.md#reverse-proxies-and-client-addresses).

If an enrollment token is exposed, remove the agent enrollment and create a new one. If the operator password is exposed, change it in **Account**; this revokes other sessions. Protect the installation key by backing up the system database securely.
