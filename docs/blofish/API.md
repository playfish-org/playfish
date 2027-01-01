# blofish-server HTTP API (v1 contract)

Base path `/api`. JSON in, JSON out. Auth is a session cookie (`blofish_session`, HttpOnly)
set by `/api/auth/login` or `/api/auth/setup`; the frontend uses `fetch(..., {credentials: "include"})`.
Errors: non-2xx status with body `{ "error": string }`. 401 = not logged in, 403 = not admin.
Timestamps are ISO-8601 strings (UTC). IDs are integers.

Other apps (Playfish) use an **API key** instead: `X-Api-Key: <key>` or `Authorization: Bearer <key>`.
A read key acts as the admin who made it, but only for reading the library; a service key also acts
for a person the app names (see "API keys and sync").

Roles: `admin` can do everything; `user` can only use Discover and their own Requests
(endpoints marked **[user]**). Everything else is admin-only.

## Types (TypeScript)

```ts
type Role = "admin" | "user";
interface User { id: number; username: string; role: Role; created_at: string }

type MediaType = "movie" | "tv";

interface Settings {
  tmdb_api_key: string;              // TMDB v3 API key (or v4 read token); empty = use the built-in key
  readonly tmdb_built_in_key?: boolean; // read-only, returned by GET/PUT: this build has a TMDB key compiled in
  torrent_url: string;               // e.g. "http://playfish-torrent:9091"
  torrent_api_key: string;           // "" = use the key playfish-torrent created (read from its config folder)
  plex_url: string;                  // "" = disabled
  plex_token: string;
  playfish_url: string;    // where people open Playfish ("" = not set): Blofish's own page links there
  flaresolverr_url: string;          // FlareSolverr for sites behind Cloudflare/DDoS-Guard bot checks; "" = off
  region: string;                    // ISO 3166-1 country for age ratings, release dates and streaming, e.g. "US"
  library_scan_interval_minutes: number; // scan root folders for files added/removed outside Blofish; 0 = never (default 30)
  library_scan_add_new: boolean;     // add unknown folders to the library, matched on TMDB by name (default true)
  import_mode: "hardlink" | "copy" | "move"; // default "copy"
  rss_interval_minutes: number;      // 0 = disabled
  hunter_enabled: boolean;
  hunter_interval_minutes: number;
  hunter_missing_per_run: number;
  hunter_upgrades_per_run: number;
  hunter_max_searches_per_hour: number;
  auto_approve_admin_requests: boolean;
  min_seeders: number;
  download_folder: string;   // where the torrent client saves downloads (a folder per category inside); "" = its default (/data/torrents)
  seed_ratio_limit: number | null;      // default 2 / 168 h / null. Imported downloads: remove the torrent and delete its files
  seed_time_limit_hours: number | null; // when any limit is reached (the library copy stays);
  seed_upload_limit_gb: number | null;  // null = no limit
  // Naming: Radarr/Sonarr-style formats for new folders and imported files (existing files keep their names).
  rename_movies: boolean;            // false = keep the release's file name (default true)
  rename_episodes: boolean;          // (default true)
  replace_illegal_characters: boolean; // / → +, ? → !, * → -; false = remove them (default true)
  colon_replacement: "delete" | "dash" | "space_dash" | "space_dash_space" | "smart"; // smart: "A: B" → "A - B" (default)
  movie_folder_format: string;       // default "{Movie Title} ({Release Year})"
  movie_file_format: string;         // default "{Movie Title} ({Release Year}) {Quality Full}"; needs a movie title token
  series_folder_format: string;      // default "{Series Title} ({Series Year})"
  season_folder_format: string;      // default "Season {season:00}"; season 0 is always "Specials"
  episode_file_format: string;       // default "{Series Title} - S{season:00}E{episode:00} - {Episode Title} {Quality Full}"; needs {season} and {episode}
  anime_episode_file_format: string; // series in an anime library; default "{Series Title} - S{season:00}E{episode:00} - {absolute:000} - {Episode Title} {Quality Full}"
  multi_episode_style: "extend" | "duplicate" | "repeat" | "scene" | "range" | "prefixed_range"; // S01E01-02-03 · S01E01.S01E02 · S01E01E02 · S01E01-E02 · S01E01-03 · S01E01-E03
}
// Tokens (case-insensitive; "{Movie.Title}" / "{Movie_Title}" also joins the words with . or _; "{season:00}" pads):
//   movies:   {Movie Title} {Movie CleanTitle} {Movie TitleThe} {Release Year} {Quality Full} {Quality Title} {ImdbId} {TmdbId}
//   series:   {Series Title} {Series CleanTitle} {Series TitleThe} {Series Year} {ImdbId} {TvdbId} {TmdbId}
//   episodes: {season} {episode} {absolute} {Episode Title} {Episode CleanTitle} {Air-Date} {Air Date} {Quality Full} {Quality Title}
// Brackets left empty by a missing value are dropped. Quality tokens aren't allowed in folder formats.

export interface NamingExamples {
  movie_folder: string; movie_file: string; series_folder: string; season_folder: string;
  single_episode: string; multi_episode: string;
  errors: string[];                  // what's wrong with the formats; PUT /api/settings refuses the first with 400
}

interface TestResult { ok: boolean; message: string }

interface RootFolder { id: number; path: string; media_type: MediaType; free_space: number | null }

interface Quality { id: string; name: string; resolution: number; source: string; rank: number }
// id examples: "webdl-1080p", "bluray-2160p", "remux-1080p", "hdtv-720p", "unknown"

interface QualityProfile {
  id: number; name: string;
  qualities: string[];        // allowed Quality ids
  cutoff: string;             // Quality id; upgrades stop once reached
  upgrade_allowed: boolean;
}

interface Indexer {
  id: number; name: string;
  kind: "torznab" | "definition"; // Torznab feed, or a built-in site definition (Cardigann YAML)
  definition: string | null;  // kind "definition": catalog id, e.g. "1337x"
  url: string;                // torznab: endpoint, e.g. "http://jackett:9117/api/v2.0/indexers/x/results/torznab/"
                              // definition: the site address to use, one of CatalogEntry.links
  api_key: string;            // torznab only
  settings: Record<string, string | boolean | string[]>; // definition only: values for CatalogEntry.settings, by name
  categories: number[];       // Torznab cats, e.g. [2000, 5000]; empty = movies and TV
  enabled: boolean;
  priority: number;           // lower = preferred on ties
  // read-only status
  last_error: string | null;
  disabled_until: string | null;
  added_at: string | null;
  last_ok_at: string | null;  // last successful search or test (null = never)
}

/** A site Blofish can search itself, from the definition catalog (Prowlarr's Cardigann definitions). */
interface CatalogEntry {
  id: string; name: string; description: string;
  language: string;           // e.g. "en-US"
  type: "public" | "semi-private" | "private";
  links: string[];            // site addresses; the first is the default
  settings: DefinitionSetting[];
  supported: boolean;         // false = Blofish can't use it yet (sites that need a login come later)
}

interface DefinitionSetting {
  name: string;
  // text/password: free text · checkbox: boolean · select: one of options · multi-select: several of options
  // info*: read-only help shown in the form (label = heading, default = HTML text; info_flaresolverr/info_cookie/
  // info_useragent/info_category_8000 have no text of their own, the UI shows a standard sentence)
  type: "text" | "password" | "checkbox" | "select" | "multi-select" | "info" | string;
  label: string | null;
  default: string | boolean | string[] | null;
  options: { value: string; label: string }[] | null;  // select / multi-select
}

interface Release {
  guid: string;
  title: string;
  indexer_id: number; indexer: string;
  download_url: string;       // magnet or http(s) .torrent url
  info_url: string | null;
  size: number; seeders: number; leechers: number;
  published: string | null;
  quality: Quality;
  // parse results
  parsed_title: string; year: number | null;
  season: number | null; episodes: number[]; full_season: boolean;
  // decision for the item it was searched for (absent for plain manual search)
  approved?: boolean;
  rejections?: string[];
}

type MovieStatus = "missing" | "downloading" | "downloaded";
interface Movie {
  id: number; tmdb_id: number; imdb_id: string | null;
  title: string; year: number | null; overview: string;
  poster_url: string | null; backdrop_url: string | null;
  monitored: boolean; quality_profile_id: number; root_folder_id: number;
  path: string; status: MovieStatus;
  file: MediaFile | null;
  added_at: string;
}
interface MediaFile { path: string; size: number; quality: Quality; imported_at: string }

interface Series {
  id: number; tmdb_id: number; title: string; year: number | null; overview: string;
  poster_url: string | null; backdrop_url: string | null;
  status: "continuing" | "ended" | "unknown";
  monitored: boolean; quality_profile_id: number; root_folder_id: number; path: string;
  episode_count: number; episode_file_count: number;   // aired episodes (and any with a file); specials (season 0) and upcoming episodes excluded
  added_at: string;
}
interface Episode {
  id: number; series_id: number; season: number; episode: number;
  title: string; air_date: string | null; overview: string;
  monitored: boolean; status: "missing" | "downloading" | "downloaded" | "unaired";
  file: MediaFile | null;
}
interface SeriesDetail extends Series { seasons: { season: number; monitored: boolean; episodes: Episode[] }[] }

interface DiscoverItem {
  media_type: MediaType; tmdb_id: number; title: string; year: number | null;
  overview: string; poster_url: string | null; backdrop_url: string | null;
  vote_average: number | null;
  library_id: number | null;                 // Movie.id / Series.id if in library
  available: boolean;                        // in library with file(s)
  monitored: boolean;                        // in library and monitored (Blofish is already looking for it)
  request: Request | null;                   // latest request for this item, if any
}
interface DiscoverDetail extends DiscoverItem {
  genres: string[]; runtime: number | null;
  seasons: { season: number; name: string; episode_count: number; air_date: string | null;
             available: boolean; requested: boolean }[];  // available: every aired episode on disk; requested: a pending/approved request covers it  // tv only
  // --- extended details (TMDB); every field may be empty/null when TMDB doesn't know it ---
  tagline: string | null;
  status: string | null;            // TMDB's words: "Released", "In Production", "Returning Series", "Ended"…
  certification: string | null;     // age rating for Settings.region, e.g. "PG-13", "TV-MA"
  vote_count: number;               // TMDB votes behind vote_average
  imdb_id: string | null;
  original_language: string | null; // English name, e.g. "Japanese"
  production_countries: { code: string; name: string }[];   // ISO 3166-1 code, e.g. "US"
  studios: string[];                // production companies
  networks: string[];               // tv only
  budget: number | null;            // movie only, USD
  revenue: number | null;           // movie only, USD
  release_dates: { kind: "premiere" | "limited" | "theatrical" | "digital" | "physical" | "tv"; date: string }[]; // movie, Settings.region, sorted
  first_air_date: string | null; last_air_date: string | null;         // tv only
  number_of_seasons: number | null; number_of_episodes: number | null; // tv only
  crew: { job: string; names: string[] }[];  // key jobs, display order: Director/Creator, Screenplay, Writer, Story, Novel, Editor, Producer, Executive Producer…
  cast: Person[];                   // billing order, at most 30
  keywords: string[];
  recommendations: DiscoverItem[];  // at most 20, with library/request status like other DiscoverItems
  similar: DiscoverItem[];          // at most 20
  watch_providers: { name: string; logo_url: string | null; kind: "stream" | "free" | "ads" | "rent" | "buy" }[]; // Settings.region
  watch_link: string | null;        // TMDB's "where to watch" page for the region (JustWatch data)
  tmdb_url: string;                 // https://www.themoviedb.org/movie/603
  library: { id: number; name: string; current: boolean } | null; // the library it's in (current) or would go to by the rules
}
interface Person { name: string; character: string | null; profile_url: string | null; }

type RequestStatus = "pending" | "approved" | "declined" | "available";
interface Request {
  id: number; user: { id: number; username: string };
  media_type: MediaType; tmdb_id: number; title: string; year: number | null; poster_url: string | null;
  seasons: number[] | null;    // tv: requested seasons; null = all
  status: RequestStatus; created_at: string; updated_at: string;
  library_id: number | null;        // where it goes when approved; null = routed by library rules
}

type DownloadStatus = "queued" | "downloading" | "importing" | "imported" | "failed" | "removed";
interface QueueItem {
  id: number; info_hash: string; title: string;
  media_type: MediaType; movie_id: number | null; series_id: number | null; episode_ids: number[];
  media_title: string;               // "The Matrix (1999)" or "Severance S02E03"
  quality: Quality; size: number; indexer: string | null;
  status: DownloadStatus;
  progress: number;                  // 0..1, live from torrent daemon
  download_rate: number; eta: number | null; torrent_state: string | null;
  error: string | null; added_at: string;
}

interface TorrentInfo {             // straight from the torrent daemon
  info_hash: string; name: string;
  state: "metadata" | "checking" | "downloading" | "seeding" | "paused" | "completed" | "error";
  category: string | null; save_path: string; content_path: string;
  total_size: number; downloaded: number; uploaded: number; progress: number;
  download_rate: number; upload_rate: number; peers: number; seeds: number; ratio: number;
  eta: number | null; added_at: number; completed_at: number | null; error: string | null;
  files: { path: string; size: number; downloaded: number }[];
}

type HistoryEvent = "grabbed" | "imported" | "download_failed" | "deleted" | "requested" | "approved" | "declined"
  | "found" | "missing"   // library scan: files found on disk / files gone from disk
  | "renamed"             // folder/files renamed to the naming formats
  | "moved";              // moved to another library
interface HistoryItem {
  id: number; event: HistoryEvent; media_type: MediaType | null;
  movie_id: number | null; series_id: number | null; episode_id: number | null;
  title: string; message: string; created_at: string;
}

interface WantedItem {                     // used by /wanted/*
  media_type: MediaType; movie_id: number | null; episode_id: number | null; series_id: number | null;
  title: string;                           // display title
  air_date: string | null; current_quality: Quality | null; cutoff: string;
}

interface Task { name: string; label: string; interval_minutes: number; last_run: string | null; next_run: string | null; running: boolean; last_result: string | null }
interface SystemStatus {
  version: string; torrent: TestResult; plex: TestResult | null; tmdb: TestResult;
  tasks: Task[];
  hunter: { searches_last_hour: number; last_run: string | null };
}

interface Page<T> { items: T[]; total: number; page: number; page_size: number }
```

