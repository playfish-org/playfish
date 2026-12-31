// web/src/shared.tsx
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Pieces shared by Playfish's pages: cards, progress bars, the logo and helpers.

import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router";
import type { Artist, BookEntry, Movie, Series } from "@libfish/web/api/types";
import { Poster } from "@libfish/web/components/ui";
import { img } from "@libfish/web/lib/images";
import { titleSort } from "@libfish/web/lib/listView";
import { api, type Access, type PlayKind, type Progress } from "./api";

export const STATUS_KEY = ["status"];

/** An admin (on their main profile) of a Playfish that plays Blofish's library: Blofish's buttons
 *  and pages are theirs. */
export function useBlofishAdmin(): boolean {
  const s = useQuery({ queryKey: STATUS_KEY, queryFn: api.status, staleTime: Infinity });
  return s.data?.source === "blofish" && s.data.user?.role === "admin";
}

/** For such an admin: a title's page in Blofish (search for a release, rename, delete, monitor).
 *  `path` is Blofish's: "/movies/3", "/tv/5", "/music/artist/7". */
export function ManageInBlofish({ path }: { path: string }) {
  if (!useBlofishAdmin()) return null;
  return (
    <Link className="btn" to={`/blofish${path}`} title="Its page in Blofish: search for a release, rename, delete, monitor">
      Manage in Blofish
    </Link>
  );
}

/** Whether the TV layout is on (Preferences → This device; on by itself on TVs). */
export const tvLayout = () => document.documentElement.classList.contains("tv");

/**
 * An empty picture for a video until its first frame: without one, Android's web view shows its
 * own placeholder (a grey play button on white).
 */
export const NO_POSTER = "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7";

/** Age limits: the highest level someone may watch, its name and what it allows. */
export const LEVELS: [Access["max_level"], string, string][] = [
  [4, "Everything", "No age limit"],
  [3, "Teens", "Up to PG-13 / TV-14 (ages up to 15)"],
  [2, "Older kids", "Up to PG / TV-PG (ages up to 11)"],
  [1, "Little kids", "G, TV-Y and TV-G only (ages up to 6)"],
];

/** Library kinds Playfish can play so far. */
export const playable = (kind: string) => kind === "movie" || kind === "tv" || kind === "music" || kind === "audiobook";

/** Playfish's mark: a play triangle with a fish's tail. */
export function PlayfishMark({ size = 30 }: { size?: number }) {
  return (
    <svg viewBox="0 0 32 32" width={size} height={size} aria-hidden className="playfish-mark">
      <path d="M8 6.5c0-1.2 1.3-1.9 2.3-1.3l15.6 9.5c1 .6 1 2 0 2.6L10.3 26.8c-1 .6-2.3-.1-2.3-1.3z" fill="var(--accent)" />
      <path d="M8 11 2.6 7.6c-.5-.3-1.1.1-1 .7L2.8 16l-1.2 7.7c-.1.6.5 1 1 .7L8 21z" fill="var(--accent)" opacity=".55" />
      <circle cx="17" cy="14.2" r="1.6" fill="var(--bg, #0b0f14)" />
    </svg>
  );
}

/** "1:02:03" or "4:05". */
export function clock(seconds: number): string {
  const s = Math.max(0, Math.floor(seconds));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const ss = String(s % 60).padStart(2, "0");
  return h ? `${h}:${String(m).padStart(2, "0")}:${ss}` : `${m}:${ss}`;
}

/** Someone's progress in everything, by "kind:id". */
export function useProgress() {
  const q = useQuery({ queryKey: ["progress", "all"], queryFn: api.allProgress });
  const map = new Map<string, Progress>();
  for (const p of q.data ?? []) map.set(`${p.kind}:${p.item_id}`, p);
  return map;
}

/** Watched episodes per series, from someone's progress. */
export function watchedEpisodes(map: Map<string, Progress>): Map<number, number> {
  const out = new Map<number, number>();
  for (const p of map.values()) if (p.kind === "episode" && p.watched && p.series_id) out.set(p.series_id, (out.get(p.series_id) ?? 0) + 1);
  return out;
}

