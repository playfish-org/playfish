# Argus

One self-hosted app in place of Seerr, Prowlarr, Radarr, Sonarr, Newtarr and qBittorrent.

| Container | Port | Does |
|---|---|---|
| `argus` | 7979 | Web UI and API: requests, indexers, movies, TV, wanted/hunter, import, Plex refresh |
| `argus-torrent` | 6881 (peers); 9091 internal API | BitTorrent client (librqbit) with seeding limits |

Music (Lidarr) and books (Readarr) are planned for milestone 2; see [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Run on Unraid / Docker

```sh
docker compose up -d --build
```

Then open `http://<server>:7979`:

1. Create the admin account.
2. **Settings → General**: paste a TMDB API key (free at themoviedb.org → Settings → API),
   unless you built one in (see below).
3. **Settings → Torrent client**: press Test. The address is preset, and the API key is created by the
   torrent client on first start and picked up automatically (leave the key field empty).
4. **Settings → Media Management**: add root folders `/data/media/movies` (movies) and `/data/media/tv` (TV).
5. **Indexers → Add indexer**: pick sites from the built-in list (Prowlarr's site definitions, public
   sites for now), or add a Torznab feed such as an existing Prowlarr/Jackett endpoint.
6. Optional: **Settings → Plex** with your Plex URL and token, so libraries refresh after each import.

**Built-in TMDB key:** put `ARGUS_TMDB_API_KEY=<your key>` in `.env` before
`docker compose up --build` and the key is compiled into Argus (like Seerr ships its own),
so nobody has to enter one. A key entered in Settings still takes precedence. Keep `.env`
out of git; it already is.

**Volumes:** both containers mount the same share at `/data`. That is what makes imports
hardlinks (instant, no extra space, and seeding keeps working). If the downloads and the
library sit on different mounts, Argus falls back to copying.

## Develop

```sh
# Torrent daemon
ARGUS_TORRENT_DATA=./data/torrent ARGUS_TORRENT_DOWNLOAD_DIR=./data/downloads \
  cargo run -p argus-torrent

# Server (http://localhost:7979)
ARGUS_CONFIG=./data/server ARGUS_TORRENT_URL=http://localhost:9091 ARGUS_TORRENT_API_KEY_FILE=./data/torrent/api_key \
  cargo run -p argus-server

# UI with hot reload (proxies /api to :7979)
cd web && npm install && npm run dev

cargo test --workspace
```

`npm run build` in `web/` produces `web/dist`, which is embedded into the `argus-server` binary.

## Layout

```
crates/torrent-api     shared types and client for the daemon API
apps/argus-torrent  BitTorrent daemon
apps/argus-server   web app and API (SQLite, migrations in migrations/)
web/                   React + TypeScript UI
docs/API.md            HTTP API contract
```
