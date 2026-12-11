<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="web/public/brand/logo-dark.png">
    <img src="web/public/brand/logo-light.png" width="88" height="88" alt="">
  </picture>
</p>

<h1 align="center">Nodeye Server</h1>

<p align="center">Self-hosted monitoring for Linux hosts, Docker containers, and the services they run.</p>

<p align="center">
  <a href="https://nodeye.app">nodeye.app</a> ·
  <a href="#screenshots">Screenshots</a> ·
  <a href="#quick-start">Try it with Docker</a> ·
  <a href="#documentation">Documentation</a> ·
  <a href="LICENSE">Apache-2.0</a>
</p>

Check whether your home server is running out of space. When a website goes down, pull up its uptime history and the container logs from the same dashboard. This is the self-hosted version of Nodeye, for a single Linux host or a whole fleet.

- **Find the server that’s struggling.** See which hosts are online, spot a disk filling up, and check which processes are using the most CPU or memory.
- **Troubleshoot Docker from the browser.** See what’s running, read live logs, and start, stop, or restart a container from the console.
- **See when a service went down.** Monitor websites and APIs, track response times, and see when they recovered.
- **Keep track of what needs attention.** Review active and resolved alerts for offline hosts, unhealthy containers, and certificates nearing expiry.

[Nodeye Agent](https://github.com/denbby25/nodeye-agent) collects metrics and runs checks on each Linux host. Nodeye Server brings those results together in the web console and provides the backend for web and mobile clients. Self-hosted installations have no fixed enrollment limit.

If your dashboard is hard to reach from outside your network, Nodeye Cloud hosts it for you. Agents connect outbound, so you can monitor private hosts without a public IP or port forwarding. [Explore Nodeye Cloud](https://nodeye.app/#pricing).

**Nodeye Mobile** is a paid companion app for push alerts, still in development and unavailable for beta testing.

The mobile app reads `widget_snapshot` over the authenticated `/api/v1/live` WebSocket. The command returns server and uptime counts, fleet resource percentages, and the sources and times of recent alerts. It leaves alert acknowledgement and audit history untouched.

Mobile clients open the live WebSocket with `?projection=mobile`. Server detail and Docker subscriptions send the fields used by those screens. Chart history follows the active subscription, and Docker inventory replies include the fields used by the image, volume, and network screens.

The read-only `activity_history` command on `/api/v1/live` returns host process peaks or recent Docker Engine events for an enabled server with a connected agent that supports activity history.

## Screenshots

### Overview

![Nodeye overview showing server health, uptime checks, recent alerts, and fleet resource usage](docs/screenshots/overview.webp)

### Server dashboard

![Nodeye server dashboard showing host information, storage usage, and CPU, memory, load, and bandwidth charts](docs/screenshots/server-dashboard.webp)

### Docker

![Nodeye Docker page showing a server selector, Docker usage charts, and tabs for containers, images, volumes, and networks](docs/screenshots/docker.webp)

### Uptime

![Nodeye uptime view showing the monitor list, heartbeat history, and a response-time chart](docs/screenshots/uptime.webp)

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

| Guide                                  | Covers                                              |
| -------------------------------------- | --------------------------------------------------- |
| [Installation](docs/installation.md)   | Agent connections, HTTPS, backups, and upgrades     |
| [Configuration](docs/configuration.md) | Environment variables, TLS, and proxy behavior      |
| [Operation](docs/operation.md)         | Metrics, alerts, audit history, and cloud check-ins |
| [Development](docs/development.md)     | Source builds and local checks                      |

## Acknowledgments

Nodeye’s web console draws inspiration from [Beszel](https://github.com/henrygd/beszel) and [Uptime Kuma](https://github.com/louislam/uptime-kuma) for the way they make server health and uptime easy to read at a glance.

## License

Nodeye Server is licensed under [Apache License 2.0](LICENSE).
