# Blofish and Playfish

Two self-hosted apps for a home media library, from [playfish.org](https://playfish.org):

- **Blofish** finds, downloads and organises films, series, music and books. It's one app in
  place of Seerr, Prowlarr, Radarr, Sonarr, Lidarr, Newtarr and qBittorrent.
- **Playfish** plays that library: in a browser, on Android TV and Google TV, and on Apple TV.

Both run as Docker containers (built for Unraid, fine anywhere Docker runs) and are written in
Rust, with React web apps.

## Blofish

![Blofish's Movies library](docs/screenshots/blofish-movies.png)

| Discover | Activity |
|---|---|
| ![Discover: trending films and series to request](docs/screenshots/blofish-discover.png) | ![Activity: searches and downloads in progress](docs/screenshots/blofish-activity.png) |

- **Requests:** people browse what's trending (TMDB, and ListenBrainz for music) and ask for
  titles; an admin approves them, or trusted users' requests go straight through.
- **Indexers:** built-in search for public sites (Prowlarr's site definitions, with FlareSolverr
  for Cloudflare checks), and any Torznab feed.
- **Libraries:** films, series (including anime numbering), music (MusicBrainz) and audiobooks and
  ebooks, as libraries with folders and rules, like Plex.
- **Getting things:** searches, RSS, and a slow "hunter" for what's missing or could be better,
  all judged against quality profiles; its own BitTorrent client with seeding limits.
- **Tidy files:** imports and renames to your naming formats, finds duplicates, scans the
  folders, and tells Plex and Audiobookshelf when something new arrives.
- **Network shares:** mounts NFS and SMB shares itself.

## Playfish

![Playfish's Home on a TV](docs/screenshots/playfish-home.jpg)

![A library in Playfish's TV layout](docs/screenshots/playfish-movies.jpg)

- **Plays everything:** a file plays as it is when the device can, else Playfish repackages or
  converts it as it plays (NVIDIA, Intel or AMD GPUs, or the CPU).
- **Watching:** subtitles, chapters, preview thumbnails on the timeline, Skip intro and Skip
  credits, the next episode by itself, and it remembers where you were.
- **People:** profiles with PINs, age limits and allowed libraries; watchlists, playlists and
  ratings; Continue watching and Next up; a Home each profile arranges.
- **On a TV:** a layout for across the room, driven with the remote. The Android TV app puts
  Continue watching on the TV's home screen, takes voice search, and updates itself. There's an
  Apple TV app too.
- **Installable** as an app from the browser.

Playfish reads the library from Blofish (with an API key) and keeps its own data: who watched
what, profiles and settings.

## Run it

```sh
docker compose up -d --build
```

| Container | Port | Does |
|---|---|---|
| `blofish` | 7979 | Blofish's web app and API |
| `blofish-torrent` | 6881 | The BitTorrent client (its API is only for Blofish) |
| `playfish` | 7980 | Playfish's web app, API and video conversion |
| `blofish-mount` | none | Mounts the network shares from Blofish's Settings → Storage |
| `blofish-flaresolverr` | none | Gets past Cloudflare checks for indexers that need it |

**Blofish** at `http://<server>:7979`:

1. Create the admin account.
2. **Settings → General**: paste a TMDB API key (free at themoviedb.org → Settings → API), unless
   one is built in (below).
3. **Settings → Torrent client**: press Test. The address is preset and the key is picked up by
   itself.
4. **Settings → Libraries**: add libraries and their folders, for example `/data/media/movies`.
5. **Indexers → Add indexer**: pick sites from the built-in list, or add a Torznab feed.
6. Optional: **Settings → Media servers** with Plex's address and token, so Plex refreshes after
   each import.

**Playfish** at `http://<server>:7980`: in Blofish, make a key under Settings → Users → API keys,
then give Playfish Blofish's address, the key and a Blofish admin account. To convert video on a
GPU, start it with `docker-compose.gpu-nvidia.yml` or `docker-compose.gpu-intel.yml` as well.
The TV apps are in [apps/playfish-androidtv](apps/playfish-androidtv/README.md) and
[apps/playfish-tvos](apps/playfish-tvos/README.md).

**Volumes:** Blofish and the torrent client mount the same share at `/data`, so imports can
hardlink (instant, no extra space, and seeding carries on). Playfish mounts it read-only.

**Built-in TMDB key:** put `BLOFISH_TMDB_API_KEY=<your key>` in `.env` before
`docker compose up --build` and it's compiled into Blofish, so nobody has to enter one. A key
entered in Settings still wins. Keep `.env` out of git (it is).

## Develop

```sh
# The torrent client
BLOFISH_TORRENT_DATA=./data/torrent BLOFISH_TORRENT_DOWNLOAD_DIR=./data/downloads \
  cargo run -p blofish-torrent

# Blofish (http://localhost:7979)
BLOFISH_CONFIG=./data/server BLOFISH_TORRENT_URL=http://localhost:9091 \
  BLOFISH_TORRENT_API_KEY_FILE=./data/torrent/api_key cargo run -p blofish-server

# Playfish (http://localhost:7980)
PLAYFISH_CONFIG=./data/playfish PLAYFISH_BLOFISH_URL=http://localhost:7979 cargo run -p playfish-server

# The web apps with hot reload
cd web && npm install
npm run dev            # Blofish (proxies /api to :7979); npm run dev:mock runs it on sample data
npm run dev:playfish   # Playfish (proxies /api to :7980)

# Tests
cargo test --workspace
cd web && npm run test:playfish   # Playfish with a TV remote, in a browser
```

`npm run build` and `npm run build:playfish` make the web apps that are built into each server.
`cargo fmt --all` formats the Rust code (`rustfmt.toml`).

## Layout

```
apps/blofish-server     Blofish: web app and API (SQLite; migrations in migrations/)
apps/blofish-torrent    the BitTorrent client (librqbit)
apps/blofish-mount      mounts NFS and SMB shares for Blofish
apps/playfish-server    Playfish: web app, API, streaming and video conversion
apps/playfish-androidtv the Android TV and Google TV app
apps/playfish-tvos      the Apple TV app
crates/                 shared Rust code: the library's data model, Blofish's API client,
                        the picture cache and the torrent client's API
web/src                 Blofish's web app (React + TypeScript)
web/playfish            Playfish's web app
docs/                   architecture, Blofish's HTTP API, screenshots
```

More in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) and [docs/API.md](docs/API.md).

## Licence

Copyright (c) 2026 Michael Mattsson. All rights reserved: the source is published to be read,
not reused. See [LICENSE](LICENSE).
