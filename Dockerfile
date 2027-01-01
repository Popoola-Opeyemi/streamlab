# syntax=docker/dockerfile:1
ARG MEDIAMTX_VERSION=1.23.0
FROM bluenviron/mediamtx:${MEDIAMTX_VERSION} AS mediamtx

FROM oven/bun:1 AS frontend
WORKDIR /app/frontend
COPY frontend/package.json frontend/bun.lock ./
RUN bun install --frozen-lockfile
COPY frontend/ ./
RUN bun --bun run build

FROM rust:bookworm AS backend
WORKDIR /app
COPY Cargo.toml Cargo.lock* ./
COPY crates/ crates/
COPY --from=frontend /app/frontend/dist/ frontend/dist/
RUN cargo build --release -p streamlab-server

FROM debian:bookworm-slim AS runtime
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl ffmpeg \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --create-home streamlab \
    && install -d -o streamlab -g streamlab /var/lib/streamlab /var/lib/streamlab/import
COPY --from=backend /app/target/release/streamlab-server /usr/local/bin/streamlab-server
COPY --from=mediamtx /mediamtx /usr/local/bin/mediamtx
USER streamlab
WORKDIR /home/streamlab
ENV STREAMLAB_DATA_DIR=/var/lib/streamlab \
    STREAMLAB_HTTP_HOST=0.0.0.0 \
    STREAMLAB_RTSP_HOST=0.0.0.0
EXPOSE 8080/tcp 8554/tcp
ENTRYPOINT ["/usr/local/bin/streamlab-server"]