```ts
// ---- Music ----

/** GET /api/music/lookup: an artist on MusicBrainz. */
interface ArtistLookup {
  mbid: string; name: string; disambiguation: string;
  artist_type: string | null; country: string | null; begin: string | null; end: string | null;
  score: number;
  artist_id: number | null;          // in the library already
}
interface Artist {
  id: number; mbid: string; name: string; sort_name: string; disambiguation: string;
  artist_type: string | null; country: string | null;
  overview: string;                  // from Wikipedia
  image_url: string | null; backdrop_url: string | null;
  genres: string[];
  monitored: boolean;
  monitor_new: "all" | "none";       // all: new studio albums are monitored as they appear
  quality_profile_id: number; root_folder_id: number; path: string;
  album_count: number;               // monitored albums that are out (or have files)
  album_file_count: number;          // …of which complete
  track_file_count: number; size_on_disk: number;
  added_at: string;
}
type AlbumStatus = "downloaded" | "partial" | "downloading" | "missing" | "unreleased";
interface Album {
  id: number; artist_id: number; mbid: string; title: string; disambiguation: string;
  album_type: string;                // "Album", "EP", "Single"
  secondary_types: string[];         // "Live", "Compilation", "Remix", "Soundtrack", …
  release_date: string | null; year: number | null;
  cover_url: string | null;
  monitored: boolean;
  status: AlbumStatus;
  track_count: number;               // 0 until the track list has been fetched
  track_file_count: number; size_on_disk: number;
  quality: Quality | null;           // the worst quality among its files
}
interface ArtistDetail extends Artist { albums: Album[] }
interface Track { id: number; disc: number; number: number; title: string; duration_ms: number | null; file: MediaFile | null }
interface AlbumDetail extends Album { artist_name: string; tracks: Track[] }
type AlbumMonitor = "all" | "latest" | "future" | "none";
interface NewArtist { mbid: string; quality_profile_id: number; root_folder_id: number; monitored: boolean; monitor: AlbumMonitor; search_now: boolean }
interface ArtistUpdate { monitored?: boolean; quality_profile_id?: number; monitor_new?: "all" | "none" }
interface AlbumSearchResult { grabbed: Release | null; message: string }
interface ArtistSearchResult { grabbed: number; message: string }
```

