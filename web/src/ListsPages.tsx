// web/src/ListsPages.tsx
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// The watchlist and playlist pages.

import { useState } from "react";
import { Link, useNavigate, useParams } from "react-router";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { EmptyState, ErrorState, Loading, PageHeader, Poster } from "@libfish/web/components/ui";
import { img } from "@libfish/web/lib/images";
import { api, streamUrl, type PlaylistDetail, type PlaylistEntry } from "./api";
import { useRefreshState, useWatchlist } from "./actions";
import { clock, MovieCard, SeriesCard, progressOf, useProgress } from "./shared";

export function WatchlistPage() {
  const { list } = useWatchlist();
  const movies = useQuery({ queryKey: ["movies"], queryFn: api.movies });
  const series = useQuery({ queryKey: ["series"], queryFn: api.series });
  const progress = useProgress();
  if (movies.isPending || series.isPending) return <Loading />;
  const byId = { movie: new Map((movies.data ?? []).map((m) => [m.id, m])), series: new Map((series.data ?? []).map((s) => [s.id, s])) };
  return (
    <div className="page">
      <PageHeader title="Watchlist" subtitle="What you saved for later, newest first" />
      {list.length === 0 ? (
        <EmptyState title="Nothing saved yet" hint="Use ☆ Watchlist on a movie or a series." icon="☆" />
      ) : (
        <div className="poster-grid">
          {list.map((w) => {
            if (w.kind === "movie") {
              const m = byId.movie.get(w.item_id);
              return m && <MovieCard key={`m${m.id}`} m={m} p={progressOf(progress, "movie", m.id)} />;
            }
            const s = byId.series.get(w.item_id);
            return s && <SeriesCard key={`s${s.id}`} s={s} />;
          })}
        </div>
      )}
    </div>
  );
}

/** A playlist's picture: up to four posters. */
function Collage({ posters, title }: { posters: string[]; title: string }) {
  if (posters.length < 4) return <Poster url={posters[0] ?? null} title={title} className="poster-square" />;
  return (
    <div className="pf-collage" aria-label={title}>
      {posters.slice(0, 4).map((u) => (
        <img key={u} src={img(u, 200) ?? undefined} alt="" loading="lazy" />
      ))}
    </div>
  );
}

export function PlaylistsPage() {
  const q = useQuery({ queryKey: ["playlists"], queryFn: api.playlists });
  const refresh = useRefreshState();
  const navigate = useNavigate();
  const create = async (kind: "video" | "music") => {
    const name = window.prompt(kind === "video" ? "Name the new video playlist" : "Name the new music playlist")?.trim();
    if (!name) return;
    const p = await api.createPlaylist(name, kind, []);
    refresh();
    navigate(`/playlist/${p.id}`);
  };
  return (
    <div className="page">
      <PageHeader
        title="Playlists"
        actions={
          <>
            <button className="btn" onClick={() => void create("video")}>
              ＋ Video playlist
            </button>
            <button className="btn" onClick={() => void create("music")}>
              ＋ Music playlist
            </button>
          </>
        }
      />
      {q.isPending ? (
        <Loading />
      ) : !q.data?.length ? (
        <EmptyState title="No playlists yet" hint="Use + Playlist on a movie, a season, an episode, an album or a track." icon="≡" />
      ) : (
        <div className="poster-grid">
          {q.data.map((p) => (
            <Link key={p.id} to={`/playlist/${p.id}`} className="media-card">
              <div className="media-card-poster">
                <Collage posters={p.posters} title={p.name} />
              </div>
              <div className="media-card-meta">
                <div className="media-card-title">{p.name}</div>
                <div className="media-card-sub">
                  <span className="muted small">
                    {p.kind === "music" ? "♫" : "▶"} {p.items} item{p.items === 1 ? "" : "s"}
                    {p.duration > 0 && ` · ${clock(p.duration)}`}
                  </span>
                </div>
              </div>
            </Link>
          ))}
        </div>
      )}
    </div>
  );
}

/** Where an entry plays: video in the player (carrying on through the playlist), music here. */
export function entryLink(playlist: number, e: PlaylistEntry, pos: number): string {
  const series = e.kind === "episode" && e.parent_id ? `&series=${e.parent_id}` : "";
  return `/play/${e.kind}/${e.item_id}?playlist=${playlist}&pos=${pos}${series}`;
}

