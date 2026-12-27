// web/src/watchNext.ts
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Hands Continue watching to the Android TV app for the TV's home screen.

import { useEffect } from "react";
import type { Movie, Series } from "@libfish/web/api/types";
import { episodeCode } from "@libfish/web/lib/format";
import type { NextUp, Progress } from "./api";
import { bridge } from "./tv";

/**
 * Continue watching and Next up on the TV's own home screen (Google TV's "Continue watching" row,
 * Android TV's "Play next"): Home hands them to the Android TV app, which lists them with the
 * system. Picking one opens Playfish straight into the player.
 *
 * The pictures must be ones the TV's home screen can fetch by itself (it isn't signed in to
 * Playfish), so they're the image host's own addresses, not Playfish's copies.
 */
export interface WatchNextItem {
  id: string; // "movie:12", "episode:345" (the same item is replaced, not added again)
  kind: "movie" | "episode";
  title: string;
  subtitle: string;
  image: string | null;
  path: string; // where in Playfish it opens
  position: number; // seconds
  duration: number; // seconds (0: not known)
  updated: number; // ms since 1970
  next: boolean; // Next up (not started) rather than Continue watching
}

const publicUrl = (u: string | null | undefined) => (u && /^https:\/\//.test(u) ? u : null);

export function useWatchNext(cont: Progress[] | undefined, nextUp: NextUp[] | undefined, movies: Movie[] | undefined, series: Series[] | undefined) {
  useEffect(() => {
    const tv = bridge();
    if (!tv?.watchNext || !cont) return;
    const seriesById = new Map((series ?? []).map((s) => [s.id, s]));
    const movieById = new Map((movies ?? []).map((m) => [m.id, m]));
    const items: WatchNextItem[] = [];
    for (const p of cont) {
      if (p.kind !== "movie" && p.kind !== "episode") continue;
      const s = p.series_id ? seriesById.get(p.series_id) : undefined;
      const m = p.kind === "movie" ? movieById.get(p.item_id) : undefined;
      items.push({
        id: `${p.kind}:${p.item_id}`,
        kind: p.kind,
        title: p.title,
        subtitle: p.subtitle,
        image: publicUrl(s?.backdrop_url ?? m?.backdrop_url) ?? publicUrl(p.poster_url),
        path: p.kind === "episode" ? `/play/episode/${p.item_id}?series=${p.series_id ?? ""}` : `/play/movie/${p.item_id}`,
        position: p.position,
        duration: p.duration,
        updated: Date.parse(p.updated_at) || Date.now(),
        next: false,
      });
    }
    const now = Date.now();
    (nextUp ?? []).forEach((n, i) => {
      if (items.some((x) => x.id === `episode:${n.episode.id}`)) return;
      const s = seriesById.get(n.series_id);
      items.push({
        id: `episode:${n.episode.id}`,
        kind: "episode",
        title: n.series_title,
        subtitle: `${episodeCode(n.episode.season, n.episode.episode)} · ${n.episode.title}`,
        image: publicUrl(n.episode.still_url) ?? publicUrl(s?.backdrop_url) ?? publicUrl(n.poster_url),
        path: `/play/episode/${n.episode.id}?series=${n.series_id}`,
        position: 0,
        duration: 0,
        updated: now - (i + 1) * 60_000,
        next: true,
      });
    });
    tv.watchNext(JSON.stringify(items.slice(0, 20)));
  }, [cont, nextUp, movies, series]);
}
