# Self-hosted console instructions

- Edit shared monitoring screens, including charts, server details, overview, Docker, uptime, and alerts, in [`web/src/features/monitoring`](./web/src/features/monitoring). Both the self-hosted console and the Cloud member console use this source.
- Keep self-hosted account, audit, session, and API integration in [`web/src/features/console`](./web/src/features/console). Validate shared UI edits locally in both consoles. Cloud CI fetches shared source from `nodeye-server/main`. See [development setup](./docs/development.md#shared-react-monitoring-workspace).
