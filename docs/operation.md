# Server operation

The server owns the operator account, monitoring state, and agent connections. The web console, REST, WebSocket, and gRPC endpoints share one listener.

## Setup and sessions

The first visit opens setup so you can set the operator name and password. Later sign-ins require the password. Sessions expire after 30 days and are stored as hashes in SQLite. Signing out revokes the current session immediately.

The operator can change the display name and password in **Account**. Changing the password revokes other sessions. Run one server process per database.

## Agents

Open **Servers → Add server** to prepare an enrollment. The dialog shows the token and Docker commands while the enrollment is unsaved. Enter a server name and select **Save** to activate the token. Only saved servers appear in lists and counts or accept agent connections.

The agent uses the generated `NODEYE_AGENT_SERVER_URL` and `NODEYE_AGENT_SERVER_KEY`. Unsaved enrollments are deleted after 24 hours. Pause an agent to disconnect it without revoking its token. Removing an agent revokes the token and deletes its metrics and operation records.

The agent opens one outbound gRPC connection to the configured server URL. HTTPS uses TLS, and the agent accepts self-hosted HTTP by default. Regular monitoring needs no inbound agent ports. Push monitors use an optional listener on the agent. A reverse proxy in front of the server must support HTTP/2 gRPC streaming.

## Monitoring and containers

The agent samples its host and Docker Engine, retains local history, and streams telemetry to the server while connected. Reconnects replay a short window and report larger gaps. Server details show addresses, interfaces, storage mounts, load averages, swap, and current network rates. Process activity, temperature, and GPU charts appear when the agent supplies those readings.

Open **Docker** to select a server and see its resource overview and container, image, volume, and network inventory. Use the star next to the selector to save or clear the default server. The Containers tab provides logs and actions. The activity view shows progress during image pulls and container recreation. Stop and Remove are disabled for Nodeye agent containers. Open the Docker **Settings** tab to schedule container updates or choose **Prune Docker** and select which resources to remove from the selected server. The request is recorded before dispatch and confirmed removals are audited once. Connected agents can also apply scheduled container updates.

The image update checker runs every hour. The audit log and alert retention settings default to 90 days. Change the searchable time zone and retention in **Settings → General**.

## Vulnerability monitoring

