# Configuration

The server reads its configuration from the process environment at startup. Copy [`.env.example`](../.env.example) to `.env` to set the values referenced by the Compose files. For any additional runtime settings, add the variables under `services.nodeye-server.environment` in a local Compose override.

## Server environment

| Variable | Default | Purpose |
| --- | --- | --- |
| `NODEYE_SERVER_ADDR` | `127.0.0.1:4100` from source, `0.0.0.0:4100` in Docker | Address and port the server binds inside its environment. |
| `NODEYE_SERVER_INSECURE_LOCAL` | `true` for source loopback and the Docker image | Allow plain HTTP when no TLS certificate is configured. Set to `false` to require HTTPS. A source build bound to a non-loopback interface requires explicit `true` for HTTP. |
| `NODEYE_SERVER_TLS_CERT` | Unset | Path to the PEM certificate chain. Set together with the private key to enable HTTPS. |
| `NODEYE_SERVER_TLS_KEY` | Unset | Path to the PEM private key. Set together with the certificate chain to enable HTTPS. |
| `NODEYE_SERVER_DATABASE_PATH` | `nodeye-server.sqlite3` from source, `/var/lib/nodeye/server.sqlite3` in Docker | System SQLite database. |
| `NODEYE_SERVER_METRICS_DATABASE_PATH` | `nodeye-server.metrics.sqlite3` from source, `/var/lib/nodeye/server.metrics.sqlite3` in Docker | SQLite database for uptime history and telemetry gaps. Its default follows `NODEYE_SERVER_DATABASE_PATH`. |
| `NODEYE_SERVER_UI_DIR` | `web/dist` from source, `/usr/local/share/nodeye/console` in Docker | Path to the built web console. |
| `NODEYE_LOG_LEVEL` | `info` | Log level. Warnings and errors include the operation and the available underlying cause. Use `debug` for routine request and connection events. |
| `NODEYE_CLOUDFLARE_CIDRS` | Bundled Cloudflare IPv4 and IPv6 ranges | Comma-separated or whitespace-separated CIDRs trusted to supply `CF-Connecting-IP`. An empty value uses the bundled ranges. |
| `NODEYE_CLOUD_API_URL` | `https://api.nodeye.app` | Hosted API origin for installation registration, check-ins, and the push alert relay. Custom local origins require a build with the `development-cloud` Cargo feature. |

## Compose variables

These variables apply to the repository's [Compose files](../compose.yaml).

| Variable | Purpose |
| --- | --- |
| `NODEYE_SERVER_PUBLISH_ADDR` | Host address for the published port. Defaults to `0.0.0.0` for both HTTP and HTTPS. |
| `NODEYE_SERVER_PUBLISH_PORT` | Host port in the TLS override. Defaults to `443`. The supplied HTTP configuration publishes port `4100`. |
| `NODEYE_SERVER_TLS_DIR` | Host directory containing `fullchain.pem` and `privkey.pem`. Required by the TLS override. |

## TLS and proxies

The server accepts requests from any hostname; there is no browser-origin configuration. Setting both `NODEYE_SERVER_TLS_CERT` and `NODEYE_SERVER_TLS_KEY` enables the built-in HTTPS listener. Plain HTTP is allowed only when `NODEYE_SERVER_INSECURE_LOCAL` permits it. Set **Settings → Connections → Server URL** when an agent needs a reachable address that differs from the enrollment default.

A reverse proxy must forward WebSocket upgrades and gRPC over HTTP/2. Use the built-in TLS listener or pass TLS through to it for production. Nodeye sets the `Secure` session cookie flag when its own TLS listener is active.

The server uses the socket peer address for rate limits and audit attribution. A peer inside the configured CIDRs can supply a single valid `CF-Connecting-IP` header. If you replace the trusted CIDRs, configure the proxy to overwrite that header and limit direct access to the upstream listener.

## Storage

The system database holds the operator account, sessions, settings, audit history, agent enrollments, uptime definitions, and alerts. The metrics database holds uptime samples and telemetry gaps. The server creates both files and their parent directories. Use distinct files and run one server process per database.

## Support logs

The server writes diagnostics to stderr. For Docker Compose, collect the relevant time window with `docker compose logs --since 15m nodeye-server`. Include the lines around the failure so support can see the operation, resource name and ID, and underlying cause together. The timestamps use the installation time zone once the server loads it.

## Console build settings

[`web/.env.example`](../web/.env.example) lists the supported `VITE_MONITORING_*` variables for a source build. Rebuild the console after changing them. For the Vite development server, `NODEYE_MONITORING_PROXY` overrides the upstream URL, which defaults to `http://127.0.0.1:4100`.

`VITE_MONITORING_FAVICON` sets the default favicon. Set `VITE_MONITORING_FAVICON_DARK` for a separate dark-mode favicon. The built-in Nodeye artwork includes both appearances. A custom default favicon also serves dark mode when no dark override is set.
