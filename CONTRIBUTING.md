# Contributing to Nodeye Server

Use the Rust toolchain pinned in `rust-toolchain.toml`. Run these checks from the root of the server checkout.

```sh
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

Build and test the console from `web/`.

```sh
npm ci
npm run build
npm run lint
npm run format:check
npm run test:layout
```

The layout suite requires a running server and a valid operator password in `NODEYE_LAYOUT_PASSWORD`. Keep automated frontend tests limited to responsiveness, text fit, and image fit.

Keep startup and routing in `src/lib.rs`, WebSocket views in `src/web/`, and agent traffic in `src/gateway/`. Use typed errors at process and protocol boundaries. Add focused regression tests next to the affected code. The protocol, logging, and uptime settings files mirror the agent contract; keep them compatible when changing shared behavior.

The Git and Docker ignore files list public sources and build inputs explicitly. Update them when adding a source directory or a new distributable file. Keep operator credentials, enrollment tokens, runtime databases, certificates, and local configuration out of examples, logs, and commits.

## Publishing an image

Update the package version in `Cargo.toml` and refresh `Cargo.lock` if the version changed. Once that commit is on `main`, push a Git tag matching the package version in `vMAJOR.MINOR.PATCH` format. For example, for version `1.0.1` run:

```sh
git tag -a v1.0.1 -m 'Nodeye Server 1.0.1'
git push origin refs/tags/v1.0.1
```

GitHub Actions uses its built-in `GITHUB_TOKEN` to publish `ghcr.io/denbby25/nodeye-server` for Linux AMD64 and ARM64. Each successful release publishes its numbered tag, such as `1.0.1`, and updates `latest` to the same image. After the first publish, set the package visibility to **Public** in [GitHub package settings](https://docs.github.com/en/packages/learn-github-packages/configuring-a-packages-access-control-and-visibility) to enable anonymous pulls.
