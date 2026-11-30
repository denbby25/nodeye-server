<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="web/public/brand/logo-dark.png">
    <img src="web/public/brand/logo-light.png" width="84" height="84" alt="">
  </picture>
</p>

<h1 align="center">Nodeye Server</h1>

<p align="center">Self-hosted monitoring for Linux hosts, Docker containers, and the services they run.</p>

<p align="center">
  <a href="#quick-start">Quick start</a> ·
  <a href="docs/configuration.md">Configuration</a> ·
  <a href="docs/operation.md">Operation</a> ·
  <a href="LICENSE">Apache-2.0</a>
</p>

Nodeye Server brings host metrics, Docker inventory and logs, uptime checks, and alert history into one web console. It runs as a single container and stores its state in SQLite. A self-hosted installation can enroll as many hosts as its hardware can support.

- **Nodeye Server** hosts the web console and the API for web and mobile clients. It manages enrollment, alerts, uptime history, and audit records.
- **[Nodeye Agent](https://github.com/denbby25/nodeye-agent)** runs on each Linux host. It collects host and Docker metrics, runs uptime checks, and streams results to the server over an outbound connection.
- **Nodeye Mobile** is a paid companion app that will deliver push alerts. It is still in development and unavailable for beta testing. The bundled web console is available today.

## Quick start

Save this as `compose.yaml` on a machine with Docker and the Compose plugin.

```yaml
services:
  server:
    image: ghcr.io/denbby25/nodeye-server:latest
    restart: unless-stopped
    ports:
      - "127.0.0.1:4100:4100"
    volumes:
      - nodeye-data:/var/lib/nodeye

volumes:
  nodeye-data:
```

```sh
docker compose up -d
```

Open [http://127.0.0.1:4100](http://127.0.0.1:4100) to create your operator account. In the console, open **Servers → Add server**, save the server name, then run the generated installation command on the Linux host you want to monitor.

The example listens on loopback. For browsers or agents on other hosts, follow the [installation guide](docs/installation.md) to publish a reachable address and configure HTTPS.

## Documentation

| Guide | Covers |
| --- | --- |
| [Installation](docs/installation.md) | Agent connections, HTTPS, backups, and upgrades |
| [Configuration](docs/configuration.md) | Environment variables, browser origins, and proxy behavior |
| [Operation](docs/operation.md) | Metrics, alerts, audit history, and cloud check-ins |
| [Development](docs/development.md) | Source builds and local checks |

## License

Nodeye Server is licensed under [Apache License 2.0](LICENSE). The [third-party notices](docs/third-party.md) list separate terms for upstream material bundled with the console.
