# Contributing to Nodeye Server

Small fixes and documentation improvements can go straight to a pull request. For a larger change, open a [feature request](https://github.com/denbby25/nodeye-server/issues/new?template=2-feature-request.yml) first so we can agree on the behavior.

## Run it locally

Follow the [development guide](docs/development.md#run-from-source) to run the Axum server and Vite console. Run the [local checks](docs/development.md#local-checks) for the part you changed.

## Open a pull request

- Describe what changed and how you checked it. Link a related issue if there is one.
- Make shared screen changes in `web/src/features/monitoring` and check them in both consoles. Keep self-hosted account, audit, session, and API integration in `web/src/features/console`. See the [shared UI setup](docs/development.md#shared-react-monitoring-workspace).
- For agent contract changes, use the [shared monitoring crate](https://github.com/denbby25/nodeye-monitoring) and verify compatibility with the Agent.

Follow the [code of conduct](CODE_OF_CONDUCT.md) and use the [security policy](SECURITY.md) for private vulnerability reports.
