FROM node:26-trixie-slim AS web
WORKDIR /build/web
COPY web/package.json web/package-lock.json ./
COPY web/tsconfig*.json web/vite.config.ts web/index.html ./
COPY web/public ./public
COPY web/src ./src
RUN npm ci --no-audit --no-fund \
    && npm run build \
    && cp node_modules/@fontsource-variable/inter/LICENSE /build/inter-OFL.txt \
    && rm -rf node_modules /root/.npm

FROM rust:1.100-bookworm AS server
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY migrations ./migrations
COPY metrics-migrations ./metrics-migrations
COPY src ./src
RUN cargo build --locked --release \
    && install -s target/release/nodeye-server /usr/local/bin/nodeye-server \
    && rm -rf target /usr/local/cargo/registry

FROM debian:trixie-slim AS runtime
RUN apt-get update \
    && apt-get upgrade -y \
    && rm -rf /var/lib/apt/lists/*

FROM runtime
COPY --from=server /usr/local/bin/nodeye-server /usr/local/bin/nodeye-server
COPY --from=web /build/web/dist /usr/local/share/nodeye/console
COPY LICENSE docs/licenses/shadcn-admin.txt /usr/share/doc/nodeye-server/
COPY --from=web /build/inter-OFL.txt /usr/share/doc/nodeye-server/
RUN install -d -m 0700 -o 65532 -g 65532 /var/lib/nodeye
ENV NODEYE_SERVER_ADDR=0.0.0.0:4100 \
    NODEYE_SERVER_INSECURE_LOCAL=true \
    NODEYE_SERVER_UI_DIR=/usr/local/share/nodeye/console \
    NODEYE_SERVER_DATABASE_PATH=/var/lib/nodeye/server.sqlite3 \
    SQLITE_TMPDIR=/var/lib/nodeye
USER 65532:65532
EXPOSE 4100
ENTRYPOINT ["/usr/local/bin/nodeye-server"]
