# Configuration

The server reads its configuration from the process environment at startup. Docker Compose reads `.env` for interpolation. Set server variables under `environment` in your Compose service to pass them to the container. The supplied Compose files forward the variables shown in `.env.example`.

## Server environment

| Variable | Default | Purpose |
| --- | --- | --- |
| `NODEYE_SERVER_ADDR` | `127.0.0.1:4100` from source, `0.0.0.0:4100` in Docker | Address and port the server binds inside its environment. |
| `NODEYE_SERVER_ORIGIN` | `*` | External HTTP or HTTPS origin used for browser origin checks and agent enrollment defaults. |
| `NODEYE_SERVER_ALLOWED_ORIGINS` | `*` | Accept alternate browser hostnames with a request proof. Set to an empty string to require the configured origin for requests that include an `Origin` header. |
| `NODEYE_SERVER_INSECURE_LOCAL` | `true` for source loopback and the Docker image | Allow plain HTTP. Set to `false` to require HTTPS. A source build bound to a non-loopback interface requires explicit `true` for HTTP. |
| `NODEYE_SERVER_TLS_CERT` | Unset | Path to the PEM certificate chain when the origin uses HTTPS. |
| `NODEYE_SERVER_TLS_KEY` | Unset | Path to the PEM private key when the origin uses HTTPS. |
| `NODEYE_SERVER_DATABASE_PATH` | `nodeye-server.sqlite3` from source, `/var/lib/nodeye/server.sqlite3` in Docker | System SQLite database. |
| `NODEYE_SERVER_METRICS_DATABASE_PATH` | System path with its extension replaced by `metrics.sqlite3` | SQLite database for uptime history and telemetry gaps. |
| `NODEYE_SERVER_UI_DIR` | `web/dist` from source, `/usr/local/share/nodeye/console` in Docker | Path to the built web console. |
| `NODEYE_LOG_LEVEL` | `info` | Log level. Use `debug` to include request and connection diagnostics. |
| `NODEYE_CLOUDFLARE_CIDRS` | Bundled Cloudflare IPv4 and IPv6 ranges | Comma-separated or whitespace-separated CIDRs trusted to supply `CF-Connecting-IP`. |
| `NODEYE_CLOUD_API_URL` | `https://api.nodeye.app` | Hosted API origin for installation registration, check-ins, and the push alert relay. The `development-cloud` Cargo feature permits local development origins. |

## Compose variables

These variables apply to the repository's [Compose files](../compose.yaml).

| Variable | Purpose |
| --- | --- |
| `NODEYE_SERVER_PUBLISH_ADDR` | Host interface for the published port. Defaults to `127.0.0.1`, or `0.0.0.0` with the TLS override. |
| `NODEYE_SERVER_PUBLISH_PORT` | Host port in the TLS override. Defaults to `443`. |
| `NODEYE_SERVER_TLS_DIR` | Host directory containing `fullchain.pem` and `privkey.pem`. Required by the TLS override. |

## Browser origins and TLS

Use a bare origin such as `https://monitor.example.org`. Include the public port if it differs from the scheme default. Use a concrete origin and set `NODEYE_SERVER_ALLOWED_ORIGINS: ""` for a deployment with one canonical hostname. An HTTPS origin enables the built-in TLS listener, and the server requires both TLS files. Set **Settings → Connections → Server URL** when the agent needs a different reachable address.

A reverse proxy must forward WebSocket upgrades and gRPC over HTTP/2. Use the built-in TLS listener or pass TLS through to it for production. Nodeye sets the `Secure` session cookie flag when its own TLS listener is active.

The server uses the socket peer address for rate limits and audit attribution. A peer inside the configured CIDRs can supply a single valid `CF-Connecting-IP` header. If you replace the trusted CIDRs, configure the proxy to overwrite that header and limit direct access to the upstream listener.

## Storage

The system database holds the operator account, sessions, settings, audit history, agent enrollments, uptime definitions, and alerts. The metrics database holds uptime samples and telemetry gaps. The server creates both files and their parent directories. Use distinct files and run one server process per database.

## Console build settings

[`web/.env.example`](../web/.env.example) lists the supported `VITE_MONITORING_*` variables for a source build. Rebuild the console after changing them. For the Vite development server, `NODEYE_MONITORING_PROXY` overrides the upstream URL, which defaults to `http://127.0.0.1:4100`.
