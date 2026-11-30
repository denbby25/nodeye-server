# Nodeye Server

Nodeye Server is the self-hosted instance of [Nodeye](https://nodeye.app/). It provides the monitoring dashboard, agent enrollment, uptime checks, alerts, and audit history for your infrastructure. Self-hosted installations can enroll unlimited nodes.

Visit [nodeye.app](https://nodeye.app/) for the hosted service.

## Install with Docker

The image serves the console and API on port 4100 over HTTP by default. Keep the data volume when replacing the container so setup, sessions, agent enrollments, and history are retained.

### Docker run

```sh
docker run -d --name nodeye-server --restart unless-stopped \
  -p 4100:4100 \
  -v nodeye-server-data:/var/lib/nodeye \
  ghcr.io/denbby25/nodeye-server:latest

docker logs -f nodeye-server
```

Open `http://127.0.0.1:4100` and complete setup. Enter the operator name and password on the first visit. Later sign-ins require only the password.

For agents on other hosts, set `NODEYE_SERVER_ORIGIN` to the address they can reach. To use HTTPS, use an HTTPS origin and provide a certificate chain and private key with `NODEYE_SERVER_TLS_CERT` and `NODEYE_SERVER_TLS_KEY`. The container user needs read access to both files.

### Docker Compose

Save this as `compose.yaml`.

```yaml
services:
  server:
    image: ghcr.io/denbby25/nodeye-server:latest
    container_name: nodeye-server
    restart: unless-stopped
    ports:
      - "4100:4100"
    volumes:
      - nodeye-server-data:/var/lib/nodeye

  agent:
    image: ghcr.io/denbby25/nodeye-agent:latest
    container_name: nodeye-agent
    restart: unless-stopped
    network_mode: host
    environment:
      NODEYE_AGENT_SERVER_URL: http://127.0.0.1:4100
      NODEYE_AGENT_SERVER_KEY: YOUR_TOKEN_HERE
    volumes:
      - /var/run/docker.sock:/var/run/docker.sock:ro
      - /:/host:ro,rslave
      - /proc:/host/proc:ro
      - /sys:/host/sys:ro
      - nodeye-agent-data:/var/lib/nodeye

volumes:
  nodeye-server-data:
  nodeye-agent-data:
```

```sh
docker compose up -d
docker compose logs -f server
```

Publish the port on the interface you use to reach the server. The image accepts plain HTTP for self-hosted use. Use HTTPS when the console is reachable outside a trusted network.

### Basic Docker environment variables

| Variable                        | Value or default                                                                                                                           |
| ------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------ |
| `NODEYE_SERVER_ORIGIN`          | Defaults to `*` for browser access through alternate hostnames. Set a public HTTP or HTTPS origin for setup links and enrollment commands. |
| `NODEYE_SERVER_ADDR`            | Listen address. The image uses `0.0.0.0:4100`.                                                                                             |
| `NODEYE_SERVER_TLS_CERT`        | PEM certificate chain for HTTPS.                                                                                                           |
| `NODEYE_SERVER_TLS_KEY`         | PEM private key for HTTPS.                                                                                                                 |
| `NODEYE_SERVER_DATABASE_PATH`   | System SQLite file. The image uses `/var/lib/nodeye/server.sqlite3`.                                                                       |
| `NODEYE_SERVER_ALLOWED_ORIGINS` | Defaults to `*` to accept alternate browser hostnames. Set an empty value to require an exact origin match.                                |
| `NODEYE_LOG_LEVEL`              | Defaults to `info`. Use `debug` for diagnostics.                                                                                           |

See the [configuration reference](docs/configuration.md) for all settings.

## Connect agents

Add a server in the console and run [Nodeye Agent](https://github.com/denbby25/nodeye-agent) on the host. The console generates the enrollment command with the server URL and token. The agent opens an outbound connection, so no inbound agent ports are required.

See [agent operation](docs/operation.md#agents) for enrollment and monitoring behavior.

## Server details and alerts

The server detail page uses a selector for Containers, Images, Volumes, and Networks under **Docker**. The **Processes** tab shows ten Linux host processes per page and defaults to sorting by name, with CPU and resident RAM also available. The console updates the current page once per second while the tab is visible and displays each process’s uptime and command line when available. Data comes from a compatible, connected agent.

CPU, memory, storage, and swap alerts require 60 seconds at or above the configured threshold and 60 seconds below it to recover. Offline alerts require 60 seconds without telemetry and 60 seconds of resumed telemetry to recover. Uptime monitors use their own retry settings.

### Push notification relay

New alerts enter a durable SQLite outbox within the alert transaction. The server uses its registered installation key to periodically send up to 100 alert IDs and categories to the hosted API. It deletes outbox rows after the API acknowledges the batch. If the connection fails, it retries with backoff. Alert messages, agent identifiers, and hostnames stay on the installation.

Clients can register or remove an opted-in Firebase device with `PUT` or `DELETE /api/v1/notification-devices` using the operator session cookie and the same `X-Nodeye-Client: v1` header and origin proof as other operator settings writes. Send `{"token":"<FCM registration token>"}` and expect `204 No Content` when the hosted API saves the change. The local server signs the request with its registered installation identity. Configure delivery in the [hosted API](../nodeye-api/README.md#firebase-push-notifications).

## Run locally in Docker

To use a local image, build it from this checkout and replace the GHCR image name in either example with `nodeye-server:local`.

```sh
docker build -t nodeye-server:local .
```

## Documentation

- [Installation](docs/installation.md)
- [Configuration](docs/configuration.md)
- [Operation](docs/operation.md)
- [Reporting a security issue](SECURITY.md)
- [Building and contributing](CONTRIBUTING.md)

## License

Available under the [MIT License](LICENSE-MIT) or the [Apache License 2.0](LICENSE-APACHE), at your option.
