#!/usr/bin/env bash
# apps/playfish-tvos/testflight.sh
# Playfish: https://playfish.org
# Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
#
# The Apple TV app for a release, built on this Mac and uploaded to TestFlight.

# What .github/workflows/appletv.yml does, for when GitHub has no Mac free:
#
#   apps/playfish-tvos/testflight.sh v1.2.3
#
# Builds the tag (in a temporary worktree, so local changes stay out), signs it with the App
# Store Connect API key, uploads it, and links the release to TestFlight (when the repository's
# TESTFLIGHT_URL variable is set). Needs Xcode (not a beta: App Store Connect refuses those),
# xcodegen, gh, and the key: ~/.appstoreconnect/playfish.env (mode 600) with
#   APPSTORE_KEY_ID=…  APPSTORE_ISSUER_ID=…  (APPLE_TEAM_ID=…: else the repository's variable)
# and the key itself at ~/.appstoreconnect/AuthKey_<key id>.p8.
set -euo pipefail

tag=${1:?usage: testflight.sh v1.2.3}
repo=playfish-org/playfish
conf=${APPSTORE_CONFIG:-$HOME/.appstoreconnect/playfish.env}
# shellcheck disable=SC1090
[ -f "$conf" ] && . "$conf"
: "${APPSTORE_KEY_ID:?not set (in $conf)}" "${APPSTORE_ISSUER_ID:?not set (in $conf)}"
key=${APPSTORE_KEY_PATH:-$HOME/.appstoreconnect/AuthKey_$APPSTORE_KEY_ID.p8}
[ -f "$key" ] || { echo "no API key at $key" >&2; exit 1; }
team=${APPLE_TEAM_ID:-$(gh variable get APPLE_TEAM_ID -R "$repo")}
if xcodebuild -version | grep -qi beta; then echo "Xcode is a beta: App Store Connect won't take its builds" >&2; exit 1; fi

# Xcode wants macOS's own tools (Homebrew's rsync, first on the PATH, makes the export fail).
export PATH="/usr/bin:/bin:/usr/sbin:/sbin:$PATH"

version=${tag#v}
# (Has to go up with every upload, whichever workflow or Mac made it.)
build=$(date -u +%Y%m%d).$(date -u +%H%M)

root=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
git -C "$root" rev-parse -q --verify "refs/tags/$tag" >/dev/null || git -C "$root" fetch -q origin tag "$tag"
work=$(mktemp -d)
trap 'git -C "$root" worktree remove --force "$work/src" >/dev/null 2>&1 || true; rm -rf "$work"' EXIT
git -C "$root" worktree add -q --detach "$work/src" "$tag"
cd "$work/src/apps/playfish-tvos"
xcodegen -q

auth=(-allowProvisioningUpdates -authenticationKeyPath "$key" -authenticationKeyID "$APPSTORE_KEY_ID" -authenticationKeyIssuerID "$APPSTORE_ISSUER_ID")

echo "Building Playfish $version ($build) for Apple TV…"
xcodebuild archive -quiet -project Playfish.xcodeproj -scheme Playfish -destination 'generic/platform=tvOS' \
  -archivePath "$work/Playfish.xcarchive" \
  DEVELOPMENT_TEAM="$team" MARKETING_VERSION="$version" CURRENT_PROJECT_VERSION="$build" CODE_SIGNING_ALLOWED=NO

echo "Uploading to App Store Connect…"
cat > "$work/export.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>method</key><string>app-store-connect</string>
  <key>teamID</key><string>$team</string>
  <key>signingStyle</key><string>automatic</string>
  <key>destination</key><string>upload</string>
</dict></plist>
EOF
xcodebuild -exportArchive -quiet -archivePath "$work/Playfish.xcarchive" -exportPath "$work/export" \
  -exportOptionsPlist "$work/export.plist" "${auth[@]}"
echo "Uploaded: Playfish $version ($build). App Store Connect processes it before TestFlight has it."

url=$(gh variable get TESTFLIGHT_URL -R "$repo" 2>/dev/null || true)
if [ -n "$url" ]; then
  section="## Apple TV

[Playfish on TestFlight]($url): open the link on an iPhone or iPad, or install TestFlight on the
Apple TV and accept the invitation there. Updates arrive through TestFlight."
  if gh release view "$tag" -R "$repo" >/dev/null 2>&1; then
    notes=$(gh release view "$tag" -R "$repo" --json body --jq .body)
    case "$notes" in *"$url"*) ;; *) gh release edit "$tag" -R "$repo" --notes "$notes"$'\n\n'"$section" ;; esac
  else
    gh release create "$tag" -R "$repo" --verify-tag --title "Playfish $version" --notes "$section"
  fi
  echo "The release links to TestFlight."
fi
