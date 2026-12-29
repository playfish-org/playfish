# Playfish for Apple TV

A native tvOS app (SwiftUI and Apple's own player), since tvOS has no web view. It uses the same
API as Playfish's web app:

- sign in with your Playfish account, and pick a profile (with its PIN);
- Home: Continue watching, Next up, and recently added movies and series;
- a tab for each movie and series library;
- movie and series pages, with resume or start from the beginning;
- playback in Apple's player, which resumes where you were and saves your position as you watch;
- Skip Intro, Skip Credits and Next Episode buttons, then the next episode plays on its own.

Apple TV plays H.264 and HEVC (with AC-3 and E-AC-3 sound) itself, so most files are only
repackaged by Playfish, not converted.

The first time it opens, it asks for Playfish's address on your network (for example
`192.168.1.10:7980`).

## Build and install

Needs Xcode and [XcodeGen](https://github.com/yonaskolb/XcodeGen) (`brew install xcodegen`).

```sh
cd apps/playfish-tvos
xcodegen            # makes Playfish.xcodeproj from project.yml
open Playfish.xcodeproj
```

To install it on your Apple TV:

1. In Xcode, select the Playfish target. Under Signing & Capabilities, pick your team. If
   `org.playfish.tv` is taken, change the bundle identifier to one of your own.
2. Pair the Apple TV. On the Apple TV, open Settings → Remotes and Devices → Remote App and Devices.
   In Xcode, open Window → Devices and Simulators; the Apple TV appears there, and you pair it.
3. Choose the Apple TV as the run destination and press Run.

With a free Apple account, an app installed this way stops opening after 7 days, and you have to run
it from Xcode again. With a paid developer account it lasts a year, and you can also put it on
TestFlight.

## Testing in the simulator

Debug builds take a few launch arguments, to skip the remote:

```sh
xcrun simctl spawn booted defaults write org.playfish.tv server http://localhost:7980
xcrun simctl launch booted org.playfish.tv -PlayfishSession <session token> \
  -PlayfishOpen series:60      # or movie:12, or -PlayfishPlay episode:123
```

## Releases on TestFlight

An Apple TV installs apps only from the App Store, TestFlight or Xcode, so Playfish's releases
link to TestFlight. Each version tag (`v1.2.3`) builds the app on GitHub's Macs, signs it and
uploads it to TestFlight (`.github/workflows/appletv.yml`, run by `release.yml`; also by hand:
Actions → Apple TV → Run workflow). Until the setup below is done, that step is skipped.

Once, with the Apple Developer account:

1. **The app in App Store Connect.** In Certificates, Identifiers & Profiles → Identifiers, register
   the App ID `org.playfish.tv` (if it's taken, use another and change `PRODUCT_BUNDLE_IDENTIFIER`
   in `project.yml`). In App Store Connect → Apps → **+** → New App: platform tvOS, that bundle ID,
   a name (it has to be free on the App Store).
2. **An API key** for GitHub: App Store Connect → Users and Access → Integrations → App Store
   Connect API → Team Keys → **+**, access **Admin** (Xcode makes the signing certificate and
   profile with it). Download the `.p8` (it can be downloaded only once); note the Key ID and the
   Issuer ID shown above the list.
3. **GitHub**: the team ID (Membership details on developer.apple.com) and the key:

   ```sh
   gh variable set APPLE_TEAM_ID -R playfish-org/playfish          # the team ID
   gh secret set APPSTORE_KEY_ID -R playfish-org/playfish          # the Key ID
   gh secret set APPSTORE_ISSUER_ID -R playfish-org/playfish       # the Issuer ID
   gh secret set APPSTORE_KEY_P8 -R playfish-org/playfish < AuthKey_XXXXXXXXXX.p8
   ```

4. **The first build**: Actions → Apple TV → Run workflow, with the latest tag. It appears in
   TestFlight a few minutes later, for the team's own testers.
5. **A public link**: in TestFlight, fill in Test Information (what to test, a feedback email, and
   for Apple's review a way to try it: Playfish needs a server, so a demo account on one it can
   reach), make an external group (e.g. "Public"), add the build and submit it for review. Once
   approved, turn on the group's public link, then

   ```sh
   gh variable set TESTFLIGHT_GROUP -R playfish-org/playfish --body "Public"
   gh variable set TESTFLIGHT_URL -R playfish-org/playfish --body "https://testflight.apple.com/join/…"
   ```

From then on, each release goes to that group by itself (Apple reviews each new version for it,
usually within a day) and the release notes link to it. TestFlight builds expire after 90 days, so
a release at least that often keeps it installable.

### Building on a Mac instead

When GitHub has no Mac free (the job then fails with "not acquired by Runner"), build and upload
from a Mac with Xcode (a release, not a beta) and xcodegen:

```sh
mkdir -p -m 700 ~/.appstoreconnect
mv ~/Downloads/AuthKey_XXXXXXXXXX.p8 ~/.appstoreconnect/ && chmod 600 ~/.appstoreconnect/AuthKey_*.p8
printf 'APPSTORE_KEY_ID=%s\nAPPSTORE_ISSUER_ID=%s\n' XXXXXXXXXX <issuer id> > ~/.appstoreconnect/playfish.env
chmod 600 ~/.appstoreconnect/playfish.env

apps/playfish-tvos/testflight.sh v1.2.3
```

It builds that tag, uploads it and links the release to TestFlight, as the workflow does. (It
doesn't send the build to the external group: add it there in TestFlight.)