Open a server’s settings in the mobile app, turn on **Enable vulnerability checks**, and save. Checks are off by default. The [agent runs Trivy](https://github.com/denbby25/nodeye-agent/blob/main/docs/operation.md#vulnerability-monitoring) on the host’s packages and the local images used by Docker containers, including stopped containers.

Open **Vulnerability** to follow the scan or choose **Scan now**. Reports contain critical findings across both sources. Filter by **Docker** or **Host** and select a result to see affected packages and available fixes.

The server requests a scan when you enable checks and daily at midnight in the installation time zone. Scans have a 30-minute time limit. Individual failed targets are skipped and the remaining targets are scanned within that time limit. Failed or incomplete scans retry after an hour, up to three times. The next daily scan takes priority over pending retries and starts a new retry cycle. A successful container replacement requests a scan of its new image on agents that support targeted scans. The server updates that image in the latest report. The server stores the latest report and can send one notification per scan summarizing newly detected critical findings. See the [Trivy notices](third-party.md#vulnerability-scanning).

<img src="screenshots/vulnerability.webp" width="360" alt="Mobile Vulnerability tab showing critical findings for Docker images and host packages">

## Disk usage

In the mobile app, select **Storage** and choose a mounted filesystem. Open a folder to see which files and subfolders use the most space. The Linux agent calculates folder totals recursively within the selected filesystem.

<img src="screenshots/disk-usage.webp" width="360" alt="Storage details with disk capacity and files and folders listed largest first">

## Uptime monitoring

Choose an agent for each monitor in **Uptime**. The agent runs HTTP, DNS, network, service, and other checks from its own network and keeps its latest assignments during a connection interruption. A monitor assigned to a disconnected agent appears Offline.

Monitor groups summarize active checks on the same agent. A group is Down when any active member is down, Pending while results are incomplete, and Up when all active members are up. Monitor results are stored in the server's metrics database, and Nodeye raises outage and TLS expiry alerts.

See the [agent uptime documentation](https://github.com/denbby25/nodeye-agent/blob/main/docs/operation.md#uptime-monitoring) for supported checks and runtime requirements.

## Alerts

The header notification bell updates over the live connection. Open it to clear the unread count and scroll through alerts. A lightly shaded row identifies a previously unread alert while the list is open. Select **View all** to open the searchable alert history. **Settings** on the Alerts page controls installation alerting and per-server usage thresholds. Defaults are 95% CPU, 90% memory, 95% storage per filesystem, and 95% swap.

CPU, memory, filesystem, and swap alerts require 60 seconds at or above the threshold and 60 seconds below it to recover. Server connection checks run every 60 seconds, consider telemetry stale after 30 seconds by default, and require three consecutive failed checks to alert and two successful checks to recover. Container health alerts require three consecutive failed checks and two passing checks to recover. Uptime checks follow their own retry settings. Restart alerts are limited to one per container per day in the installation time zone.

Under **Alerts → Settings → Docker**, you can turn container update alerts and image-prune reminders on or off separately. Both are on by default when alerting is enabled. The hourly scan groups newly available container updates into one alert. At 08:00 in the installation time zone, Nodeye sends a reminder for each connected server with at least five unused Docker images. The reminder lets you decide when to prune.

## Cloud check-ins and push alerts

After setup, the server registers its installation ID and public key with the hosted Nodeye API. Signed check-ins include the installation display name, online agent count, and aggregate gRPC traffic totals. Local monitoring and the web console work during a hosted API outage.

The Nodeye mobile app uses the hosted relay for push alerts after the phone allows notifications and signs in to the installation's local operator account. The server needs outbound HTTPS access to the hosted API and uses its installation signing key. The server sends signed batches of up to 25 alerts with the same message shown in the inbox, the alert type and state, and the affected server or uptime monitor ID. The relay acknowledges a batch after committing it and deduplicates retries by installation and event ID. The server drops pending alerts when their local history expires. Host telemetry stays on the installation. Device enrollment sends the opted-in device's Firebase Installation ID to the hosted API with a signed, single-use request. Device enrollment expires after seven days without renewal.

## Audit log

Open **Audit log** to review successful sign-ins and user-initiated changes. Entries show the timestamp, action, module, and IP address, newest first. Search and filters use the time zone in **Settings → General**. Retention cleanup runs in the background without creating new entries.

## API

REST and WebSocket endpoints are versioned under `/api/v1`. The console uses a session cookie; REST writes require the `X-Nodeye-Client: v1` header. The gRPC gateway uses `nodeye.agent.v1.AgentGateway/OpenSession` for agent traffic.

The WebSocket endpoint at `/api/v1/live` accepts JSON commands with a UUID `id` and an `op`. Subscriptions return an initial snapshot and then refresh snapshots every second. Replies are `{type:"reply",id,ok,data}` or `{type:"reply",id,ok:false,code,message}`. Session expiry or revocation closes the socket with code `4401`.

Snapshots include `unread_alerts` and `latest_alert_id`. The `alert_notifications` command returns `alerts` and a `next_cursor` for the optional `after` request field. Use `agent` for a server UUID, `source` for `SERVER` or `UPTIME`, and `search` for a literal message substring. Search ignores ASCII letter case and matches non-ASCII characters exactly. Results are newest first, with the alert ID breaking timestamp ties.

The first page includes `server_options`, a list of saved servers with `id` and `name` sorted by name and then ID. `include_servers` overrides the default on any page. Set `mark_seen: true` on the first page to acknowledge the current unread alerts, regardless of the selected filters. The reply always includes `seen_through` and includes `previously_seen_through` when acknowledging.

Subscribe to `{page:"docker",agent}` for a server's Docker metrics and inventory summary. Omit `agent` to use the saved favorite or the first server. The `save_docker_favorite` command takes the server UUID as `agent` and a `favorite` boolean.

`GET /health` reports process health. Native clients use the same JSON contract and a cookie jar for the session cookie. Authenticated clients can register or remove an opted-in push device with `PUT` or `DELETE /api/v1/notification-devices`. Send `{"token":"<Firebase Installation ID>"}` with the usual write headers. A successful update returns `204 No Content`. A successful registration includes the `X-Nodeye-Notification-Scope` response header.
