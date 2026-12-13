# Develop Nodeye Server

Use the Rust toolchain pinned in [`rust-toolchain.toml`](../rust-toolchain.toml) and a Node.js version supported by the locked frontend dependencies. The Docker build uses Node.js 26.

## Run from source

```sh
cd web
npm ci
npm run build
cd ..
cargo run --locked
```

Open `http://127.0.0.1:4100` to use the console served from `web/dist`. For console development, run `npm run dev` in `web/` and open the Vite console on port `5174`. Vite proxies API and WebSocket traffic to port `4100`.

The repository's `compose.yaml` builds the checkout locally. Run `docker compose up --build -d` from the checkout root to run it in Docker.

## Local checks

Run the Rust checks from the checkout root.

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

Run the console checks from `web/`.

```sh
npm run lint
npm run format:check
npm run build
npm run test:layout
```

The layout suite needs a running local server with a configured operator, Chromium from `npx playwright install chromium`, and `NODEYE_LAYOUT_PASSWORD` set to the test operator's password. Override `NODEYE_LAYOUT_URL` to use a port other than `4100`. Keep frontend tests focused on responsiveness, text fit, and image fit.

## Source layout

| Path | Responsibility |
| --- | --- |
| `src/lib.rs` | Configuration, server startup, and routing |
| `src/auth.rs`, `src/web/` | Operator sessions and live views |
| `src/gateway/` | Agent sessions, telemetry, and command responses |
| `src/cloud.rs`, `src/cloud/` | Optional hosted API integration |
| `migrations/`, `metrics-migrations/` | Versioned SQLite schemas |
| `nodeye-monitoring` | Monitoring rules, WebSocket commands, and the agent gRPC contract |
| `web/` | Vite console bundled into the container image |

## Shared React monitoring workspace

Edit common screens and styles in `web/src/features/monitoring`. The self-hosted console supplies its account, audit, session, and connection code from `web/src/features/console`. The Cloud member console supplies its own integration from `backend/nodeye-api/web/src/features/member`.

From `backend/nodeye-api/web`, `pnpm dev` and `pnpm build` link the local monitoring source into the Cloud app. For a local Cloud Docker build, run `sh web/scripts/sync-monitoring.sh --stage-local` from `backend/nodeye-api` before building. Cloud CI stages the source from the matching `nodeye-server` branch once per build and records the commit SHA in the image label. Land shared changes on `nodeye-server/main` before running a production Cloud pipeline that depends on them.

## Shared monitoring library

CI refreshes [nodeye-monitoring](https://github.com/denbby25/nodeye-monitoring) from its `main` branch before building. Both platform images in a release use the same resolved lockfile. To test library source edits locally, check out `nodeye-monitoring` alongside `nodeye-server`, `nodeye-api`, and `nodeye-agent`. Add this to `.cargo/config.toml` in their common parent, then run the Rust checks from the affected checkouts.

```toml
paths = ["nodeye-monitoring"]
```

On a fresh machine, run `cargo fetch --locked` in the backend checkout to populate Cargo's dependency cache.

For a release, run `cargo update --package nodeye-monitoring` after the tested monitoring changes land on its `main` branch. Commit the updated `Cargo.lock` so `cargo build --locked` and local Docker builds use the same revision.
