# syntax=docker/dockerfile:1
# apps/playfish-server/Dockerfile
# Playfish: https://playfish.org
# Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
#
# Docker image for Playfish, with a trimmed ffmpeg and GPU transcoding support, and downloading
# built in (Blofish and its torrent client run inside the same program, when setup turns it on).

# Build from the workspace root:  docker build -f apps/playfish-server/Dockerfile -t playfish-server .

FROM node:24-slim AS web
# (@libfish/web comes from the libfish submodule: file:../libfish/web.)
COPY libfish/web /app/libfish/web
WORKDIR /app/web
COPY web/package.json web/package-lock.json ./
RUN npm ci
COPY web/ ./
# The version (from Cargo.toml) and the build (from the deploy), for the About.
COPY Cargo.toml /app/Cargo.toml
ARG FISH_BUILD=dev
RUN npm run build

# Playfish's own ffmpeg: only what playing a library needs, like Jellyfin's build. All of
# ffmpeg's built-in decoders, demuxers, muxers and filters, plus x264 (H.264 out), zimg (HDR
# tone mapping) and dav1d (AV1 in); none of the X11, network or device extras Debian's package
# brings (it pulled in 424 MB, mostly Mesa/LLVM).
#
# GPUs: VAAPI (Intel and AMD) everywhere, and on amd64 also NVIDIA's NVENC/NVDEC, loaded at run
# time from the host's driver (nv-codec-headers 12.0: drivers 520 and newer). Playfish tests what
# works when it starts and uses the CPU otherwise.
#
# Downloads are pinned by checksum. FFmpeg's signature was checked against its release key
# (FCF9 86EA 15E6 E293 A564 4F10 B432 2F04 D676 58D8).
FROM debian:trixie-slim AS ffmpeg
ARG TARGETARCH
ARG FFMPEG_VERSION=8.1.4
ARG FFMPEG_SHA256=8155bdaf6640bfcec206d543a152832d1737a225eb64edf7d9e4f912f0f04bac
ARG NVCODEC_VERSION=12.0.16.1
ARG NVCODEC_SHA256=bfb3306f22c169fedcfc5489b344f414089eec796ffd528412677b0c872bc6e2
RUN apt-get update && apt-get install -y --no-install-recommends \
      build-essential nasm pkg-config curl ca-certificates xz-utils \
      libx264-dev libzimg-dev libdav1d-dev zlib1g-dev libva-dev libdrm-dev \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /build
RUN if [ "$TARGETARCH" = "amd64" ]; then \
      curl -fsSLo nvh.tar.gz "https://github.com/FFmpeg/nv-codec-headers/releases/download/n${NVCODEC_VERSION}/nv-codec-headers-${NVCODEC_VERSION}.tar.gz" \
      && echo "${NVCODEC_SHA256}  nvh.tar.gz" | sha256sum -c - \
      && tar xzf nvh.tar.gz && make -C "nv-codec-headers-${NVCODEC_VERSION}" install PREFIX=/usr/local \
      && rm -rf nvh.tar.gz "nv-codec-headers-${NVCODEC_VERSION}"; \
    fi
