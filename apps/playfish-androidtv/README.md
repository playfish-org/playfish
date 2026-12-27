# Playfish for Android TV / Google TV

![Playfish on a TV: Home, with the focused title in the banner](../../docs/screenshots/playfish-home.jpg)

Playfish's web app, full screen, in its TV layout, driven with the remote. Arrows move between
things, OK picks, Back goes back (and closes the app at Home), and play/pause, fast-forward and
rewind work in the player. The screen stays on while a video plays.

The first time it opens, it asks for Playfish's address on your network, the one you'd type in a
browser (for example `192.168.1.10:7980`). You can change it later in Preferences → This device.

The app is libfish's TV shell ([libfish/android/tvshell](../../libfish/android/tvshell)), the same
one Blofish's Android TV app is made from, plus what only Playfish has: Continue watching on the
TV's home screen and voice search. The remote's navigation is libfish's too (`libfish/web/lib/remote.ts`).

## Build

Needs JDK 17 and the Android SDK (platform 34, build-tools 34), and the libfish submodule checked
out (`git submodule update --init`).

```sh
cd apps/playfish-androidtv
echo "sdk.dir=/path/to/android/sdk" > local.properties
JAVA_HOME=/path/to/jdk17 ./gradlew assembleRelease
# → app/build/outputs/apk/release/app-release.apk
```

Without a `keystore.properties`, the release APK is signed with the debug key. To sign it with your
own key, make one outside the repo and point `keystore.properties` at it. Keep the same key: Android
only installs an update signed with the same key as the version already installed.

```properties
storeFile=/Users/you/.android/playfish-release.jks
storePassword=…
keyAlias=playfish
keyPassword=…
```

## Install on the TV

1. On the TV, turn on developer options: Settings → System → About, then press OK on
   "Android TV OS build" seven times.
2. Settings → System → Developer options: turn on **USB debugging** (on Google TV, also
   **Network debugging** / wireless debugging).
3. Find the TV's address under Settings → Network, then from your computer:

   ```sh
   adb connect <tv-address>:5555
   adb install -r app/build/outputs/apk/release/app-release.apk
   ```

   Accept the "Allow debugging?" prompt on the TV the first time.

Playfish then appears among the TV's apps (look under "Your apps" and move it to the top row).

Instead of using adb, you can copy the APK to the TV with an app such as "Send files to TV" and open
it with a file manager. You'll need to allow installing unknown apps for that file manager.

## Try it in the emulator

```sh
sdkmanager "system-images;android-34;google-tv;arm64-v8a" emulator
avdmanager create avd -n playfish-gtv -k "system-images;android-34;google-tv;arm64-v8a" -d tv_1080p
emulator -avd playfish-gtv
adb install -r app/build/outputs/apk/debug/app-debug.apk
```

Inside the emulator, the computer running Playfish is at `10.0.2.2`, so the address is
`10.0.2.2:7980`.

## Updates

The app updates itself from the releases of its public GitHub repository (`playfishUpdateRepo`
in `gradle.properties`, "owner/name"; empty, it doesn't look): a release tagged
`playfish-tv-<version>` with an `.apk` attached, newer than itself. Playfish looks when it starts
and when it comes back to the front (at most every half hour, never over a video), while it loads
as usual, and asks: **Update** downloads it and hands it to Android's installer; **No thanks**
isn't asked about that version at start-up again (a newer one asks). **About Playfish** (in
Preferences, and the profile menu) shows the versions and offers an update whenever there is one.
(The looking is the web app's; the app before 0.4.0 looked once a day itself.)

The first update asks for Playfish to be allowed to install apps (Android's "Install unknown
apps"), once. Android installs an update only if it's signed with the same key as the installed
app, and Playfish checks the download is itself at a higher version first.

To publish one: raise `playfishVersion` in `app/build.gradle.kts`, commit, then

```sh
gh auth login            # once
./release.sh "What's new, shown on the TV"
```
