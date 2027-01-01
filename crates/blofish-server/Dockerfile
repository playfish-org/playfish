# syntax=docker/dockerfile:1
# crates/blofish-server/Dockerfile
# Blofish: https://playfish.org
# Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
#
# Multi-stage Docker image for the Blofish server (web build, Rust build, slim runtime).

# Build from the workspace root:  docker build -f crates/blofish-server/Dockerfile -t blofish-server .

FROM node:24-slim AS web
# (@libfish/web comes from the libfish submodule: file:../libfish/web.)
COPY libfish/web /app/libfish/web
WORKDIR /app/blofish-web
COPY blofish-web/package.json blofish-web/package-lock.json ./
RUN npm ci
COPY blofish-web/ ./
# The version (from Cargo.toml) and the build (from the deploy), for the About.
COPY Cargo.toml /app/Cargo.toml
ARG FISH_BUILD=dev
RUN npm run build

# A small ffmpeg, for one thing: a frame from a video that isn't on TMDB, as its poster. Decoders,
# demuxers and filters, and only the JPEG encoder; dav1d for AV1. (Playfish's has more: it plays.)
# Pinned by checksum; FFmpeg's signature was checked against its release key
# (FCF9 86EA 15E6 E293 A564 4F10 B432 2F04 D676 58D8).
FROM debian:trixie-slim AS ffmpeg
ARG FFMPEG_VERSION=8.1.4
ARG FFMPEG_SHA256=8155bdaf6640bfcec206d543a152832d1737a225eb64edf7d9e4f912f0f04bac
RUN apt-get update && apt-get install -y --no-install-recommends \
      build-essential nasm pkg-config curl ca-certificates xz-utils libdav1d-dev zlib1g-dev \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /build
RUN curl -fsSLo ffmpeg.tar.xz "https://ffmpeg.org/releases/ffmpeg-${FFMPEG_VERSION}.tar.xz" \
 && echo "${FFMPEG_SHA256}  ffmpeg.tar.xz" | sha256sum -c - \
 && mkdir src && tar xf ffmpeg.tar.xz -C src --strip-components=1 && cd src \
 && ./configure --prefix=/opt/ffmpeg \
      --enable-libdav1d --enable-zlib \
      --disable-autodetect --disable-doc --disable-ffplay --disable-debug \
      --disable-network --disable-avdevice --disable-indevs --disable-outdevs \
      --disable-encoders --enable-encoder=mjpeg --disable-muxers --enable-muxer=image2 \
      --enable-shared --disable-static --extra-ldflags="-Wl,-rpath,/opt/ffmpeg/lib" \
 && make -j"$(nproc)" \
 && make install \
 && rm -rf /opt/ffmpeg/include /opt/ffmpeg/share /opt/ffmpeg/lib/pkgconfig \
 && strip /opt/ffmpeg/bin/* /opt/ffmpeg/lib/*.so.*

FROM rust:1-trixie AS build
# The build (from the deploy): /api/about reports it.
ARG FISH_BUILD=dev
# Optional TMDB key compiled into the binary (see tmdb.rs). Passed by docker-compose from .env.
ARG BLOFISH_TMDB_API_KEY=""
ENV BLOFISH_TMDB_API_KEY=${BLOFISH_TMDB_API_KEY}
WORKDIR /src
COPY . .
COPY --from=web /app/blofish-web/dist blofish-web/dist
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked -p blofish-server \
 && cp target/release/blofish-server /usr/local/bin/blofish-server

FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates tini libdav1d7 \
 && rm -rf /var/lib/apt/lists/* \
 && mkdir -p /config /data/media \
 && chown -R 99:100 /config /data
COPY --from=ffmpeg /opt/ffmpeg /opt/ffmpeg
RUN ln -s /opt/ffmpeg/bin/ffmpeg /opt/ffmpeg/bin/ffprobe /usr/local/bin/ \
 && ffmpeg -hide_banner -version | head -1
COPY --from=build /usr/local/bin/blofish-server /usr/local/bin/blofish-server

ENV BLOFISH_BIND=0.0.0.0:7979 \
    BLOFISH_CONFIG=/config \
    RUST_LOG="info,sqlx=warn,tower_http=warn,lofty=error,html5ever=error"

# Unraid defaults: nobody (99) / users (100). Override with `--user PUID:PGID`.
USER 99:100
EXPOSE 7979/tcp
VOLUME ["/config", "/data"]
ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/blofish-server"]
