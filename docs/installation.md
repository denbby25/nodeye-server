# Install Nodeye Server

Nodeye Server runs as a single container and serves the web console, REST, WebSocket, and gRPC on one port. State is stored in SQLite under `/var/lib/nodeye`.

## Requirements

- Docker Engine with the Compose plugin for a Compose installation
- An origin that browsers and connected agents can reach
- A certificate chain and private key when using HTTPS

## Start with Compose

1. Choose the origin you will use to open the console, such as `https://monitor.example.org`.
2. Save this as `compose.yaml` beside a `.env` file.

```yaml
services:
  server:
    image: ghcr.io/denbby25/nodeye-server:latest
    container_name: nodeye-server
    restart: unless-stopped
    environment:
      NODEYE_SERVER_ORIGIN: ${NODEYE_SERVER_ORIGIN:?Set the server origin in .env}
    ports:
      - "${NODEYE_SERVER_PUBLISH_ADDR:-127.0.0.1}:4100:4100"
    volumes:
      - nodeye-server-data:/var/lib/nodeye

volumes:
  nodeye-server-data:
    name: nodeye-server-data
```

```dotenv
NODEYE_SERVER_ORIGIN=http://127.0.0.1:4100
```

Set `NODEYE_SERVER_PUBLISH_ADDR` to the interface address when the console is reached from another machine. Use the matching address in `NODEYE_SERVER_ORIGIN`.

3. Start the service and follow its logs.

```sh
docker compose up -d
docker compose logs -f server
```

Look for `Listening on 0.0.0.0:4100`, then open the origin in a browser. On the first visit, enter the operator name and password twice. Later sign-ins require only the password. Sessions expire after 30 days, and signing out revokes the current session.

On a TLS installation, the first start prints an initial setup URL. The one-time bootstrap key is in the URL fragment. Treat the URL and any logs containing it as private. A restart invalidates an unused key, and closing setup successfully prevents later setup attempts.

## HTTPS

Set an HTTPS origin and mount a complete, trusted certificate chain and private key. The container runs as UID 65532 and must be able to read both files.

```yaml
services:
  server:
    environment:
      NODEYE_SERVER_ORIGIN: https://monitor.example.org
      NODEYE_SERVER_TLS_CERT: /run/nodeye-tls/fullchain.pem
      NODEYE_SERVER_TLS_KEY: /run/nodeye-tls/privkey.pem
    ports:
      - "443:4100"
    volumes:
      - /etc/letsencrypt/live/monitor.example.org:/run/nodeye-tls:ro
```

The repository's `compose.tls.yaml` provides the same override with `NODEYE_SERVER_TLS_DIR`, `NODEYE_SERVER_PUBLISH_PORT`, and `NODEYE_SERVER_PUBLISH_ADDR` Compose variables.

A reverse proxy in front of the server must support HTTP/2 gRPC streaming and WebSocket upgrades. Keep the console behind a trusted network or HTTPS.

## Storage and upgrades

The named volume holds `server.sqlite3` and `server.metrics.sqlite3`. Keep the same volume across upgrades. The server retains the operator account, sessions, settings, audit history, enrollments, uptime definitions, alerts, and server metrics.

Stop the service before copying the raw database files so the database and write-ahead log are consistent. To back up a running server, use SQLite's backup command on each file. Do not run more than one server process against the same database.

```sh
docker compose pull
docker compose up -d
```

`docker compose down` removes the service but keeps the volume. `docker compose down -v` also deletes monitoring data.

## Source build

Use the Rust toolchain pinned in `rust-toolchain.toml` and a current Node.js release. Build the console first, then run the server. The server serves `web/dist`.

```sh
cd web
npm ci
npm run build
cd ..
NODEYE_SERVER_INSECURE_LOCAL=true cargo run --locked
```

For a source build, set `NODEYE_SERVER_ORIGIN` when the console is not reached at `http://127.0.0.1:4100`. The default SQLite files are created in the working directory. See the [configuration reference](configuration.md) for path and TLS settings.

## Troubleshooting

| Symptom | What to check |
| --- | --- |
| `HTTP requires NODEYE_SERVER_INSECURE_LOCAL=true` | Set the variable when the origin uses plain HTTP, or switch the origin to HTTPS. |
| TLS certificate error | Check the certificate chain, hostname, file permissions, and that both paths are mounted. |
| Agents cannot connect | Confirm the server origin is reachable from the agent network and that a reverse proxy forwards gRPC over HTTP/2. |
| Setup is no longer available | Setup is one-time. Use the existing operator account, or remove the databases to start over. |
| Address already in use | Change the published port or `NODEYE_SERVER_ADDR`. |
| Database lock or busy errors | Stop other server processes using the same database files. |
