#!/bin/bash
# apps/playfish-androidtv/release.sh
# Playfish: https://playfish.org
# Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
#
# Publishes the signed Android TV app as a GitHub release for installed apps to update from.

# Publishes the Android TV app as a release on its public GitHub repository, where installed apps
# look once a day for updates (Updater.kt): tag playfish-tv-<version>, the signed APK attached.
#
#   ./release.sh ["what's new, shown on the TV"]
#
# Before: raise playfishVersion in app/build.gradle.kts (each release a higher one), and commit.
# Needs: gradle.properties' playfishUpdateRepo, keystore.properties (the release key: updates
# signed with any other key are refused by every installed app), and `gh auth login`.
set -euo pipefail
cd "$(dirname "$0")"

repo=$(sed -n 's/^playfishUpdateRepo=//p' gradle.properties)
[ -n "$repo" ] || { echo "Set playfishUpdateRepo=owner/name in gradle.properties first." >&2; exit 1; }
[ -f keystore.properties ] || { echo "No keystore.properties: the release must be signed with the release key." >&2; exit 1; }
version=$(sed -n 's/^val playfishVersion = "\(.*\)"$/\1/p' app/build.gradle.kts)
[ -n "$version" ] || { echo "Couldn't read playfishVersion from app/build.gradle.kts." >&2; exit 1; }
tag="playfish-tv-$version"
if gh release view "$tag" --repo "$repo" >/dev/null 2>&1; then
  echo "$tag is already released: raise playfishVersion in app/build.gradle.kts." >&2
  exit 1
fi

# The Android build needs Java 17 (a newer JDK in JAVA_HOME fails): PLAYFISH_JAVA_HOME, else
# Homebrew's openjdk@17 when it's there, else JAVA_HOME as it is.
jdk=${PLAYFISH_JAVA_HOME:-}
[ -n "$jdk" ] || { [ -d /opt/homebrew/opt/openjdk@17 ] && jdk=/opt/homebrew/opt/openjdk@17; }
JAVA_HOME=${jdk:-${JAVA_HOME:-}} ./gradlew -q assembleRelease
mkdir -p build/release
apk="build/release/playfish-tv-$version.apk"
cp app/build/outputs/apk/release/app-release.apk "$apk"

notes=${1:-"Playfish for Android TV $version."}
gh release create "$tag" "$apk" --repo "$repo" --title "Playfish for Android TV $version" --notes "$notes"
echo "Released $tag: TVs ask about it the next time Playfish starts or comes back to the front (About: at once)."
