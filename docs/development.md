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

Open `http://127.0.0.1:4100` to use the console served from `web/dist`. For console development, run `npm run dev` in `web/` and start the server with `NODEYE_SERVER_ORIGIN=http://127.0.0.1:5174`. Open the Vite console on port `5174`. Vite proxies API and WebSocket traffic to port `4100`.

The repository's `compose.yaml` builds the checkout locally. Run `docker compose up --build -d` from the checkout root to run it in Docker.

## Local checks

Run the Rust checks from the checkout root.

```sh
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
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
| `proto/` | Agent gRPC contract |
| `web/` | Vite console bundled into the container image |
