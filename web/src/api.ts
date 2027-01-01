// web/src/api.ts
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Client for Playfish's own server API, with the types it sends and receives.

import type { AlbumDetail, Artist, ArtistDetail, BookEntry, DiscoverDetail, Episode, Library, Movie, Series, SeriesDetail } from "@libfish/web/api/types";

export class ApiError extends Error {
  readonly status: number;
  constructor(status: number, message: string) {
    super(message);
    this.name = "ApiError";
    this.status = status;
  }
}

async function request<R>(method: string, path: string, body?: unknown): Promise<R> {
  const res = await fetch(`/api${path}`, {
    method,
    credentials: "include",
    headers: body === undefined ? undefined : { "content-type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  if (!res.ok) {
    let msg = res.statusText;
    try {
      msg = ((await res.json()) as { error?: string }).error ?? msg;
    } catch {
      /* not JSON */
    }
    throw new ApiError(res.status, msg);
  }
  if (res.status === 204) return undefined as R;
  return (await res.json()) as R;
}

const get = <R>(path: string) => request<R>("GET", path);

/** Who's watching: a profile (the account's main one, or another) of the Playfish account signed in. */
export interface User {
  user_id: number; username: string; role: "admin" | "user";
  account_id: number; account_name: string; account_role: "admin" | "user";
  main: boolean; color: string;
  explore: boolean;     // Explore (Blofish's Discover and requests), with a Blofish
  downloads: boolean;   // Downloads (their requests on their way), with a Blofish
}
export interface Status {
  configured: boolean;
  source: LibrarySource | null;   // where the library comes from
  has_accounts: boolean;   // else setup makes the first admin
  tmdb_key_given: boolean;   // a TMDB key comes with Playfish: setup needn't ask
  downloads_built_in: boolean;   // Playfish finds and downloads titles too (Blofish built in)
  downloads_tmdb_key_given: boolean;   // downloading has a TMDB key: setup needn't ask
  user: User | null;
  blofish_url: string;
  library_updated_at: string | null;
  library_error: string | null;
  needs_profile: boolean;   // signed in, but "Who's watching?" first
  live_tv: boolean;   // Live TV is in the menu: a service is on and this person may watch it
}

/** A Live TV channel (Pluto TV's or Plex's). */
export interface LiveChannel {
  id: string;   // "pluto-…" | "plex-…"
  source: "pluto" | "plex" | "tubi";
  number: number | null;   // the service's channel number (Pluto's)
  name: string;
  logo: string | null;
  category: string;
  summary: string;
}

/** A programme on a channel; times are Unix seconds. */
export interface LiveProgram {
  start: number;
  end: number;
  title: string;
  episode: string | null;   // an episode's name (the series is the title)
  summary: string;
  rating: string | null;
}

export interface LiveTvSettings {
  pluto: boolean;
  plex: boolean;
  tubi: boolean;
  recordings: string;   // where recordings go ("": the recordings folder in Playfish's config folder)
  skip_ads: boolean;   // recordings leave out the ad breaks (Pluto TV's)
  recordings_folder: string;   // where they go now
  plex_linked: boolean;   // Plex's channels need a Plex account, linked at plex.tv/link
}

/** A programme, to be reminded of or recorded. */
export interface ProgramRef { channel_id: string; start: number; end: number; title: string; episode: string | null; summary: string }
export interface LiveReminder { id: number; channel_id: string; channel_name: string; start: number; end: number; title: string; episode: string | null }
export interface Recording {
  id: number; channel_id: string; channel_name: string; start: number; end: number; title: string; episode: string | null; summary: string;
  /** (finishing: recorded, being made into its file.) */
  status: "scheduled" | "recording" | "finishing" | "done" | "failed";
  size: number | null;
  error: string | null;   // why it failed, or a note (the stream dropped and was picked up again)
}
export type PlayKind = "movie" | "episode" | "track" | "audiobook" | "recording";
/** What the video player plays. */
export type VideoKind = "movie" | "episode" | "recording";
/** Blofish's library, or Playfish's own folders. */
export type LibrarySource = "blofish" | "local";
/** A library of Playfish's own: a name, a kind and media folders on the server. */
export interface MediaLibrary { id: number; name: string; kind: "movie" | "tv" | "music"; folders: string[] }
export interface ScanReport { added: number; updated: number; removed: number; matched: number; problems: string[] }
export interface SourceInfo {
  kind: LibrarySource | null;
  blofish_url: string | null;
  blofish_key: "read" | "service" | null;   // the Blofish key's kind (null: Blofish couldn't say)
  built_in: boolean;   // downloading is built in: no address or key to manage
  tmdb: { key_set: boolean; key_given: boolean; region: string };
  scanning: boolean;
  last_scan: { at: string; report: ScanReport } | null;
}
export interface Folders { path: string; parent: string | null; folders: string[] }
export type SetupRequest =
  | { source: "blofish"; blofish_url: string; api_key: string; username: string; password: string }
  | { source: "local" | "builtin"; libraries: Omit<MediaLibrary, "id">[]; tmdb_api_key?: string; username: string; password: string };
export interface Progress {
  kind: PlayKind; item_id: number; position: number; duration: number; watched: boolean;
  title: string; subtitle: string; poster_url: string | null; series_id: number | null; updated_at: string;
}
/** An audiobook to listen to: its files one after another, and its chapters in book time (seconds). */
export interface AudiobookDetail extends BookEntry { parts: { title: string; duration: number }[]; chapters: { title: string; start: number }[]; duration: number }
export interface SaveProgress { position: number; duration: number; paused?: boolean; title?: string; subtitle?: string; poster_url?: string | null; series_id?: number | null }

/** What the browser can decode, for Playfish to decide what to convert. */
export interface Caps { h264: boolean; hevc: boolean; vp9: boolean; av1: boolean; ac3: boolean; eac3: boolean; flac: boolean; opus: boolean }
export interface PlaybackInfo {
  mode: "direct" | "hls";
  url: string;
  session: string | null;
  start: number;            // where the stream starts in the film (hls), seconds
  duration: number;         // the whole film
  summary: string;          // what's being done, e.g. "Converting video HEVC 10-bit HDR → 1080p H.264"
  video: "copy" | "convert" | "none";
  audio: "copy" | "convert" | "none";
}

export type GpuMode = "auto" | "off" | "nvenc" | "vaapi";
export type GpuKind = "nvenc" | "vaapi";
export interface GpuFound { kind: GpuKind; device: string | null; works: boolean; message: string }
export interface GpuSettings {
  mode: GpuMode;
  device: string | null;      // VAAPI device to prefer
  found: GpuFound[];          // what the test found
  tested_at: string | null;   // null while testing
  devices: string[];          // render devices in the container
  active: { kind: GpuKind; device: string | null } | null;
  active_label: string;       // "CPU", "NVIDIA GPU", "Intel/AMD GPU (/dev/dri/renderD128)"
}

export type Quality = "original" | "1080p-20" | "1080p-12" | "1080p-8" | "720p-4" | "720p-2" | "480p-1.5";
export const QUALITIES: [Quality, string][] = [
  ["original", "Original"],
  ["1080p-20", "1080p · 20 Mbit/s"],
  ["1080p-12", "1080p · 12 Mbit/s"],
  ["1080p-8", "1080p · 8 Mbit/s"],
  ["720p-4", "720p · 4 Mbit/s"],
  ["720p-2", "720p · 2 Mbit/s"],
  ["480p-1.5", "480p · 1.5 Mbit/s"],
];
export interface AudioTrack { index: number; label: string; language: string | null; codec: string; channels: number; default: boolean }
export interface SubtitleTrack {
  id: string;            // "e<index>" inside the file, "f<n>" a file beside it
  label: string; language: string | null; forced: boolean; sdh: boolean; default: boolean;
  text: boolean;         // pictures are drawn into the video (converting it)
  url: string | null;    // WebVTT, for files beside the video
}
export interface Chapter { start: number; end: number; title: string }
export interface Tracks { duration: number; audio: AudioTrack[]; subtitles: SubtitleTrack[]; chapters: Chapter[] }
export interface Span { start: number; end: number }
export interface Markers { intro: Span | null; credits: Span | null; pending: boolean }
export interface PreviewManifest { interval: number; width: number; height: number; columns: number; rows: number; sheets: number; count: number }
export interface TrailerInfo { local: string | null; youtube: string | null; name: string | null }
export type SubtitleMode = "off" | "forced" | "foreign" | "always";
export interface Prefs {
  audio_language: string | null;
  subtitle_language: string | null;
  subtitle_mode: SubtitleMode;
  subtitle_size: "small" | "medium" | "large";
  quality: Quality;
  autoplay_next: boolean;
  home: HomeShelf[] | null;   // Home's shelves in order (null: the standard ones)
}
export type ShelfId = "continue" | "next_up" | "watchlist" | "recent_movies" | "recent_series" | "recent_music" | "top_rated" | "playlists" | "unseen";
export interface HomeShelf { id: ShelfId; shown: boolean }
/** What's picked in the player: a sound track, subtitles (a track id), a quality. */
export interface Choice { audio: number | null; subtitle: string | null; quality: Quality }

export interface Rating { kind: string; item_id: number; rating: number }   // out of 10
export interface Listed { kind: "movie" | "series"; item_id: number; added_at: string }
export interface Mark { kind: PlayKind; id: number; title?: string; subtitle?: string; poster_url?: string | null; series_id?: number | null }
export interface PlaylistEntry {
  id: number;                 // the entry (for removing and reordering)
  kind: PlayKind; item_id: number;
  parent_id: number | null;   // the series of an episode, the album of a track
  title: string; subtitle: string; poster_url: string | null; duration: number | null;
}
export interface Playlist { id: number; name: string; kind: "video" | "music"; items: number; duration: number; posters: string[]; updated_at: string }
export interface PlaylistDetail extends Playlist { entries: PlaylistEntry[] }
export type NewEntry = Omit<PlaylistEntry, "id">;

export interface Access { libraries: number[] | null; max_level: 1 | 2 | 3 | 4; allow_unrated: boolean; max_quality: Quality }
export interface Person { user_id: number; username: string; role: "admin" | "user"; first_seen: string; last_seen: string; has_password: boolean; explore: boolean; downloads: boolean; access: Access; blocked: number[] }
/** A library, with whether its titles are on the Home screen (Playfish's setting). */
export type PlayfishLibrary = Library & { on_home: boolean };
/** Who may watch a library (null: everyone; admins always may) and whether it's on Home. */
export interface LibrarySettings { library_id: number; users: number[] | null; on_home: boolean }
export interface Transcoder { max_conversions: number; preset: string; crf: number; ahead_minutes: number; previews: boolean; markers: boolean }
export interface Stream {
  key: string; user_id: number; username: string; kind: PlayKind; item_id: number;
  title: string; subtitle: string; poster_url: string | null;
  position: number; duration: number; paused: boolean;
  mode: "direct" | "repackage" | "convert"; summary: string; session: string | null;
  client: string; address: string; started_at: string;
}
export interface NowPlaying {
  streams: Stream[];
  server: { load: [number, number, number]; cpus: number; conversions: number; max_conversions: number; converting_on: string };
}

export interface Profile { id: number; name: string; color: string; has_pin: boolean; main: boolean; access: Access }
export interface NextUp { series_id: number; series_title: string; poster_url: string | null; episode: Episode }

export const api = {
  status: () => get<Status>("/status"),
  setup: (b: SetupRequest) => request<User>("POST", "/setup", b),
  folders: (path: string) => get<Folders>(`/folders?path=${encodeURIComponent(path)}`),
  login: (username: string, password: string) => request<User>("POST", "/auth/login", { username, password }),
  logout: () => request<void>("POST", "/auth/logout"),
  libraries: () => get<PlayfishLibrary[]>("/libraries"),
  movies: () => get<Movie[]>("/movies"),
  series: () => get<Series[]>("/series"),
  artists: () => get<Artist[]>("/artists"),
  movie: (id: number) => get<Movie>(`/movies/${id}`),
  /** What TMDB says about a film or series (Discover's page for it, through Blofish). */
  tmdb: (kind: "movie" | "tv", id: number) => get<DiscoverDetail>(`/${kind === "movie" ? "movies" : "series"}/${id}/tmdb`),
  seriesDetail: (id: number) => get<SeriesDetail>(`/series/${id}`),
  episode: (id: number) => get<Episode>(`/episodes/${id}`),
  artist: (id: number) => get<ArtistDetail>(`/artists/${id}`),
  album: (id: number) => get<AlbumDetail>(`/albums/${id}`),
  audiobooks: () => get<BookEntry[]>("/audiobooks"),
  liveChannels: () => get<{ channels: LiveChannel[]; favourites: string[] }>("/livetv/channels"),
  liveGuide: (ids: string[], from: number, to: number) => get<Record<string, LiveProgram[]>>(`/livetv/guide?ids=${ids.map(encodeURIComponent).join(",")}&from=${from}&to=${to}`),
  liveFavourite: (id: string, on: boolean) => request<void>(on ? "PUT" : "DELETE", `/livetv/favourites/${encodeURIComponent(id)}`),
  liveTvSettings: () => get<LiveTvSettings>("/admin/livetv"),
  setLiveTv: (s: Pick<LiveTvSettings, "pluto" | "plex" | "tubi" | "recordings" | "skip_ads">) => request<LiveTvSettings>("PUT", "/admin/livetv", s),
  liveReminders: () => get<LiveReminder[]>("/livetv/reminders"),
  addReminder: (p: ProgramRef) => request<LiveReminder>("POST", "/livetv/reminders", p),
  removeReminder: (id: number) => request<void>("DELETE", `/livetv/reminders/${id}`),
  recordings: () => get<Recording[]>("/livetv/recordings"),
  recording: (id: number) => get<Recording>(`/livetv/recordings/${id}`),
  addRecording: (p: ProgramRef) => request<Recording>("POST", "/livetv/recordings", p),
  removeRecording: (id: number) => request<void>("DELETE", `/livetv/recordings/${id}`),
  stopRecording: (id: number) => request<Recording>("POST", `/livetv/recordings/${id}/stop`),
  plexLink: () => request<{ id: number; code: string }>("POST", "/admin/livetv/plex"),
  plexLinked: (pin: number) => get<LiveTvSettings>(`/admin/livetv/plex/${pin}`),
  plexUnlink: () => request<LiveTvSettings>("DELETE", "/admin/livetv/plex"),
  audiobook: (id: number) => get<AudiobookDetail>(`/audiobooks/${id}`),
  gpu: () => get<GpuSettings>("/settings/gpu"),
  setGpu: (mode: GpuMode, device: string | null) => request<GpuSettings>("PUT", "/settings/gpu", { mode, device }),
  testGpus: () => request<GpuSettings>("POST", "/settings/gpu/test"),
  setWatched: (watched: boolean, items: Mark[]) => request<void>("PUT", "/watched", { watched, items }),
  hideProgress: (kind: PlayKind, id: number) => request<void>("POST", `/progress/${kind}/${id}/hide`),
  ratings: () => get<Rating[]>("/ratings"),
  rate: (kind: string, id: number, rating: number | null) => request<void>("PUT", `/ratings/${kind}/${id}`, { rating }),
  watchlist: () => get<Listed[]>("/watchlist"),
  addToWatchlist: (kind: "movie" | "series", id: number) => request<void>("PUT", `/watchlist/${kind}/${id}`),
  removeFromWatchlist: (kind: "movie" | "series", id: number) => request<void>("DELETE", `/watchlist/${kind}/${id}`),
  playlists: () => get<Playlist[]>("/playlists"),
  playlist: (id: number) => get<PlaylistDetail>(`/playlists/${id}`),
  createPlaylist: (name: string, kind: "video" | "music", items: NewEntry[]) => request<PlaylistDetail>("POST", "/playlists", { name, kind, items }),
  renamePlaylist: (id: number, name: string) => request<PlaylistDetail>("PUT", `/playlists/${id}`, { name }),
  deletePlaylist: (id: number) => request<void>("DELETE", `/playlists/${id}`),
  addToPlaylist: (id: number, items: NewEntry[]) => request<PlaylistDetail>("POST", `/playlists/${id}/items`, { items }),
  removeFromPlaylist: (id: number, entry: number) => request<PlaylistDetail>("DELETE", `/playlists/${id}/items/${entry}`),
  reorderPlaylist: (id: number, entries: number[]) => request<PlaylistDetail>("PUT", `/playlists/${id}/order`, { entries }),
  profiles: () => get<Profile[]>("/profiles"),
  createProfile: (name: string, access: Access | null) => request<Profile[]>("POST", "/profiles", { name, access }),
  updateProfile: (id: number, b: { name?: string; color?: string; pin?: string; access?: Access }) => request<Profile[]>("PUT", `/profiles/${id}`, b),
  deleteProfile: (id: number) => request<Profile[]>("DELETE", `/profiles/${id}`),
  switchProfile: (id: number, pin: string) => request<void>("POST", `/profiles/${id}/switch`, { pin }),
  nextUp: () => get<NextUp[]>("/next-up"),
  markers: (kind: VideoKind, id: number) => get<Markers>(`/markers/${kind}/${id}`),
  /** The timeline's thumbnails, or null while they're being made. */
  previews: async (kind: VideoKind, id: number): Promise<PreviewManifest | null> => {
    const r = await fetch(`/api/previews/${kind}/${id}`, { credentials: "include" });
    return r.status === 200 ? ((await r.json()) as PreviewManifest) : null;
  },
  trailer: (kind: "movie" | "series", id: number) => get<TrailerInfo>(`/trailer/${kind}/${id}`),
  continueWatching: () => get<Progress[]>("/progress"),
  allProgress: () => get<Progress[]>("/progress/all"),
  progress: (kind: PlayKind, id: number) => get<Progress | null>(`/progress/${kind}/${id}`),
  playback: (kind: VideoKind, id: number, start: number, caps: Caps, choice: Choice) =>
    request<PlaybackInfo>("POST", `/playback/${kind}/${id}`, {
      start,
      caps,
      choice: { audio: choice.audio, subtitle: choice.subtitle?.startsWith("e") ? Number(choice.subtitle.slice(1)) : null, quality: choice.quality },
    }),
  tracks: (kind: VideoKind, id: number) => get<Tracks>(`/tracks/${kind}/${id}`),
  prefs: () => get<Prefs>("/prefs"),
  setPrefs: (p: Prefs) => request<Prefs>("PUT", "/prefs", p),
  stopHls: (session: string) => fetch(`/api/hls/${session}`, { method: "DELETE", credentials: "include", keepalive: true }).catch(() => undefined),
  saveProgress: (kind: PlayKind, id: number, b: SaveProgress) => request<{ stopped: string | null }>("PUT", `/progress/${kind}/${id}`, b),
  people: () => get<Person[]>("/admin/users"),
  addUser: (u: { username: string; password: string; role: "admin" | "user" }) => request<Person[]>("POST", "/admin/users", u),
  editUser: (id: number, u: { username?: string; role?: "admin" | "user"; password?: string; explore?: boolean; downloads?: boolean }) => request<Person[]>("PUT", `/admin/users/${id}`, u),
  removeUser: (id: number) => request<Person[]>("DELETE", `/admin/users/${id}`),
  changePassword: (current: string, next: string) => request<void>("PUT", "/account/password", { current, new: next }),
  setAccess: (id: number, a: Access) => request<Access>("PUT", `/admin/users/${id}/access`, a),
  librarySettings: () => get<LibrarySettings[]>("/admin/libraries"),
  setLibrarySettings: (l: LibrarySettings) => request<LibrarySettings>("PUT", `/admin/libraries/${l.library_id}`, l),
  source: () => get<SourceInfo>("/admin/source"),
  setTmdb: (t: { api_key?: string; region: string }) => request<SourceInfo>("PUT", "/admin/source/tmdb", t),
  setBlofishKey: (api_key: string) => request<{ kind: "read" | "service" }>("PUT", "/admin/source/blofish-key", { api_key }),
  mediaLibraries: () => get<MediaLibrary[]>("/admin/media-libraries"),
  addMediaLibrary: (l: Omit<MediaLibrary, "id">) => request<MediaLibrary[]>("POST", "/admin/media-libraries", l),
  editMediaLibrary: (l: MediaLibrary) => request<MediaLibrary[]>("PUT", `/admin/media-libraries/${l.id}`, l),
  removeMediaLibrary: (id: number) => request<MediaLibrary[]>("DELETE", `/admin/media-libraries/${id}`),
  scan: () => request<void>("POST", "/admin/scan"),
  transcoder: () => get<Transcoder>("/admin/transcoder"),
  setTranscoder: (t: Transcoder) => request<Transcoder>("PUT", "/admin/transcoder", t),
  nowPlaying: () => get<NowPlaying>("/admin/playing"),
  stopStream: (key: string) => request<NowPlaying>("POST", `/admin/playing/${encodeURIComponent(key)}/stop`),
};

export const streamUrl = {
  movie: (id: number) => `/api/stream/movie/${id}`,
  episode: (id: number) => `/api/stream/episode/${id}`,
  track: (album: number, track: number) => `/api/stream/track/${album}/${track}`,
  audiobook: (id: number, part: number) => `/api/stream/audiobook/${id}/${part}`,
};