export function progressOf(map: Map<string, Progress>, kind: PlayKind, id: number): Progress | undefined {
  return map.get(`${kind}:${id}`);
}

/** A thin bar across the bottom of a poster: how far along. */
export function ProgressBar({ p }: { p?: Progress }) {
  if (!p || p.watched || p.duration <= 0) return null;
  return (
    <div className="pf-progress">
      <div style={{ width: `${Math.min(100, (p.position / p.duration) * 100)}%` }} />
    </div>
  );
}

export function WatchedTick({ p }: { p?: Progress }) {
  if (!p?.watched) return null;
  return (
    <span className="pf-watched" title="Watched" aria-label="Watched">
      ✓
    </span>
  );
}

/** A wide card (the backdrop, with the title on it), for Continue watching and Next up on a TV, and episodes. */
export function WideCard({ to, art, title, sub, p, feature, children }: { to: string; art: string | null; title: string; sub: string; p?: Progress; feature?: string; children?: React.ReactNode }) {
  const src = img(art, 640);
  return (
    <Link to={to} className="media-card pf-wide" data-feature={feature}>
      <div className="media-card-poster pf-wide-art">
        {src ? <img src={src} alt={title} loading="lazy" decoding="async" onLoad={(e) => e.currentTarget.classList.add("loaded")} /> : <div className="poster-empty" />}
        <div className="pf-wide-text">
          <strong>{title}</strong>
          <span>{sub}</span>
        </div>
        <ProgressBar p={p} />
        {children}
      </div>
    </Link>
  );
}

/** `feature`: what Home's TV banner shows while this card has the focus (a key into its list). */
export function MovieCard({ m, p, feature }: { m: Movie; p?: Progress; feature?: string }) {
  return (
    <Link to={`/movie/${m.id}`} className="media-card" data-feature={feature}>
      <div className="media-card-poster">
        <Poster url={m.poster_url} title={m.title} kind="movie" />
        <WatchedTick p={p} />
        <ProgressBar p={p} />
      </div>
      <div className="media-card-meta">
        <div className="media-card-title" title={m.title}>
          {m.title}
        </div>
        <div className="media-card-sub">
          <span className="muted small">{m.year ?? ""}</span>
        </div>
      </div>
    </Link>
  );
}

/** A series' poster; `watched`: how many of its episodes someone has watched. */
export function SeriesCard({ s, watched, feature }: { s: Series; watched?: number; feature?: string }) {
  const left = watched === undefined ? 0 : Math.max(0, s.episode_file_count - watched);
  return (
    <Link to={`/series/${s.id}`} className="media-card" data-feature={feature}>
      <div className="media-card-poster">
        <Poster url={s.poster_url} title={s.title} kind="tv" />
        {watched !== undefined && watched > 0 && left === 0 ? (
          <span className="pf-watched" title="All watched" aria-label="All watched">
            ✓
          </span>
        ) : (
          watched !== undefined && watched > 0 && (
            <span className="pf-count" title={`${left} episode${left === 1 ? "" : "s"} left to watch`}>
              {left}
            </span>
          )
        )}
      </div>
      <div className="media-card-meta">
        <div className="media-card-title" title={s.title}>
          {s.title}
        </div>
        <div className="media-card-sub">
          <span className="muted small">
            {s.year ?? ""} · {s.episode_file_count} episode{s.episode_file_count === 1 ? "" : "s"}
          </span>
        </div>
      </div>
    </Link>
  );
}

/** How long, in words: "3 h 12 min", "45 min". */
export function length(seconds: number): string {
  const m = Math.max(0, Math.round(seconds / 60));
  const h = Math.floor(m / 60);
  return h ? `${h} h ${m % 60} min` : `${m} min`;
}

