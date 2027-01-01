#!/bin/bash
# deploy/unraid/deploy.sh
# Playfish: https://playfish.org
# Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
#
# Deploys Playfish to the Unraid server: tests, sends the sources, builds and restarts there.

# deploy/unraid/deploy.sh [--skip-tests]   (see libfish/deploy/unraid/README.md)
APP=playfish
# Playfish (with downloading built in); and the torrent client as a container of its own, where the
# router sends its traffic through a VPN by its address (PLAYFISH_TORRENT_URL in Playfish's template).
IMAGES=(
  "playfish-server|apps/playfish-server/Dockerfile|playfish"
  "playfish-torrent|crates/playfish-torrent/Dockerfile|playfish-torrent"
)
# The remote's tests first: TV navigation has broken quietly before.
before() { npm --prefix web test; }
source "$(dirname "$0")/../../libfish/deploy/unraid/deploy-lib.sh"
