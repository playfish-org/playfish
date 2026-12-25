import type { AlbumDetail, Artist, ArtistDetail, Episode, Library, Movie, Series, SeriesDetail } from "../src/api/types";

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

export interface User { user_id: number; username: string; role: "admin" | "user" }
export interface Status {
  configured: boolean;
  user: User | null;
  blofish_url: string;
  library_updated_at: string | null;
  library_error: string | null;
}
export type PlayKind = "movie" | "episode" | "track";
export interface Progress {
  kind: PlayKind; item_id: number; position: number; duration: number; watched: boolean;
  title: string; subtitle: string; poster_url: string | null; series_id: number | null; updated_at: string;
}
export interface SaveProgress { position: number; duration: number; title?: string; subtitle?: string; poster_url?: string | null; series_id?: number | null }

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

export const api = {
  status: () => get<Status>("/status"),
  setup: (b: { blofish_url: string; api_key: string; username: string; password: string }) => request<User>("POST", "/setup", b),
  login: (username: string, password: string) => request<User>("POST", "/auth/login", { username, password }),
  logout: () => request<void>("POST", "/auth/logout"),
  libraries: () => get<Library[]>("/libraries"),
  movies: () => get<Movie[]>("/movies"),
  series: () => get<Series[]>("/series"),
  artists: () => get<Artist[]>("/artists"),
  movie: (id: number) => get<Movie>(`/movies/${id}`),
  seriesDetail: (id: number) => get<SeriesDetail>(`/series/${id}`),
  episode: (id: number) => get<Episode>(`/episodes/${id}`),
  artist: (id: number) => get<ArtistDetail>(`/artists/${id}`),
  album: (id: number) => get<AlbumDetail>(`/albums/${id}`),
  continueWatching: () => get<Progress[]>("/progress"),
  allProgress: () => get<Progress[]>("/progress/all"),
  progress: (kind: PlayKind, id: number) => get<Progress | null>(`/progress/${kind}/${id}`),
  playback: (kind: "movie" | "episode", id: number, start: number, caps: Caps) => request<PlaybackInfo>("POST", `/playback/${kind}/${id}`, { start, caps }),
  stopHls: (session: string) => fetch(`/api/hls/${session}`, { method: "DELETE", credentials: "include", keepalive: true }).catch(() => undefined),
  saveProgress: (kind: PlayKind, id: number, b: SaveProgress) => request<void>("PUT", `/progress/${kind}/${id}`, b),
};

export const streamUrl = {
  movie: (id: number) => `/api/stream/movie/${id}`,
  episode: (id: number) => `/api/stream/episode/${id}`,
  track: (album: number, track: number) => `/api/stream/track/${album}/${track}`,
};