/** An audiobook's cover; under it, its author and how far someone has got (or its place in its series). */
export function AudiobookCard({ b, p, feature }: { b: BookEntry; p?: Progress; feature?: string }) {
  const where = p?.watched ? "Finished" : p && p.duration > 0 ? `${length(p.duration - p.position)} left` : b.series ? `${b.series}${b.series_position ? ` #${b.series_position}` : ""}` : (b.year ?? "");
  return (
    <Link to={`/audiobook/${b.id}`} className="media-card" data-feature={feature}>
      <div className="media-card-poster">
        <Poster url={b.cover_url} title={b.title} kind="audiobook" className="poster-square" />
        <WatchedTick p={p} />
        <ProgressBar p={p} />
      </div>
      <div className="media-card-meta">
        <div className="media-card-title" title={b.title}>
          {b.title}
        </div>
        <div className="media-card-sub pf-book-sub">
          <span className="small">{b.author_name}</span>
          <span className="muted small">{where}</span>
        </div>
      </div>
    </Link>
  );
}

/** A book's place in its series, to sort by: "dune 0002 title" ("2.5" stays 0002.5). */
export function seriesOrder(b: BookEntry): string | null {
  if (!b.series) return null;
  const pos = b.series_position?.trim() ?? "";
  const n = /^(\d+)(.*)$/.exec(pos);
  return `${b.series.toLowerCase()} ${n ? n[1].padStart(4, "0") + n[2] : pos || "9999"} ${titleSort(b.title)}`;
}

/** Where a series of audiobooks opens. */
export const audiobookSeriesPath = (series: string) => `/audiobooks/series/${encodeURIComponent(series)}`;

/** The authors of some books, by how many each wrote: "Ann Ames", "Ann Ames & Zed Zulu", "Ann Ames & others". */
export function authorsOf(books: BookEntry[]): string {
  const n = new Map<string, number>();
  for (const b of books) n.set(b.author_name, (n.get(b.author_name) ?? 0) + 1);
  const names = [...n.entries()].sort((a, b) => b[1] - a[1]).map(([a]) => a);
  return names.length > 2 ? `${names[0]} & others` : names.join(" & ");
}

/**
 * A series of audiobooks as one card (books in series order): the first book's cover, how many
 * books, and how many are left once someone has started.
 */
export function AudiobookSeriesCard({ series, books, progress }: { series: string; books: BookEntry[]; progress: Map<string, Progress> }) {
  const ps = books.map((b) => progressOf(progress, "audiobook", b.id));
  const finished = ps.filter((p) => p?.watched).length;
  const started = ps.some((p) => p);
  const left = books.length - finished;
  return (
    <Link to={audiobookSeriesPath(series)} className="media-card pf-book-series">
      <div className="media-card-poster">
        <Poster url={books[0].cover_url} title={series} kind="audiobook" className="poster-square" />
        {started && left === 0 ? (
          <span className="pf-watched" title="All finished" aria-label="All finished">
            ✓
          </span>
        ) : (
          started && (
            <span className="pf-count" title={`${left} book${left === 1 ? "" : "s"} left to listen to`}>
              {left}
            </span>
          )
        )}
      </div>
      <div className="media-card-meta">
        <div className="media-card-title" title={series}>
          {series}
        </div>
        <div className="media-card-sub pf-book-sub">
          <span className="small">{authorsOf(books)}</span>
          <span className="muted small">
            {books.length} books{started && finished > 0 && left > 0 ? ` · ${finished} finished` : ""}
          </span>
        </div>
      </div>
    </Link>
  );
}

export function ArtistCard({ a, feature }: { a: Artist; feature?: string }) {
  return (
    <Link to={`/artist/${a.id}`} className="media-card" data-feature={feature}>
      <div className="media-card-poster">
        <Poster url={a.image_url} title={a.name} kind="music" className="poster-square" />
      </div>
      <div className="media-card-meta">
        <div className="media-card-title" title={a.name}>
          {a.name}
        </div>
        <div className="media-card-sub">
          <span className="muted small">
            {a.album_file_count} album{a.album_file_count === 1 ? "" : "s"}
          </span>
        </div>
      </div>
    </Link>
  );
}
