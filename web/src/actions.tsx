// web/src/actions.tsx
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Buttons and menus for titles: watched, watchlist, playlists, ratings, trailers.

import { useEffect, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { api, type Mark, type NewEntry, type Playlist } from "./api";
import { Modal } from "@libfish/web/components/ui";

/** Refreshes everything watch state touches. */
export function useRefreshState() {
  const qc = useQueryClient();
  return () => {
    void qc.invalidateQueries({ queryKey: ["progress"] });
    void qc.invalidateQueries({ queryKey: ["ratings"] });
    void qc.invalidateQueries({ queryKey: ["watchlist"] });
    void qc.invalidateQueries({ queryKey: ["playlists"] });
  };
}

/** Someone's ratings, by "kind:id" (out of 10). */
export function useRatings() {
  const q = useQuery({ queryKey: ["ratings"], queryFn: api.ratings });
  return new Map((q.data ?? []).map((r) => [`${r.kind}:${r.item_id}`, r.rating]));
}

/** What's on someone's watchlist, as "kind:id". */
export function useWatchlist() {
  const q = useQuery({ queryKey: ["watchlist"], queryFn: api.watchlist });
  return { list: q.data ?? [], has: new Set((q.data ?? []).map((w) => `${w.kind}:${w.item_id}`)) };
}

/** Five stars in halves: a click on a star's left half gives half of it. Clicking the rating it has clears it. */
export function Stars({ kind, id, rating }: { kind: string; id: number; rating: number | undefined }) {
  const refresh = useRefreshState();
  const [hover, setHover] = useState<number | null>(null);
  const shown = hover ?? rating ?? 0;
  const pick = async (r: number) => {
    await api.rate(kind, id, r === rating ? null : r);
    refresh();
  };
  return (
    <span className="pf-stars" onMouseLeave={() => setHover(null)} title={rating ? `Your rating: ${rating / 2} of 5 (click it again to clear)` : "Rate it"}>
      {[1, 2, 3, 4, 5].map((n) => {
        const fill = shown >= n * 2 ? "full" : shown === n * 2 - 1 ? "half" : "empty";
        return (
          <span key={n} className={`pf-star ${fill}`}>
            <button aria-label={`${n - 0.5} stars`} onMouseEnter={() => setHover(n * 2 - 1)} onClick={() => void pick(n * 2 - 1)} />
            <button aria-label={`${n} stars`} onMouseEnter={() => setHover(n * 2)} onClick={() => void pick(n * 2)} />
          </span>
        );
      })}
    </span>
  );
}

/** Marks things watched or unwatched. */
export function WatchedButton({ watched, items, label }: { watched: boolean; items: Mark[]; label?: [string, string] }) {
  const refresh = useRefreshState();
  const [busy, setBusy] = useState(false);
  const [on, off] = label ?? ["Mark watched", "Mark unwatched"];
  return (
    <button
      className="btn"
      disabled={busy || items.length === 0}
      onClick={async () => {
        setBusy(true);
        try {
          await api.setWatched(!watched, items);
          refresh();
        } finally {
          setBusy(false);
        }
      }}
    >
      {watched ? `↺ ${off}` : `✓ ${on}`}
    </button>
  );
}

export function WatchlistButton({ kind, id, listed }: { kind: "movie" | "series"; id: number; listed: boolean }) {
  const refresh = useRefreshState();
  return (
    <button
      className={listed ? "btn on" : "btn"}
      title={listed ? "On your watchlist" : "Save it for later"}
      onClick={async () => {
        await (listed ? api.removeFromWatchlist(kind, id) : api.addToWatchlist(kind, id));
        refresh();
      }}
    >
      {listed ? "★ On watchlist" : "☆ Watchlist"}
    </button>
  );
}

/** A small menu next to a button. */
export function Popover({ label, className, children, title }: { label: React.ReactNode; className?: string; title?: string; children: (close: () => void) => React.ReactNode }) {
  const [open, setOpen] = useState(false);
  const box = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    if (!open) return;
    const away = (e: MouseEvent) => !box.current?.contains(e.target as Node) && setOpen(false);
    // Escape (and a TV remote's Back) closes it, back to its button.
    const key = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      setOpen(false);
      box.current?.querySelector<HTMLElement>(":scope > button")?.focus();
    };
    document.addEventListener("mousedown", away);
    document.addEventListener("keydown", key);
    return () => {
      document.removeEventListener("mousedown", away);
      document.removeEventListener("keydown", key);
    };
  }, [open]);
  return (
    // Closes when the focus moves out of it (with a remote's arrows, or Tab).
    <span className="pf-pop" ref={box} onBlur={(e) => !box.current?.contains(e.relatedTarget as Node | null) && setOpen(false)}>
      <button className={className ?? "btn"} title={title} aria-expanded={open} onClick={() => setOpen((o) => !o)}>
        {label}
      </button>
      {open && <div className="pf-pop-menu">{children(() => setOpen(false))}</div>}
    </span>
  );
}