RUN curl -fsSLo ffmpeg.tar.xz "https://ffmpeg.org/releases/ffmpeg-${FFMPEG_VERSION}.tar.xz" \
 && echo "${FFMPEG_SHA256}  ffmpeg.tar.xz" | sha256sum -c - \
 && mkdir src && tar xf ffmpeg.tar.xz -C src --strip-components=1 && cd src \
 && if [ "$TARGETARCH" = "amd64" ]; then \
      GPU="--enable-ffnvcodec --enable-nvenc --enable-nvdec --enable-cuvid"; ENC=",h264_nvenc"; \
    else GPU=""; ENC=""; fi \
 && ./configure --prefix=/opt/ffmpeg \
      --enable-gpl --enable-libx264 --enable-libzimg --enable-libdav1d --enable-zlib \
      --enable-vaapi --enable-libdrm $GPU \
      --disable-autodetect --disable-doc --disable-ffplay --disable-debug \
      --disable-network --disable-avdevice --disable-indevs --disable-outdevs \
      --disable-encoders --enable-encoder="libx264,aac,flac,mjpeg,png,webvtt,pcm_s16le,h264_vaapi${ENC}" \
      --enable-shared --disable-static --extra-ldflags="-Wl,-rpath,/opt/ffmpeg/lib" \
 && make -j"$(nproc)" \
 && make install \
 && rm -rf /opt/ffmpeg/include /opt/ffmpeg/share /opt/ffmpeg/lib/pkgconfig \
 && strip /opt/ffmpeg/bin/* /opt/ffmpeg/lib/*.so.*

FROM rust:1-trixie AS build
# The build (from the deploy): /api/about reports it.
ARG FISH_BUILD=dev
# Optional TMDB key compiled into the binary, for Playfish's own library (local/mod.rs) and for
# downloading (crates/blofish-server/src/tmdb.rs): one key for both, given by either name (the
# release passes the repository's secret, docker-compose the one in .env, the Unraid deploy the
# server's playfish-server.args).
ARG PLAYFISH_TMDB_API_KEY=""
ARG BLOFISH_TMDB_API_KEY=""
ENV PLAYFISH_TMDB_API_KEY=${PLAYFISH_TMDB_API_KEY:-$BLOFISH_TMDB_API_KEY} \
    BLOFISH_TMDB_API_KEY=${BLOFISH_TMDB_API_KEY:-$PLAYFISH_TMDB_API_KEY}
WORKDIR /src
COPY . .
COPY --from=web /app/web/dist web/dist
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked -p playfish-server \
 && cp target/release/playfish-server /usr/local/bin/playfish-server

FROM debian:trixie-slim
ARG TARGETARCH
# AMD GPUs need Mesa's VAAPI driver, which brings LLVM (about 150 MB): only when asked for
# (PLAYFISH_AMD_GPU=true in .env). Intel's driver (amd64) and NVIDIA's (from the host) don't.
ARG AMD_GPU=false
# The libraries Playfish's ffmpeg was built against, and the GPU drivers.
RUN sed -i "s/^Components: main$/Components: main non-free/" /etc/apt/sources.list.d/debian.sources \
 && apt-get update \
 && GPU="" \
 && if [ "$TARGETARCH" = "amd64" ]; then GPU="intel-media-va-driver-non-free"; fi \
 && if [ "$AMD_GPU" = "true" ]; then GPU="$GPU mesa-va-drivers"; fi \
 && apt-get install -y --no-install-recommends ca-certificates tini libx264-164 libzimg2 libdav1d7 libva2 libva-drm2 libdrm2 $GPU \
 && rm -rf /var/lib/apt/lists/* \
 && mkdir -p /config /data \
 && chown -R 99:100 /config
COPY --from=ffmpeg /opt/ffmpeg /opt/ffmpeg
RUN ln -s /opt/ffmpeg/bin/ffmpeg /opt/ffmpeg/bin/ffprobe /usr/local/bin/ \
 && ffmpeg -hide_banner -version | head -1
COPY --from=build /usr/local/bin/playfish-server /usr/local/bin/playfish-server

# NVIDIA's container runtime hands the video driver in when this asks for it.
ENV NVIDIA_DRIVER_CAPABILITIES=compute,video,utility \
    PLAYFISH_BIND=0.0.0.0:7980 \
    PLAYFISH_CONFIG=/config \
    RUST_LOG="info,sqlx=warn,tower_http=warn,lofty=error,html5ever=error,librqbit=warn,librqbit_dht=warn,librqbit_tracker_comms=warn"

# Unraid defaults: nobody (99) / users (100). Override with `--user PUID:PGID`.
USER 99:100
# 7980: the web app and API. 6881: the torrent client's peers (with downloading built in).
EXPOSE 7980/tcp 6881/tcp 6881/udp
VOLUME ["/config"]
ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/playfish-server"]
