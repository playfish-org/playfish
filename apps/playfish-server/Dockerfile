# syntax=docker/dockerfile:1
# Build from the workspace root:  docker build -f apps/playfish-server/Dockerfile -t playfish-server .

FROM node:24-slim AS web
WORKDIR /web
COPY web/package.json web/package-lock.json ./
RUN npm ci
COPY web/ ./
RUN npm run build:playfish

FROM rust:1-trixie AS build
WORKDIR /src
COPY . .
COPY --from=web /web/dist-playfish web/dist-playfish
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked -p playfish-server \
 && cp target/release/playfish-server /usr/local/bin/playfish-server

FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates tini ffmpeg \
 && rm -rf /var/lib/apt/lists/* \
 && mkdir -p /config /data \
 && chown -R 99:100 /config
COPY --from=build /usr/local/bin/playfish-server /usr/local/bin/playfish-server

ENV PLAYFISH_BIND=0.0.0.0:7980 \
    PLAYFISH_CONFIG=/config \
    RUST_LOG="info,sqlx=warn,tower_http=warn"

# Unraid defaults: nobody (99) / users (100). Override with `--user PUID:PGID`.
USER 99:100
EXPOSE 7980/tcp
VOLUME ["/config"]
ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/playfish-server"]