export function PlaylistPage() {
  const id = Number(useParams().id);
  const qc = useQueryClient();
  const refresh = useRefreshState();
  const navigate = useNavigate();
  const q = useQuery({ queryKey: ["playlist", id], queryFn: () => api.playlist(id) });
  const progress = useProgress();
  const [current, setCurrent] = useState<number | null>(null);
  if (q.isPending) return <Loading />;
  if (q.isError) return <ErrorState error={q.error} retry={() => void q.refetch()} />;
  const p = q.data;
  const update = (d: PlaylistDetail) => {
    qc.setQueryData(["playlist", id], d);
    refresh();
  };
  const move = async (from: number, to: number) => {
    const order = p.entries.map((e) => e.id);
    const [x] = order.splice(from, 1);
    order.splice(to, 0, x);
    update(await api.reorderPlaylist(id, order));
  };
  const playing = current === null ? undefined : p.entries[current];
  return (
    <div className="page">
      <PageHeader
        title={p.name}
        subtitle={`${p.kind === "music" ? "Music" : "Video"} playlist · ${p.items} item${p.items === 1 ? "" : "s"}${p.duration > 0 ? ` · ${clock(p.duration)}` : ""}`}
        actions={
          <>
            {p.entries.length > 0 &&
              (p.kind === "video" ? (
                <Link to={entryLink(id, p.entries[0], 0)} className="btn btn-primary">
                  ▶ Play all
                </Link>
              ) : (
                <button className="btn btn-primary" onClick={() => setCurrent(0)}>
                  ▶ Play all
                </button>
              ))}
            <button
              className="btn"
              onClick={async () => {
                const name = window.prompt("Rename the playlist", p.name)?.trim();
                if (name) update(await api.renamePlaylist(id, name));
              }}
            >
              Rename
            </button>
            <button
              className="btn"
              onClick={async () => {
                if (!window.confirm(`Delete the playlist “${p.name}”? What's in it stays in the library.`)) return;
                await api.deletePlaylist(id);
                refresh();
                navigate("/playlists");
              }}
            >
              Delete
            </button>
          </>
        }
      />
      {p.entries.length === 0 ? (
        <EmptyState title="Empty" hint={p.kind === "music" ? "Add albums or tracks with + Playlist." : "Add movies, seasons or episodes with + Playlist."} icon="≡" />
      ) : (
        <ol className="pf-playlist">
          {p.entries.map((e, i) => {
            const watched = e.kind !== "track" && progressOf(progress, e.kind, e.item_id)?.watched;
            const body = (
              <>
                <span className="pf-pl-no">{i === current ? "▶" : i + 1}</span>
                <Poster url={e.poster_url} title={e.title} width={100} className={e.kind === "track" ? "pf-pl-art poster-square" : "pf-pl-art"} />
                <span className="pf-pl-main">
                  <strong>{e.title}</strong>
                  <span className="muted small">{e.subtitle}</span>
                </span>
                <span className="muted small">{watched ? "✓ Watched" : e.duration ? clock(e.duration) : ""}</span>
              </>
            );
            return (
              <li key={e.id} className={i === current ? "playing" : undefined}>
                {p.kind === "video" ? (
                  <Link to={entryLink(id, e, i)} className="pf-pl-row">
                    {body}
                  </Link>
                ) : (
                  <button className="pf-pl-row" onClick={() => setCurrent(i)}>
                    {body}
                  </button>
                )}
                <span className="pf-pl-tools">
                  <button className="icon-btn" disabled={i === 0} onClick={() => void move(i, i - 1)} aria-label="Move up">
                    ↑
                  </button>
                  <button className="icon-btn" disabled={i === p.entries.length - 1} onClick={() => void move(i, i + 1)} aria-label="Move down">
                    ↓
                  </button>
                  <button className="icon-btn" onClick={async () => update(await api.removeFromPlaylist(id, e.id))} aria-label="Remove">
                    ✕
                  </button>
                </span>
              </li>
            );
          })}
        </ol>
      )}
      {playing && playing.kind === "track" && playing.parent_id && (
        <div className="pf-audio-bar">
          <div className="pf-audio-now">
            <strong>{playing.title}</strong>
            <span className="muted small">{playing.subtitle}</span>
          </div>
          <audio
            key={playing.id}
            src={streamUrl.track(playing.parent_id, playing.item_id)}
            controls
            autoPlay
            onEnded={() => setCurrent((c) => (c !== null && c + 1 < p.entries.length ? c + 1 : null))}
          />
          <button className="icon-btn" onClick={() => setCurrent(null)} aria-label="Stop">
            ✕
          </button>
        </div>
      )}
    </div>
  );
}
