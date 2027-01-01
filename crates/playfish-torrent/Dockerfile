# syntax=docker/dockerfile:1
# crates/playfish-torrent/Dockerfile
# Blofish: https://playfish.org
# Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
#
# Docker image for the Blofish torrent daemon.

# Build from the workspace root:  docker build -f crates/playfish-torrent/Dockerfile -t playfish-torrent .

FROM rust:1-trixie AS build
RUN apt-get update && apt-get install -y --no-install-recommends cmake clang && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked -p playfish-torrent \
 && cp target/release/playfish-torrent /usr/local/bin/playfish-torrent

FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates tini \
 && rm -rf /var/lib/apt/lists/* \
 && mkdir -p /config /data/torrents \
 && chown -R 99:100 /config /data
COPY --from=build /usr/local/bin/playfish-torrent /usr/local/bin/playfish-torrent

ENV BLOFISH_TORRENT_BIND=0.0.0.0:9091 \
    BLOFISH_TORRENT_DATA=/config \
    BLOFISH_TORRENT_DOWNLOAD_DIR=/data/torrents \
    BLOFISH_TORRENT_LISTEN_PORT=6881 \
    RUST_LOG=info,librqbit=warn,librqbit_dht=warn,librqbit_tracker_comms=warn

# Unraid defaults: nobody (99) / users (100). Override with `--user PUID:PGID`.
USER 99:100
EXPOSE 9091/tcp 6881/tcp 6881/udp
VOLUME ["/config", "/data"]
ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/playfish-torrent"]
