# Playfish for Apple TV

A native tvOS app (SwiftUI and Apple's own player), since tvOS has no web view. It uses the same
API as Playfish's web app:

- sign in with your Blofish account, and pick a profile (with its PIN);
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