/** "Add to playlist": an existing playlist of the right kind, or a new one. */
export function AddToPlaylist({ kind, items, label = "+ Playlist", className }: { kind: "video" | "music"; items: () => NewEntry[]; label?: string; className?: string }) {
  const q = useQuery({ queryKey: ["playlists"], queryFn: api.playlists });
  const refresh = useRefreshState();
  const [done, setDone] = useState<string | null>(null);
  const add = async (p: Playlist | null, close: () => void) => {
    const entries = items();
    if (!entries.length) return;
    if (p) {
      await api.addToPlaylist(p.id, entries);
      setDone(p.name);
    } else {
      const name = window.prompt("Name the new playlist")?.trim();
      if (!name) return;
      await api.createPlaylist(name, kind, entries);
      setDone(name);
    }
    refresh();
    close();
    window.setTimeout(() => setDone(null), 2500);
  };
  const mine = (q.data ?? []).filter((p) => p.kind === kind);
  return (
    <Popover label={done ? `✓ Added to ${done}` : label} className={className} title="Add to a playlist">
      {(close) => (
        <>
          {mine.map((p) => (
            <button key={p.id} onClick={() => void add(p, close)}>
              {p.name} <span className="muted small">· {p.items}</span>
            </button>
          ))}
          <button onClick={() => void add(null, close)}>＋ New playlist…</button>
        </>
      )}
    </Popover>
  );
}

/** "Trailer": a trailer file beside the movie, else the one on YouTube (from TMDB). */
export function TrailerButton({ kind, id, title }: { kind: "movie" | "series"; id: number; title: string }) {
  const q = useQuery({ queryKey: ["trailer", kind, id], queryFn: () => api.trailer(kind, id), staleTime: 3_600_000, retry: false });
  const [open, setOpen] = useState(false);
  const t = q.data;
  if (!t || (!t.local && !t.youtube)) return null;
  return (
    <>
      <button className="btn" onClick={() => setOpen(true)}>
        ▶ Trailer
      </button>
      {open && (
        <Modal
          title={`${title} – ${t.local ? "Trailer" : (t.name ?? "Trailer")}`}
          onClose={() => setOpen(false)}
          wide
          footer={
            t.youtube && !t.local ? (
              <a className="btn" href={`https://www.youtube.com/watch?v=${encodeURIComponent(t.youtube)}`} target="_blank" rel="noreferrer">
                Watch on YouTube ↗
              </a>
            ) : undefined
          }
        >
          {t.local ? (
            <video className="pf-trailer" src={t.local} controls autoPlay />
          ) : (
            <iframe
              className="pf-trailer"
              src={`https://www.youtube-nocookie.com/embed/${encodeURIComponent(t.youtube!)}?autoplay=1&rel=0`}
              title={`${title}: trailer`}
              allow="autoplay; encrypted-media; picture-in-picture; fullscreen"
              allowFullScreen
            />
          )}
        </Modal>
      )}
    </>
  );
}
