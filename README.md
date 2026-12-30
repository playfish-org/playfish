# Playfish

A self-hosted player for your media library, from [playfish.org](https://playfish.org): films,
series and music, in the browser, on Android TV and Google TV, and on Apple TV. Playfish plays
your media folders on its own, or the library that [Blofish](https://playfish.org) finds,
downloads and organises.

![Playfish's Home on a TV](docs/screenshots/playfish-home.jpg)

![A library in Playfish's TV layout](docs/screenshots/playfish-movies.jpg)

- **Plays everything:** a file plays as it is when the device can, else Playfish repackages or
  converts it as it plays (NVIDIA, Intel or AMD GPUs, or the CPU).
- **Watching:** subtitles, chapters, preview thumbnails on the timeline, Skip intro and Skip
  credits, the next episode by itself, and it remembers where you were.
- **People:** profiles with PINs, age limits and allowed libraries; libraries kept to the people
  chosen, or off the Home screen; watchlists, playlists and ratings; Continue watching and Next
  up; a Home each profile arranges.
- **On a TV:** a layout for across the room, driven with the remote. The Android TV app puts
  Continue watching on the TV's home screen, takes voice search, and updates itself. There's an
  Apple TV app too.
- **Installable** as an app from the browser.

Its library comes from one of two places, chosen at setup:

- **Your media folders.** Playfish scans them itself: a folder (or a video) per movie, a folder
  per series with episodes named `S01E02`, a folder per artist or album. With a TMDB key (free,
  from themoviedb.org) movies and series get posters, descriptions and age ratings; without one
  they go by their names, with a frame from the video as their picture. Music goes by its tags
  and folders. Libraries, their folders and scans are under Admin → Libraries.
- **Blofish**, read with an API key. Blofish finds, downloads and sorts the library; Playfish
  plays it. With a service key, Playfish also has **Discover** (Blofish's: find titles and
  request them) and **Requests** (requests on their way, then Play), switched on per person under
  Users, leaving out what each person's limits don't allow. Admins also get Blofish's own admin
  pages under Admin's **Blofish** heading: approvals, the library, activity and torrents, indexers,
  Blofish's settings and its services, so Blofish's own web app is rarely needed.

Either way, Playfish keeps its own data: accounts, who watched what, profiles and settings.

## Run it

```sh
git clone --recursive <this repository>
cd playfish
echo "PLAYFISH_DATA=/path/to/media" > .env
docker compose up -d --build
```

Then open `http://<server>:7980`, choose **My media folders**, pick the folders (under `/data`,
where the media is mounted, read-only) and make Playfish's first admin account. You add everyone
else in Playfish, under Users.

**With Blofish:** choose **Blofish** instead, and give Blofish's address
(`PLAYFISH_BLOFISH_URL` in `.env` fills it in) and a service key made in Blofish under Settings →
Users → API keys. Mount the same media share at `/data` as Blofish does. A service key lets Playfish
act in Blofish for the people signed in to Playfish (each account is tied to the Blofish user of the
same name, or a new one); a read key only plays the library. The key can be changed later under
Admin → Libraries.

**Released images:** instead of building, use `ghcr.io/playfish-org/playfish-server` from the
[releases](https://github.com/playfish-org/playfish/releases), for x86 and ARM (`:latest` or a
version).

To convert video on a GPU, start it with `docker-compose.gpu-nvidia.yml` or
`docker-compose.gpu-intel.yml` as well (see the notes in each).

The TV apps: [apps/playfish-androidtv](apps/playfish-androidtv/README.md) (Android TV, Google TV)
and [apps/playfish-tvos](apps/playfish-tvos/README.md) (Apple TV).

## Deploy to Unraid

```sh
echo root@<server> > deploy/unraid/host   # once (git-ignored)
deploy/unraid/deploy.sh
```

It runs the browser tests (`--skip-tests` skips them), sends this working tree to the server,
builds the image there and recreates the container from its Unraid template. See
[libfish/deploy/unraid](libfish/deploy/unraid/README.md).

## Release

Set the version in `Cargo.toml` (`[workspace.package]`), commit and push, then tag it:

```sh
git tag v1.2.3 && git push origin v1.2.3
```

GitHub Actions (`.github/workflows/release.yml`) builds the image for x86 and ARM, publishes it as
`ghcr.io/playfish-org/playfish-server:1.2.3` and `:latest`, and makes the release for the tag.
The same run builds the Apple TV app and uploads it to TestFlight, and the release links to it
(once its Apple setup is done: [apps/playfish-tvos](apps/playfish-tvos/README.md)). The Android TV app
has its own releases (`playfish-tv-…`, see its README).

## Develop

```sh
git submodule update --init        # libfish/, the code shared with Blofish

# The server (http://localhost:7980)
PLAYFISH_CONFIG=./data PLAYFISH_BLOFISH_URL=http://localhost:7979 cargo run -p playfish-server

# The web app with hot reload (proxies /api to :7980)
cd web && npm install && npm run dev

# Tests
cargo test --workspace
cd web && npm test                 # Playfish with a TV remote, in a browser (Playwright)
```

`npm run build` makes the web app built into the server (`web/dist`). `cargo fmt --all` formats
the Rust code.

## Layout

```
apps/playfish-server     the server: web app, API, streaming and video conversion, and its own
                         library (src/local: libraries of media folders, and their scan)
apps/playfish-androidtv  the Android TV and Google TV app
apps/playfish-tvos       the Apple TV app
web/src                  the web app (React + TypeScript)
web/tests                browser tests with a TV remote
deploy/unraid            deploying to an Unraid server
libfish/                 submodule: the code shared with Blofish (data model, the library scan's
                         names, TMDB and music tags, Blofish's API client, picture cache, shared
                         web pieces)
```

## Licence

Copyright (c) 2026 Michael Mattsson. All rights reserved: the source is published to be read,
not reused. See [LICENSE](LICENSE).
