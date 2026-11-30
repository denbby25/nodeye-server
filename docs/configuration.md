# Configuration

The server has built-in defaults and accepts environment overrides. The Docker image sets defaults for its listen address, database path, bundled console, and plain HTTP mode.

| Variable | Purpose |
| --- | --- |
| `NODEYE_SERVER_ADDR` | Listen address. Defaults to `127.0.0.1:4100`; the image uses `0.0.0.0:4100`. |
| `NODEYE_SERVER_ORIGIN` | Defaults to `*` when unset or empty. Set a public HTTP or HTTPS origin for setup links and enrollment commands. |
| `NODEYE_SERVER_ALLOWED_ORIGINS` | Defaults to `*` to accept alternate browser hostnames. Set an empty value to require an exact match with `NODEYE_SERVER_ORIGIN`, or with the default loopback origin when no concrete origin is configured. |
| `NODEYE_SERVER_INSECURE_LOCAL` | Plain HTTP is enabled by default on loopback listeners. Set `true` to allow HTTP on other listeners or `false` to require HTTPS. The image sets `true`. |
| `NODEYE_SERVER_TLS_CERT` | PEM certificate chain used when `NODEYE_SERVER_ORIGIN` uses `https`. |
| `NODEYE_SERVER_TLS_KEY` | PEM private key used when `NODEYE_SERVER_ORIGIN` uses `https`. |
| `NODEYE_SERVER_DATABASE_PATH` | System SQLite file. Defaults to `nodeye-server.sqlite3` locally and `/var/lib/nodeye/server.sqlite3` in the image. |
| `NODEYE_SERVER_METRICS_DATABASE_PATH` | Metrics SQLite file. Defaults to the system path with the extension `metrics.sqlite3`. |
| `NODEYE_SERVER_UI_DIR` | Directory containing the built console. Defaults to `web/dist` locally and `/usr/local/share/nodeye/console` in the image. |
| `NODEYE_CLOUD_API_URL` | Hosted API origin. Defaults to `https://api.nodeye.app`. The standard image accepts only that origin; local origins require a `development-cloud` build. |
| `NODEYE_CLOUDFLARE_CIDRS` | Override the bundled Cloudflare IPv4 and IPv6 ranges with a comma-separated list. |
| `NODEYE_LOG_LEVEL` | Defaults to `info`. Use `debug` for session, operation, and Docker polling diagnostics. |

`NODEYE_SERVER_PUBLISH_ADDR`, `NODEYE_SERVER_PUBLISH_PORT`, and `NODEYE_SERVER_TLS_DIR` are read by the supplied Compose files and are not used by the server binary.

## Origins and TLS

`NODEYE_SERVER_ORIGIN` accepts `*` or a bare HTTP or HTTPS origin without a path, query, or credentials. HTTP listeners outside loopback require `NODEYE_SERVER_INSECURE_LOCAL=true`. An HTTPS origin requires both TLS file paths. The certificate must cover the configured hostname and include the full trusted chain.

The default origin policy lets the console work through alternate hostnames. Browser writes and live connections from alternate origins use a short-lived request proof and same-site session cookies. Set the agent-reachable address under **Settings → Connections → Server URL** when `NODEYE_SERVER_ORIGIN` is `*`. Set a concrete origin and `NODEYE_SERVER_ALLOWED_ORIGINS=` to require an exact match.

Keep the origin, TLS files, database volume, and generated enrollment commands private.

## Databases

The system database holds the operator account, sessions, settings, audit history, agent enrollments, uptime definitions and status, and alert history. The metrics database holds server uptime samples and telemetry gap history. Both files and their parent directories are created at startup.

Do not point both variables at the same file. Run one server process per database. Stop the service before copying the raw files. To reset metrics without losing the installation, stop the server and remove the metrics file and its matching `-wal` and `-shm` files.

## Reverse proxies and client addresses

A proxy must forward WebSocket upgrades and HTTP/2 gRPC streams. The server uses the socket peer address for browser attribution and rate limits. When the peer is inside the bundled Cloudflare ranges, it uses a single valid `CF-Connecting-IP` header instead. Replace the ranges with `NODEYE_CLOUDFLARE_CIDRS` when using a different trusted proxy.

## Cloud reporting

After setup, the server registers with the hosted Nodeye API and sends signed check-ins. Reporting uses outbound HTTPS and works without a public IP or inbound port. The server retains its installation signing key in the system database, and the volume must persist across restarts. Keep the host clock synchronized.

For development against a local API, build with `--features development-cloud` and set `NODEYE_CLOUD_API_URL` to a loopback or Docker Desktop origin.

## Web console build

The bundled console is read from `web/dist`. Its brand and agent defaults are set with `VITE_MONITORING_*` variables listed in `web/.env.example`. Rebuild the console after changing those values.
