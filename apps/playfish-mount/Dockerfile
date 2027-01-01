# syntax=docker/dockerfile:1
# apps/playfish-mount/Dockerfile
# Blofish: https://playfish.org
# Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
#
# Docker image for playfish-mount, the privileged NFS/SMB share mounter.

# Build from the workspace root:  docker build -f apps/playfish-mount/Dockerfile -t playfish-mount .

FROM rust:1-trixie AS build
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked -p playfish-mount \
 && cp target/release/playfish-mount /usr/local/bin/playfish-mount

FROM debian:trixie-slim
# mount.nfs and mount.cifs do the actual mounting.
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates tini nfs-common cifs-utils \
 && rm -rf /var/lib/apt/lists/* \
 && mkdir -p /config /shares
COPY --from=build /usr/local/bin/playfish-mount /usr/local/bin/playfish-mount

ENV BLOFISH_MOUNT_BIND=0.0.0.0:9092 \
    BLOFISH_MOUNT_CONFIG=/config \
    BLOFISH_SHARES_DIR=/shares \
    RUST_LOG=info

# Runs as root: mounting needs it. It has no published ports and no web interface.
EXPOSE 9092/tcp
VOLUME ["/config"]
HEALTHCHECK --interval=5s --timeout=3s --start-period=5m CMD ["test", "-f", "/run/playfish-mount/ready"]
ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/playfish-mount"]
