#!/bin/bash
# deploy/unraid/deploy.sh
# Playfish: https://playfish.org
# Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
#
# Deploys Playfish to the Unraid server: tests, sends the sources, builds and restarts there.

# deploy/unraid/deploy.sh [--skip-tests]   (see libfish/deploy/unraid/README.md)
APP=playfish
IMAGES=("playfish-server|apps/playfish-server/Dockerfile|playfish")
# The remote's tests first: TV navigation has broken quietly before.
before() { npm --prefix web test; }
source "$(dirname "$0")/../../libfish/deploy/unraid/deploy-lib.sh"
