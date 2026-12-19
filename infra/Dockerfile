# The Leyra server (crates/leyra-server), built with Postgres, Meilisearch and S3 support
# (`services`). One process serves the API, the sync socket at /sync and the web app.
# The web app (a static SPA) is built from the pulsar-hub repository (products/leyra), passed as the
# "hub" build context:  docker build -f infra/Dockerfile --build-context hub=../pulsar-hub .
FROM node:22-alpine AS web-builder
ENV COREPACK_ENABLE_DOWNLOAD_PROMPT=0
RUN corepack enable
WORKDIR /hub
COPY --from=hub . .
RUN pnpm install --frozen-lockfile --filter "@pulsar/leyra..."
RUN pnpm --filter @pulsar/leyra typecheck && pnpm --filter @pulsar/leyra build

FROM rust:1-bookworm AS server-builder
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked -p leyra-server --features services \
 && cp target/release/leyra-server /leyra-server

# The server alone (no web app): `--target server`; CI builds and starts this stage.
FROM debian:bookworm-slim AS server
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --system --home /data leyra \
 && mkdir -p /data && chown leyra /data
COPY --from=server-builder /leyra-server /usr/local/bin/leyra-server
USER leyra
# Migrations run at startup. SYNC_PORT=0: the sync socket is served by the API at /sync.
ENV NODE_ENV=production \
    HOST=0.0.0.0 \
    API_PORT=3000 \
    SYNC_PORT=0 \
    SYNC_ON_API=1 \
    LEYRA_DATA_DIR=/data
VOLUME /data
EXPOSE 3000
HEALTHCHECK --interval=10s --timeout=5s --start-period=10s --retries=6 \
  CMD curl -fsS http://localhost:3000/health || exit 1
CMD ["leyra-server"]

# The published image: the server and the web app it serves.
FROM server
COPY --from=web-builder /hub/products/leyra/dist /app/web
ENV LEYRA_WEB_DIR=/app/web
