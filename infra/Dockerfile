# The Leyra server (crates/leyra-server), built with Postgres, Meilisearch and S3 support
# (`services`). One process serves the API and the sync socket at /sync.
#   docker build -f infra/Dockerfile -t leyra-server .
FROM rust:1-bookworm AS server-builder
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked -p leyra-server --features services \
 && cp target/release/leyra-server /leyra-server

FROM debian:bookworm-slim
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
    LEYRA_DATA_DIR=/data
VOLUME /data
EXPOSE 3000
HEALTHCHECK --interval=10s --timeout=5s --start-period=10s --retries=6 \
  CMD curl -fsS http://localhost:3000/health || exit 1
CMD ["leyra-server"]