```ts
/** GET /api/music/discover/{mbid}: an artist for users, with each album's state. */
interface MusicArtistInfo {
  mbid: string; name: string; disambiguation: string; artist_type: string | null; country: string | null;
  overview: string; image_url: string | null; backdrop_url: string | null; genres: string[];
  albums: MusicAlbumInfo[];           // newest first
  artist_id: number | null;           // in the library
}
interface MusicAlbumInfo {
  mbid: string; title: string; album_type: string; secondary_types: string[]; year: number | null; cover_url: string;
  status: "available" | "partial" | "wanted" | "requested" | null;
}
```

```ts
/** GET /api/music/trending: popular or new albums (ListenBrainz). */
interface TrendingAlbum {
  release_group_mbid: string; title: string; artist_name: string; artist_mbid: string;
  cover_url: string | null; release_date: string | null;
  album_type: string | null;          // new releases: "Album" or "EP"
  tags: string[]; listen_count: number;
  status: "available" | "partial" | "wanted" | "requested" | null;
}
type TrendingList = "popular" | "new";
type TrendingRange = "week" | "month" | "year" | "all_time";
```

## Endpoints

### Auth
| Method | Path | Body | Response |
|---|---|---|---|
| GET | /api/about **[public]** | | `{ name: "Blofish"; version: string; build: string }` (build: the deploy's, `dev` otherwise; the About compares it with the page's) |
| GET | /api/auth/status **[public]** | | `{ setup_required: boolean; user: User \| null; playfish_url: string \| null }` (`playfish_url`: signed in, and set) |
| GET | /api/me **[user]** | | `User`: who the call is for (with a service key: the person it acts for, with the role it gives them) |
| POST | /api/auth/setup **[public]** | `{username,password}` | `User` (only when no users exist; logs in) |
| POST | /api/auth/login **[public]** | `{username,password}` | `User` |
| POST | /api/auth/logout **[user]** | | 204 |

