<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="web/public/brand/logo-dark.png">
    <img src="web/public/brand/logo-light.png" width="84" height="84" alt="">
  </picture>
</p>

<h1 align="center">Nodeye Server</h1>

<p align="center">Self-hosted monitoring for Linux hosts, Docker containers, and the services they run.</p>

<p align="center">
  <a href="https://nodeye.app">nodeye.app</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#documentation">Documentation</a> ·
  <a href="LICENSE">Apache-2.0</a>
</p>

- **Find overloaded hosts.** Track CPU, memory, disk space, and network traffic in real time. See which processes are using the most CPU or memory.
- **Manage Docker from the browser.** Inspect containers, images, volumes, and networks. Stream logs, restart containers, and schedule image updates. Review changes in the audit log.
- **Catch outages.** Run HTTP, DNS, and network checks from your hosts. Review alerts for downtime, expiring TLS certificates, and sustained resource usage.

[Nodeye Agent](https://github.com/denbby25/nodeye-agent) runs on each monitored Linux host to collect metrics and run checks. Nodeye Server receives the results and provides the web console and backend for web and mobile clients. Self-hosted installations have no fixed enrollment limit.

**Nodeye Mobile** is a paid companion app for push alerts. It is still in development and unavailable for beta testing.

## Quick start

Save this as `compose.yaml` on a Linux host with Docker Engine and the Compose plugin.

```yaml
services:
  server:
    image: ghcr.io/denbby25/nodeye-server:latest
    restart: unless-stopped
    ports:
      - "4100:4100"
    volumes:
      - nodeye-data:/var/lib/nodeye

  agent:
    image: ghcr.io/denbby25/nodeye-agent:latest
    restart: unless-stopped
    network_mode: host
    environment:
      NODEYE_AGENT_SERVER_URL: http://localhost:4100
      NODEYE_AGENT_SERVER_KEY: YOUR_TOKEN_HERE
    volumes:
      - /var/run/docker.sock:/var/run/docker.sock:ro
      - /:/host:ro,rslave
      - /proc:/host/proc:ro
      - /sys:/host/sys:ro
      - nodeye-agent-data:/var/lib/nodeye

volumes:
  nodeye-data:
  nodeye-agent-data:
```

```sh
docker compose up -d server
```

Open `http://<server-ip>:4100` to create your operator account. On the server itself, open [http://localhost:4100](http://localhost:4100). In the console, open **Servers → Add server**, copy the enrollment token, and save the server name. Replace `YOUR_TOKEN_HERE` in `compose.yaml` with the token, then start the agent.

```sh
docker compose up -d agent
```

For an agent on another Linux host, use the installation command from the console and a server URL that host can reach. See the [installation guide](docs/installation.md) for HTTPS.

## Documentation

| Guide | Covers |
| --- | --- |
| [Installation](docs/installation.md) | Agent connections, HTTPS, backups, and upgrades |
| [Configuration](docs/configuration.md) | Environment variables, browser origins, and proxy behavior |
| [Operation](docs/operation.md) | Metrics, alerts, audit history, and cloud check-ins |
| [Development](docs/development.md) | Source builds and local checks |

## License

Nodeye Server is licensed under [Apache License 2.0](LICENSE).
