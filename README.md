# Playfish

A self-hosted player for your films, series, music, audiobooks and live TV, from
[playfish.org](https://playfish.org). Watch in the browser, on Android TV and Google TV, or on
Apple TV. Playfish plays your media folders, and can also find, download and organise new titles
for you: one install does it all.

![Playfish's Home on a TV](docs/screenshots/playfish-home.jpg)

| | |
|---|---|
| ![Discover: find titles and request them](docs/screenshots/playfish-discover.jpg) | ![A series](docs/screenshots/playfish-series.jpg) |
| **Discover:** find titles and request them | **Series:** seasons, episodes, cast and what's next |
| ![Live TV's guide](docs/screenshots/playfish-livetv.jpg) | ![A library](docs/screenshots/playfish-movies.jpg) |
| **Live TV:** free channels with a guide, reminders and recordings | **Libraries:** laid out for a TV, driven with the remote |

## What it does

- **Plays everything.** A file plays as it is when the device can; otherwise Playfish converts it
  as it plays, on an NVIDIA, Intel or AMD GPU, or on the CPU.
- **Made for watching.** Subtitles, chapters, preview thumbnails, Skip intro and Skip credits, the
  next episode by itself, and it remembers where you were.
- **Live TV.** Free channels from Pluto TV, Tubi and Plex, with a guide, reminders and recordings.
- **Finds and downloads.** People browse what's trending and ask for titles; Playfish searches
  indexers, downloads with its own torrent client and files them in your folders, upgrading
  what could be better. (Optional: setup asks.)
- **For the whole household.** Profiles with PINs, age limits and chosen libraries; watchlists,
  playlists and ratings; Continue watching and Next up; a Home each profile arranges.
- **On the TV.** The Android TV app puts Continue watching on the TV's home screen, takes voice
  search and updates itself. There's an Apple TV app too. In a browser, it installs as an app.

## Install

**On Unraid:** install Playfish from Apps (Community Applications), or use the template in
[playfish-org/unraid-templates](https://github.com/playfish-org/unraid-templates).

**With Docker:**

```sh
docker run -d --name playfish -p 7980:7980 -p 6881:6881 -p 6881:6881/udp \
  -v /path/to/playfish-config:/config -v /path/to/media:/data \
  ghcr.io/playfish-org/playfish-server:latest
```

Images are for x86 and ARM (`:latest`, or a version from the
[releases](https://github.com/playfish-org/playfish/releases)). For a GPU, add
`--device /dev/dri` (Intel, AMD) or see `docker-compose.gpu-nvidia.yml`. `docker-compose.yml`
has the same, with optional containers for network shares and FlareSolverr.

Then open `http://<server>:7980`. Setup asks one question: should Playfish also find and download
new titles?

- **Just play my media:** pick the folders under `/data`. Playfish scans them itself: a folder (or
  a video) per film, a folder per series with episodes named `S01E02`, a folder per artist or
  album. Add a free TMDB key (themoviedb.org) for posters, descriptions and age ratings. The
  media can be read-only (`/data:ro`) and port 6881 left out.
- **Find and download titles too:** pick the folders too. Playfish then also has **Discover**
  and **Requests**, switched on per person, and Admin's **Downloads**: approvals, what's wanted,
  activity, indexers and settings. It downloads to `/data/torrents` with its own torrent client
  (port 6881) and files titles in your folders; keep both on the same share so imports can
  hardlink.

Then make the first admin account, and everyone else under Users.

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

`PLAYFISH_TMDB_API_KEY` in `.env` builds a TMDB key into the image. For a GPU, add
`docker-compose.gpu-nvidia.yml` or `docker-compose.gpu-intel.yml` (see the notes in each); for
network shares or FlareSolverr, the profiles in `docker-compose.yml`.

To try downloading without Docker: `PLAYFISH_DOWNLOADS=builtin` turns it on without setup, and
`BLOFISH_TORRENT_DOWNLOAD_DIR` says where downloads go (default `/data/torrents`).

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

GitHub Actions (`.github/workflows/release.yml`) builds the images for x86 and ARM, publishes them as
`ghcr.io/playfish-org/playfish-server:1.2.3` and `playfish-mount:1.2.3` (and `:latest`), and makes
the release for the tag. The TMDB key built in comes from the repository's secret
`PLAYFISH_TMDB_API_KEY`.
The same run builds the Apple TV app and uploads it to TestFlight (once its Apple setup is done:
[apps/playfish-tvos](apps/playfish-tvos/README.md)). The Android TV app has its own releases
(`playfish-tv-…`, see its README).

### Layout

```
apps/playfish-server     the server: web app, API, streaming and video conversion, live TV, and
                         its own library (src/local: libraries of media folders, and their scan);
                         downloading built in (src/downloads.rs) runs the two below inside it
crates/blofish-server    downloading: requests, indexers, searching, importing and renaming
                         (what was Blofish; docs/blofish)
crates/playfish-torrent   the torrent client (librqbit), and crates/torrent-api, its API
apps/playfish-mount       the optional network-share container (image playfish-mount)
blofish-web              downloading's own small web page (not used when built in)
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