### Users
GET /api/users → `UserItem[]` · POST /api/users `{username,password,role,auto_approve?}` → `UserItem` · PUT /api/users/{id} `{password?, role?, auto_approve?}` → `UserItem` · DELETE /api/users/{id} → 204

`UserItem` = `User` + `{ auto_approve: boolean, requests: number, pending_requests: number }`. A user with `auto_approve` has their requests approved (added and searched for) as soon as they make them.

### Settings
GET /api/settings → `Settings` · PUT /api/settings `Settings` → `Settings`
POST /api/settings/test/{torrent|plex|tmdb|flaresolverr} → `TestResult` (uses saved settings)
POST /api/settings/naming/examples `Settings` (unsaved) → `NamingExamples` (the formats applied to sample titles)

### Storage (admin)
NFS and SMB shares, mounted by the `playfish-mount` container at `/shares/<name>` in Blofish and the torrent client (Docker mount propagation), remounted when they drop or go stale.
GET /api/storage → `Storage` · POST /api/storage/check → `Storage` (checks every share now, reconnecting broken ones)
POST /api/storage/shares `ShareInput` → `Storage` (adds and mounts) · PUT /api/storage/shares/{name} `ShareInput` → `Storage` (empty password keeps the saved one) · DELETE /api/storage/shares/{name} → `Storage` (unmounts; 400 while root folders or the download folder are on it)
POST /api/storage/test `ShareInput` → `{ ok, message, entries: string[], total_bytes, free_bytes }` (mounts it privately, lists the top level, unmounts)
```ts
interface ShareInput { name: string; kind: "nfs" | "smb"; server: string; path: string; options: string; username: string; password: string; domain: string }
// name: [a-z0-9][a-z0-9_-]{0,31}; path: NFS export (/mnt/user/media) or SMB share[/folder] (media/tv)
interface Storage { available: boolean; error: string | null; shares_dir: string; shares: Share[] }   // available: BLOFISH_MOUNT_URL is set
interface Share extends Omit<ShareInput, "password"> {
  has_password: boolean; mount_path: string; used_by: string[];
  status: { name: string; mounted: boolean; source: string; error: string | null; total_bytes: number | null; free_bytes: number | null } | null;  // null: playfish-mount unreachable
}
```
A root folder can't be added on a share that isn't mounted (400).

