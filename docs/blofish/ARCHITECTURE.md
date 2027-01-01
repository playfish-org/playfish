# Blofish architecture

Blofish replaces a stack of separate containers (Seerr, Prowlarr, Radarr, Sonarr,
Lidarr, Readarr, Newtarr, qBittorrent) with two programs:

| Program | Role | Replaces |
|---|---|---|
| `playfish-torrent` (`crates/playfish-torrent`) | Headless BitTorrent daemon (librqbit) with a small REST API | qBittorrent |
| `blofish-server` (`crates/blofish-server`) | Web app + API: requests, indexers, movie/TV/music libraries, search, import, hunter, Plex | Seerr, Prowlarr, Radarr, Sonarr, Lidarr, Newtarr (Readarr later) |

Its pages are in `libfish/web/blofish`, shown by Playfish; Blofish runs inside Playfish (`apps/playfish-server/src/downloads.rs`), with no program or web page of its own.

```
 browser ──► blofish-server :7979 ──► TMDB (metadata)
                 │   │   └────────────► Torznab indexers (Jackett-style endpoints)
                 │   └────────────────► Plex (library refresh)
                 └─ REST + API key ──► playfish-torrent :9091 ──► BitTorrent swarm
                       shared /data volume (hardlinks need one filesystem)
```

## Contracts
- `crates/torrent-api`: the daemon API types and the Rust client used by the server.
- `libfish/` (a submodule, shared with Playfish): the library's data model as the API serves it
  (`libfish-model`, which also writes the web app's TypeScript types), the picture cache
  (`libfish-images`) and the shared web pieces (`@libfish/web`).
- `docs/blofish/API.md`: the server HTTP API the UI uses.

## Server modules (`crates/blofish-server/src`)
| Module | Does |
|---|---|
| `db` | SQLite (sqlx), migrations in `migrations/` |
| `auth` | Local users, argon2 hashes, session cookie, admin/user roles |
| `tmdb` | Movie/TV search, details, seasons/episodes |
| `musicbrainz` | Artist search, albums (official album/EP release groups), track lists (one official release per album: the most common track count, digital/CD first), Cover Art Archive covers, Wikipedia bios via Wikidata. One request a second, retried while MusicBrainz is busy |
| `music` | Artists, albums and tracks; adding an artist (which albums to monitor), nightly refresh (`refresh_artists`), track lists fetched lazily; album status and wanted albums |
| `listenbrainz` | Discover → Music: the most played albums (week/month/year/all time) and new releases by this month's most played artists, from ListenBrainz (no key; MusicBrainz ids), kept an hour |
| `music_scan` | The library scan for music roots: forgets gone track files, attaches new ones (album folder → album by release-group tag, album tag or folder name), adds unknown artists ("Artist/Album" or "Artist - Album" folders) by the files' MusicBrainz artist tag or by name, telling same-named artists apart by their albums. A per-scan MusicBrainz budget; what's left waits for the next scan |
| `music_requests` | Music requests: an artist's studio albums or chosen albums; approval adds/monitors the artist (routed by genre) and searches; "available" once those albums are complete. The artist pages users browse before asking |
| `music_release`, `music_import` | Music release names (audio quality, "Artist - Album" matching, discographies rejected); importing an album: files matched to tracks by tags (lofty), then names, then order; named by the music formats, cover image copied |
| `quality`, `parser` | Quality ladders (video, and audio from rank 100: a profile holds one kind); release-title parsing (quality, season/episode, year) |
| `indexers` | Torznab client, per-indexer back-off on failure |
| `cardigann` | Built-in indexers: runs Prowlarr's Cardigann YAML site definitions (templates, filters, HTML/JSON/XML extraction, category mapping); catalog downloaded daily from Prowlarr's definition server into `/config/definitions` (own definitions go in `/config/definitions/custom`) |
| `decision` | Accept/reject releases against a quality profile and the blocklist, and rank them |
| `search` | Searches for movies, episodes and season packs, then grabs the best release |
| `downloads` | Polls the daemon, detects completion and failure, triggers import |
| `scan` | Library scan: on a timer (network shares send no change events), at start-up and when a root folder is added, matches the root folders against the database: forgets deleted files, attaches files found in library folders, adds unknown folders (TMDB match by "Title (Year)" or a `{tmdb-123}` tag). Removes entries it added itself (`source = scan`) once their folder and files are gone, unless they are requested, downloading, or someone has changed or searched for them since. Skips a root that is unreadable or empty, so an unmounted share never empties the library |
| `import` | Hardlinks, copies or moves video files into the library, named by `naming` |
| `libraries` | Libraries (named root folders of one kind, like Plex), their routing rules on TMDB facts (genres, original language, keywords, age rating), and the `library_facts` task that looks those facts up for existing titles |
| `sorting` | Moves titles between libraries (folder into the other library's root) and suggests moves for titles in a default library that another library's rules claim |
| anime | Series in an anime library get absolute episode numbers (counted across regular seasons on refresh). Release names like "[Group] Show - 1071" are mapped to season/episode by them in search, RSS, import and the library scan; searches also try "Show 1071"; `{absolute}` names files |
| `naming` | Radarr/Sonarr-style folder and file name formats (`{Movie Title} ({Release Year}) {Quality Full}`), colon and illegal-character handling, multi-episode styles |
| `rename` | Previews and applies renames of existing folders and files to the naming formats (with sidecar subtitles/.nfo/.lrc; music album folders move whole, cover included); shares a lock with `scan` so a scan never sees files mid-rename |
| `duplicates` | Lists the extra copies the scan found of titles already in the library (with the kept copy and which is better) and deletes the chosen ones, only after checking the library uses nothing in them; for a movie, can keep the extra copy instead (moved in before the old file is deleted) |
| `rss` | Periodic RSS sync matched against wanted items |
| `hunter` | Newtarr-style: periodic, rate-limited searches for missing items and cutoff upgrades |
| `requests` | Seerr-style requests with approval |
| `plex` | Library section refresh after import |
| `scheduler` | Background tasks with status |

## Paths / volumes (Unraid)
Mount the same host share at `/data` in both containers, e.g.
`/mnt/user/data:/data`, with `/data/torrents` (daemon download dir) and
`/data/media/movies`, `/data/media/tv` (root folders). That avoids remote path mapping.
Finished downloads are copied into the library under their new names (import mode Copy, the
default) and keep seeding from `/data/torrents`. The copy is written to a hidden
`.<name>.blofish-partial` file and renamed into place, so Plex never sees half a file. Hardlink
(saves the space, same filesystem needed) and Move (stops seeding) are the other modes.
The `seeding` task (every 5 minutes) removes an imported download's torrent and deletes its files once
it reaches a limit from Settings → Torrent client → Seeding (ratio, hours seeded, GB uploaded). It
only touches torrents Blofish grabbed and imported, never files inside a root folder.

## Roadmap
1. **M1 (done):** torrent daemon, Torznab indexers, movies and TV, requests, hunter, Plex refresh.
2. **M2 (now):** music (MusicBrainz): artists, albums, search, import, library scan, renaming, requests (done). Then books (OpenLibrary/Hardcover), built-in indexers for sites that need a login, FlareSolverr (Cloudflare), notifications. (Plex sign-in was dropped: people sign in to Playfish.)

Built-in indexers for public sites shipped early (M1.5).
