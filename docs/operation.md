# Server operation

The server owns the operator account, monitoring state, and agent connections. The web console, REST, WebSocket, and gRPC endpoints share one listener.

## Setup and sessions

The first visit opens setup. Enter the operator name and password twice. Later sign-ins require the password. Sessions expire after 30 days and are stored as hashes in SQLite. Signing out revokes the current session immediately.

The operator can change the display name and password in **Account**. Changing the password revokes other sessions. Run one server process per database.

## Agents

Open **Servers → Add server** to prepare an enrollment. The dialog shows the token and Docker commands while the enrollment is unsaved. Enter a server name and select **Save** to activate the token. Only saved servers appear in lists and counts or accept agent connections.

The agent uses the generated `NODEYE_AGENT_SERVER_URL` and `NODEYE_AGENT_SERVER_KEY`. Unsaved enrollments are deleted after 24 hours. Pause an agent to disconnect it without revoking its token. Removing an agent revokes the token and deletes its metrics and operation records.

The agent opens one outbound gRPC connection to the configured server URL. HTTPS uses TLS, and the agent accepts self-hosted HTTP by default. Regular monitoring needs no inbound agent ports. Push monitors use an optional listener on the agent. A reverse proxy in front of the server must support HTTP/2 gRPC streaming.

## Monitoring and containers

The agent samples its Linux host and Docker Engine, retains local history, and streams telemetry to the server while connected. Reconnects replay a short window and report larger gaps. Server details show addresses, interfaces, storage mounts, load averages, swap, and current network rates.

Container pages show inventory, logs, and actions. Available actions are start, stop, restart, recreate, and remove. Docker pruning is recorded before dispatch; confirmed results are audited once. Connected agents can also apply scheduled container updates.

The image update checker defaults to enabled and runs every five minutes. The audit log and alert retention settings default to 90 days. Change the searchable time zone, checker, and retention in **Settings → General**.

## Uptime monitoring

Choose an agent for each monitor in **Uptime**. The agent runs HTTP, DNS, network, service, and other checks from its own network and keeps its latest assignments during a connection interruption. A monitor assigned to a disconnected agent appears Offline.

Monitor groups summarize active checks on the same agent. A group is Down when any active member is down, Pending while results are incomplete, and Up when all active members are up. Monitor results are stored in the server's metrics database, and Nodeye raises outage and TLS expiry alerts.

See the [agent uptime documentation](https://github.com/denbby25/nodeye-agent/blob/main/docs/operation.md#uptime-monitoring) for supported checks and runtime requirements.

## Alerts

Open **Alerts** to review monitoring events and clear the unread count. **Settings** controls installation alerting and per-server usage thresholds. Defaults are 95% CPU, 90% memory, 95% storage per filesystem, and 95% swap.

Usage, server offline, and container health alerts require three consecutive failed checks. Two passing checks add a recovery alert and re-arm the rule. An ongoing condition alerts once until it recovers. Restart alerts are limited to one per container per day in the installation time zone.

## Audit log

Open **Audit log** to review successful sign-ins and user-initiated changes. Entries show the timestamp, action, module, and IP address, newest first. Search and filters use the time zone in **Settings → General**. Retention cleanup runs in the background without creating new entries.

## API

REST and WebSocket endpoints are versioned under `/api/v1`. The console uses a session cookie; REST writes require the `X-Nodeye-Client: v1` header. The gRPC gateway uses `nodeye.agent.v1.AgentGateway/OpenSession` for agent traffic.

The WebSocket endpoint at `/api/v1/live` accepts JSON commands with a UUID `id` and an `op`. Subscriptions return an initial snapshot and then refresh snapshots every second. Replies are `{type:"reply",id,ok,data}` or `{type:"reply",id,ok:false,code,message}`. Session expiry or revocation closes the socket with code `4401`.

`GET /health` reports process health. Native clients can use the same JSON contract and a cookie jar for the session cookie.