### Root folders / qualities / profiles
GET /api/rootfolders → `RootFolder[]` · POST `{path, library_id}` → `RootFolder` (starts a library scan; `{path, media_type}` still works and uses that kind's default library; 400 when it is inside or around another root folder) · DELETE /api/rootfolders/{id}
`RootFolder` = `{ id, path, media_type, library_id, free_space }`.

### Libraries
Like Plex libraries: named sets of root folders of one kind (`movie` or `tv`; music and books later). A title belongs to the library its root folder belongs to. New titles (requests, Add) go to the first library, in `position` order, whose rules match the title's TMDB facts; the kind's default library takes the rest. Libraries without a root folder take nothing. Built in: Movies, Series (defaults), Anime Movies, Anime Series (`anime`), Kids Movies, Kids Series, Concerts & Stand-up, Documentaries.
```ts
interface Library {
  id: number; name: string; slug: string; kind: MediaType; icon: string;
  position: number;                  // sidebar order and rule order
  is_default: boolean;               // one per kind
  anime: boolean;                    // tv: absolute episode numbers in search, RSS, import, scan and naming
  quality_profile_id: number | null; // default for titles added to it
  rules: { genres: string[]; languages: string[]; keywords: string[]; certifications: string[] }[];
                                     // any rule; within one, every non-empty list must share a value (case-insensitive) with the title:
                                     // TMDB English genre names, ISO 639-1 original language, TMDB keywords, age rating for Settings.region
  built_in: boolean;
  root_folders: RootFolder[];
}
interface LibraryMove { media_type; id; title; from_library: string | null; library_id; to_library; path; new_path; file: string | null }
```
GET /api/libraries → `Library[]` (any user) · GET /api/libraries/meta → `{ kinds, icons, genres: { movie: string[], tv: string[] } }`
POST /api/libraries `{ name, kind, icon?, anime?, quality_profile_id?, rules?, position? }` → `Library`
PUT /api/libraries/{id} `{ name?, icon?, anime?, quality_profile_id? (null clears), rules?, position?, is_default? }` → `Library` (making one the default takes it from the other; the kind can't change)
DELETE /api/libraries/{id} → 204 (400 while it has root folders, or is the default)
GET /api/movies/{id}/library?library_id= → `LibraryMove` · POST /api/movies/{id}/library `{ library_id }` → `{ moved, failed: { title, error }[] }` (same for /api/series/{id}/library). The folder moves into the library's first root folder and keeps its name; a loose movie file gets its own folder. Must be on the same disk/share (a rename); refused while a download is importing into it; logged as a `moved` history event; Plex rescans both places.
GET /api/libraries/sort?media_type=movie|tv → `{ moves: LibraryMove[], pending }` — titles in the default library whose TMDB facts route them to another library; `pending` = titles not looked up yet (task `library_facts`). POST /api/libraries/sort `{ media_type, moves: { id, library_id }[] }` → `{ moved, failed }`.
### Renaming (admin)
Brings files already in the library in line with the naming formats in `Settings`. Previews change nothing; renaming re-plans from the database (paths are never taken from the client), never overwrites, holds off while a library scan runs, and refuses an item a download is being imported into.
```ts
interface RenamePlan {
  media_type: MediaType; id: number; title: string;
  path: string; new_path: string;          // folder now / after (equal when it stays: name taken, or shared with another entry)
  files: { from: string; to: string }[];   // absolute; videos plus subtitles/.nfo sharing their name; files that only move with the folder are left out
  problems: string[];                      // why something stays as it is
}
interface RenameOutcome { renamed: number; failed: { title: string; error: string }[] }
```
GET /api/movies/{id}/rename → `RenamePlan` · POST /api/movies/{id}/rename → `RenameOutcome`
GET /api/series/{id}/rename → `RenamePlan` · POST /api/series/{id}/rename → `RenameOutcome`
GET /api/library/rename?media_type=movie|tv → `RenamePlan[]` (only items that would change or have problems)
POST /api/library/rename `{ media_type, ids: number[] }` → `RenameOutcome`
Folders are renamed to the folder format; video files to the file format when `rename_movies`/`rename_episodes` is on (else they keep their names but still move into the right folder). A loose movie file in the root moves into its own folder. Season folders left empty are removed. Plex is asked to rescan each renamed folder.

### Duplicate copies (admin)
What the last library scan found in a root folder that is another copy of a movie or series already in the library (it could not be added: Blofish keeps one copy per title).
```ts
interface Duplicate {
  path: string; name: string; media_type: MediaType; is_dir: boolean;
  size: number; videos: number;          // bytes on disk (whole folder) and video files in it
  quality: string | null;                // from the largest video's name
  better: boolean;                       // higher quality than the copy the library keeps
  kept: { id: number; title: string; path: string; file_path: string | null; size: number | null; quality: string | null };
}
```
GET /api/library/duplicates → `Duplicate[]`
POST /api/library/duplicates/delete `{ paths: string[] }` → `{ deleted, freed, failed: { path, error }[] }` — deletes from disk, permanently. Only paths on the current list, directly inside a root folder, holding nothing the library uses; logged as a "deleted" history event on the kept title.
POST /api/library/duplicates/keep `{ path }` → `{ title, file, quality }` (movies only) — use this copy instead of the library's: its largest video (with subtitles sharing its name) moves into the movie's folder under the movie file format, then the old file and its subtitles are deleted, the library entry is updated, the rest of the copy is deleted and Plex rescans. Same checks as delete; refused while a download is being imported into the movie. 400 with the reason on failure.

GET /api/library/unmatched → `{ path, name, media_type, reason, duplicate_of?: number }[]` (admin): what the last library scan found in the root folders but could not add (no TMDB match, or another copy of something already in the library)
GET /api/qualities → `Quality[]` (sorted by rank ascending = worst first)
GET /api/profiles → `QualityProfile[]` · POST (without id) · PUT /api/profiles/{id} · DELETE /api/profiles/{id}

### Indexers
GET /api/indexers → `Indexer[]` · POST · PUT /api/indexers/{id} · DELETE /api/indexers/{id}
POST /api/indexers/test `Indexer` (id ignored) → `TestResult`
POST /api/indexers/{id}/test → `TestResult` (tests the saved indexer and records the outcome: last_error / last_ok_at)
GET /api/indexers/catalog → `CatalogEntry[]` (sorted by name; refreshed daily from Prowlarr's definition server)
GET /api/search?q=&media_type=movie|tv → `Release[]` (manual search across all enabled indexers)
POST /api/releases/grab `{ release: Release, movie_id?: number, series_id?: number, episode_ids?: number[] }` → `QueueItem`
(no movie/series → added to the torrent client with category "manual", not tracked for import)

### Discover **[user]**
GET /api/discover/trending?media_type=movie|tv|all&page=1 → `DiscoverPage`
GET /api/discover/search?q=&page=1 → `DiscoverPage`
(`DiscoverPage = { results: DiscoverItem[]; page: number; total_pages: number }`; TMDB pages hold 20 items, at most 500 pages)
GET /api/discover/movie/{tmdb_id} → `DiscoverDetail` · GET /api/discover/tv/{tmdb_id} → `DiscoverDetail`
`&ratings=1` on any of these: each item (and a detail's recommendations and similar titles) gets
`certification: string | null`, its age rating for Settings.region (null: TMDB has none), for players
that leave out what someone may not watch. Looked up on TMDB a few at a time and kept for a week.

### Requests **[user]**
GET /api/requests?status=&user_id= → `Request[]` (users see only their own; `user_id` lets admins see one user's)
POST /api/requests `{ media_type, tmdb_id, seasons?: number[], library_id?: number (admins) }` → `Request` (auto-approved when the user has `auto_approve`, or for admins when the setting is on; 409 when already requested, when the movie is already in the library and monitored, or when the library already has the movie / every aired episode of those seasons)
POST /api/requests/{id}/approve `{ quality_profile_id?, root_folder_id?, library_id? }` → `Request` (admin) — adds to library and searches. Without a root folder: the given library, else the request's, else the one its rules route it to; without a profile: that library's profile, else the first profile.
POST /api/requests/{id}/decline → `Request` (admin)
DELETE /api/requests/{id} → 204 (own pending request, or admin)
GET /api/requests/downloads?status=&user_id= → `RequestProgress[]`: the same requests, each with its title
in the library once there (`movie_id`, `series_id`, `artist_id`) and its queued, running, importing or failed
`downloads` (`{ media_title, status, progress, download_rate, eta, size, quality, error }`): a player's
"Downloads"

### Movies
GET /api/movies → `Movie[]` · GET /api/movies/{id} → `Movie`
POST /api/movies `{ tmdb_id, quality_profile_id, root_folder_id, monitored, search_now }` → `Movie`
PUT /api/movies/{id} `{ monitored?, quality_profile_id? }` → `Movie`
DELETE /api/movies/{id}?delete_files=bool → 204
GET /api/movies/{id}/frame?w= → JPEG: a frame from the movie's video, a fifth of the way in (made with ffmpeg when first asked for, kept in `<config>/cache/frames`; 404 when ffmpeg can't read it). The poster and backdrop of a movie that isn't on TMDB: the library scan adds videos TMDB doesn't know as they are (`tmdb_id` null, named after the file, or the folder when it holds only that video; unmonitored; never renamed or searched for), each video of such a folder on its own.
POST /api/movies/{id}/search → `{ grabbed: Release | null; message: string }` (automatic: grabs best approved)
GET /api/movies/{id}/releases → `Release[]` (interactive; includes approved/rejections, best first)

### Series
GET /api/series → `Series[]` · GET /api/series/{id} → `SeriesDetail`
POST /api/series `{ tmdb_id, quality_profile_id, root_folder_id, monitored, monitor: "all"|"future"|"none"|"seasons", seasons?: number[], search_now }` → `Series`
PUT /api/series/{id} `{ monitored?, quality_profile_id? }` → `Series`
DELETE /api/series/{id}?delete_files=bool → 204
POST /api/series/{id}/refresh → `SeriesDetail` (re-fetch episodes from TMDB)
PUT /api/series/{id}/seasons/{season} `{ monitored }` → `SeriesDetail` (sets all its episodes)
GET /api/episodes/{id} → `Episode` · PUT /api/episodes/{id} `{ monitored }` → `Episode`
POST /api/series/{id}/search → `{ grabbed: Release[]; message }` (all missing monitored episodes; prefers season packs)
POST /api/series/{id}/seasons/{season}/search → `{ grabbed: Release[]; message }`
POST /api/episodes/{id}/search → `{ grabbed: Release[]; message }`
GET /api/series/{id}/releases?season=N[&episode=M] → `Release[]`

### Music
GET /api/music/lookup?q= → `ArtistLookup[]` (MusicBrainz artist search)
GET /api/artists → `Artist[]` · GET /api/artists/{id} → `ArtistDetail` (albums newest first)
POST /api/artists `NewArtist` → `Artist` (albums from MusicBrainz; track lists of monitored albums follow in the background)
PUT /api/artists/{id} `ArtistUpdate` → `Artist` (the profile must be a music profile)
DELETE /api/artists/{id}?delete_files=bool → 204
POST /api/artists/{id}/refresh → `ArtistDetail` (MusicBrainz details, Wikipedia bio, albums)
POST /api/artists/{id}/search → `ArtistSearchResult` (wanted monitored albums, at most 10)
GET /api/albums/{id} → `AlbumDetail` (fetches the track list the first time)
PUT /api/albums/{id} `{ monitored }` → `AlbumDetail`
PUT /api/albums/monitor `{ album_ids: number[], monitored }` → 204
POST /api/albums/{id}/search → `AlbumSearchResult`
GET /api/albums/{id}/releases → `Release[]` (grab with `POST /api/releases/grab { release, album_id }`)
GET /api/artists/{id}/rename → `RenamePlan` · POST /api/artists/{id}/rename → `RenameOutcome` (folders, album folders with their covers, tracks)
GET /api/music/trending?list=popular|new&range=week|month|year|all_time&days= → `TrendingAlbum[]` **[user]** (ListenBrainz: most played albums, or new releases by artists people listen to)
GET /api/music/discover?q= → `ArtistLookup[]` **[user]** · GET /api/music/discover/{mbid} → `MusicArtistInfo` **[user]** (albums with their state)

### Wanted
GET /api/wanted/missing?page=&page_size= → `Page<WantedItem>`
GET /api/wanted/cutoff?page=&page_size= → `Page<WantedItem>`

### Activity
GET /api/activity → `Activity`: everything Blofish is busy with, for Activity → Queue —
`{ searches: SearchItem[] (running now), recent_searches: SearchItem[] (last 30 finished, newest first; kept in memory, so a restart forgets them), downloads: QueueItem[], seeding: SeedItem[] (torrents in the seeding state), tasks: Task[] (running only), torrent_error: string | null }`.
`SearchItem` = `{ id, title, scope ("Season 2", "S02E03", "4 missing episodes" or null), media_type, movie_id, series_id, source: manual|auto|hunter, started_at, finished_at, outcome, result: good|none|error|null }`.
`SeedItem` = `{ info_hash, name, media_title, movie_id, series_id, size, uploaded, ratio, upload_rate, peers, seeding_since (unix s), goal_progress (0..1 towards the nearest seeding limit, or null when Blofish won't remove it), goal ("ratio 0.84 of 2") }`.
GET /api/queue → `QueueItem[]` (active + failed, newest first)
DELETE /api/queue/{id}?blocklist=bool&delete_files=bool → 204 (removes from torrent client; blocklist = never grab that release again and search for another)
GET /api/history?page=&page_size=&event= → `Page<HistoryItem>`
GET /api/blocklist → `{ id, title, indexer, created_at }[]` · DELETE /api/blocklist/{id}

### Torrents (direct torrent client control)
GET /api/torrents → `TorrentInfo[]`
POST /api/torrents `{ magnet?: string; url?: string; category?: string }` → `TorrentInfo`
POST /api/torrents/{hash}/pause · POST /api/torrents/{hash}/resume → 204
DELETE /api/torrents/{hash}?delete_files=bool → 204

### System
GET /api/system/status → `SystemStatus`
POST /api/system/tasks/{name}/run → 202 (names: `rss`, `downloads`, `library_scan`, `hunter`, `refresh_series`, `library_facts`, `plex_sync`, `definitions`, `changes`)

### Services (admin)
GET /api/services → `Services`: Blofish (`version`, `started_at`), the torrent client (`result`, `stats`, `paused`,
`download_folder`, `free_space`), the network shares (`available`, `error`, `shares: MountStatus[]`), and
`flaresolverr`, `plex` (null when not set up) and `tmdb` as `TestResult`s. Each gets 8 seconds to answer.
POST /api/services/torrents/pause-all · POST /api/services/torrents/resume-all → `{ count }` (torrents changed)
POST /api/services/plex/refresh → `{ count }` (Plex libraries asked to look again; 502 when Plex isn't set up)
Testing one again: POST /api/settings/test/{what}. Checking and remounting the shares: POST /api/storage/check.

### API keys and sync
Keys are made by an admin (Settings → Users → API keys); only a SHA-256 of each is stored, and the key is
returned once, by POST. A key may only GET: `/movies`, `/series`, `/artists`, `/authors`, `/libraries`,
`/{movies,series,episodes,artists,albums,authors,books}/{id}`, `/{albums,books}/{id}/cover`, `/img`,
`/sync`, `/events` and `/key`. Anything else is 403; an unknown key is 401.

A **service key** (kind `service`) may also act for a person, named in three headers (constants and the
name's encoding in libfish-model's `acting`):

- `X-Acting-User`: their account id in the app (Playfish's account id)
- `X-Acting-Username`: their username, percent-encoded (UTF-8)
- `X-Acting-Role`: `admin` or `user`

The call then goes to any route, as that person, with that role. The first call for an account ties it to
a Blofish user (`users.playfish_id`): the one with the same username (any case) that isn't tied yet, or a
new user who can't sign in to Blofish (named `<name> (Playfish)` if the name is taken). Later calls find
them by the id, whatever their name becomes. Acting headers with a read key are 400.

Blofish takes a service key (on any route, acting or not) only from the addresses the host of Playfish's
address (setting `playfish_url`) points to, looked up at most once a minute; from anywhere else, or with no
address set, it's 403 with the reason. `BLOFISH_SERVICE_KEY_FROM` (addresses or host names, separated by
commas; `*` = anywhere) replaces that list, for a Playfish that reaches Blofish from another address than
people open it at (behind a reverse proxy, say).

GET /api/keys → `ApiKey[]` · POST /api/keys `{name, kind?}` (`read` by default, or `service`) → `ApiKey & {key}`
· DELETE /api/keys/{id} → 204 (admin, not by key)
GET /api/key → `{kind, name}`: the key the call came with (any key)

```ts
interface ApiKey { id: number; name: string; prefix: string; username: string; kind: "read" | "service"; created_at: string; last_used_at: string | null }
```

The **change log** holds the latest change of every movie, series, episode, artist, album, track, author,
book, library and root folder, numbered by `seq` (triggers in migrations/0020_library_changes.sql, so every
way the library changes is covered; columns like `last_search_at` don't count). Deletions are kept 30 days
(task `changes`), so a client away longer starts over. Types are in web/src/api/generated (`SyncPage`,
`LibraryChange`, `ChangeEntity`).

- GET /api/sync?since={seq} → `SyncPage { seq, reset, changes, more }`. Without `since` (or too far behind)
  `reset` is true: fetch the whole library, then carry on from the `seq` given (taken before the fetch, so
  nothing is missed). `more`: ask again straight away. Fetch each changed item (or its `parent_id`) to see
  what it is now; `deleted` items are gone.
- GET /api/events → server-sent events: `ready` `{"seq":n}` on connecting, then `change` (data: a
  `LibraryChange`, id: its seq) within about 2 s of each change, and `reset` `{"seq":n}` when the client must
  fetch everything again. Resumes after `Last-Event-ID` or `?since=`.

## Image URLs
`poster_url`/`backdrop_url` are absolute TMDB image URLs (`https://image.tmdb.org/t/p/w500/...` and `/w1280/...`).
