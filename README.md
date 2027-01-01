# Playfish

A self-hosted player for your films, series, music, audiobooks and live TV, from
[playfish.org](https://playfish.org). Watch in the browser, on Android TV and Google TV, or on
Apple TV. Playfish plays your own media folders, or the library [Blofish](https://playfish.org)
finds, downloads and organises.

![Playfish's Home on a TV](docs/screenshots/playfish-home.jpg)

| | |
|---|---|
| ![Discover: find titles and request them](docs/screenshots/playfish-discover.jpg) | ![A series](docs/screenshots/playfish-series.jpg) |
| **Discover:** find titles and request them (with Blofish) | **Series:** seasons, episodes, cast and what's next |
| ![Live TV's guide](docs/screenshots/playfish-livetv.jpg) | ![A library](docs/screenshots/playfish-movies.jpg) |
| **Live TV:** free channels with a guide, reminders and recordings | **Libraries:** laid out for a TV, driven with the remote |

## What it does

- **Plays everything.** A file plays as it is when the device can; otherwise Playfish converts it
  as it plays, on an NVIDIA, Intel or AMD GPU, or on the CPU.
- **Made for watching.** Subtitles, chapters, preview thumbnails, Skip intro and Skip credits, the
  next episode by itself, and it remembers where you were.
- **Live TV.** Free channels from Pluto TV, Tubi and Plex, with a guide, reminders and recordings.
- **For the whole household.** Profiles with PINs, age limits and chosen libraries; watchlists,
  playlists and ratings; Continue watching and Next up; a Home each profile arranges.
- **On the TV.** The Android TV app puts Continue watching on the TV's home screen, takes voice
  search and updates itself. There's an Apple TV app too. In a browser, it installs as an app.

## Install

**On Unraid:** install Playfish from Apps (Community Applications), or use the template in
[playfish-org/unraid-templates](https://github.com/playfish-org/unraid-templates).

**With Docker:**

```sh
docker run -d --name playfish -p 7980:7980 \
  -v /path/to/playfish-config:/config -v /path/to/media:/data:ro \
  ghcr.io/playfish-org/playfish-server:latest
```

Images are for x86 and ARM (`:latest`, or a version from the
[releases](https://github.com/playfish-org/playfish/releases)). For a GPU, add
`--device /dev/dri` (Intel, AMD) or see `docker-compose.gpu-nvidia.yml`.

Then open `http://<server>:7980` and choose where the library comes from.

- **My media folders:** pick the folders under `/data`. Playfish scans them itself: a folder (or a
  video) per film, a folder per series with episodes named `S01E02`, a folder per artist or
  album. Add a free TMDB key (themoviedb.org) for posters, descriptions and age ratings.
- **Blofish:** give Blofish's address and a service key made in Blofish (Settings → Users → API
  keys), and mount the same media share at `/data`. Playfish then also has **Discover** and
  **Requests**, switched on per person, and Blofish's admin pages under Admin.

Either way, Playfish keeps its own accounts, profiles, settings and who watched what. Make the
first admin account at setup, and everyone else under Users.

**The TV apps:** [Android TV and Google TV](apps/playfish-androidtv/README.md),
[Apple TV](apps/playfish-tvos/README.md).

## For developers

<details>
<summary>Build, run, test, deploy and release</summary>

### Build and run

```sh
git clone --recursive <this repository>
cd playfish
echo "PLAYFISH_DATA=/path/to/media" > .env
docker compose up -d --build
```

`PLAYFISH_BLOFISH_URL` in `.env` fills in Blofish's address at setup. For a GPU, add
`docker-compose.gpu-nvidia.yml` or `docker-compose.gpu-intel.yml` (see the notes in each).

### Develop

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

### Deploy to Unraid

```sh
echo root@<server> > deploy/unraid/host   # once (git-ignored)
deploy/unraid/deploy.sh
```

It runs the browser tests (`--skip-tests` skips them), sends this working tree to the server,
builds the image there and recreates the container from its Unraid template. See
[libfish/deploy/unraid](libfish/deploy/unraid/README.md).

### Release

Set the version in `Cargo.toml` (`[workspace.package]`), commit and push, then tag it:

```sh
git tag v1.2.3 && git push origin v1.2.3
```

GitHub Actions (`.github/workflows/release.yml`) builds the image for x86 and ARM, publishes it as
`ghcr.io/playfish-org/playfish-server:1.2.3` and `:latest`, and makes the release for the tag.
The same run builds the Apple TV app and uploads it to TestFlight (once its Apple setup is done:
[apps/playfish-tvos](apps/playfish-tvos/README.md)). The Android TV app has its own releases
(`playfish-tv-…`, see its README).

### Layout

```
apps/playfish-server     the server: web app, API, streaming and video conversion, live TV, and
                         its own library (src/local: libraries of media folders, and their scan)
apps/playfish-androidtv  the Android TV and Google TV app
apps/playfish-tvos       the Apple TV app
web/src                  the web app (React + TypeScript)
web/tests                browser tests with a TV remote
deploy/unraid            deploying to an Unraid server
libfish/                 submodule: the code shared with Blofish (data model, the library scan's
                         names, TMDB and music tags, Blofish's API client, picture cache, shared
                         web pieces)
```

</details>

## Licence

Copyright (c) 2026 Michael Mattsson. All rights reserved: the source is published to be read,
not reused. See [LICENSE](LICENSE).
