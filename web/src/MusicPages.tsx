// web/src/MusicPages.tsx
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Artist and album pages.

import { useState } from "react";
import { Link, useParams } from "react-router";
import { useQuery } from "@tanstack/react-query";
import type { Track } from "@libfish/web/api/types";
import MediaHero from "@libfish/web/components/MediaHero";
import { ErrorState, Loading, Poster } from "@libfish/web/components/ui";
import { api, streamUrl } from "./api";
import { clock, ManageInBlofish } from "./shared";
import { AddToPlaylist, Stars, useRatings } from "./actions";
import type { NewEntry } from "./api";

export function ArtistPage() {
  const id = Number(useParams().id);
  const artist = useQuery({ queryKey: ["artist", id], queryFn: () => api.artist(id) });
  if (artist.isPending) return <Loading />;
  if (artist.isError) return <ErrorState error={artist.error} retry={() => void artist.refetch()} />;
  const a = artist.data;
  const albums = a.albums.filter((al) => al.track_file_count > 0).sort((x, y) => (y.release_date ?? "").localeCompare(x.release_date ?? ""));
  return (
    <MediaHero title={a.name} year={null} posterUrl={a.image_url} backdropUrl={a.backdrop_url} kind="music" square facts={a.genres.slice(0, 5).join(", ")}>
      {a.overview && <p className="overview">{a.overview}</p>}
      <div className="pf-row-buttons">
        <ManageInBlofish path={`/music/artist/${a.id}`} />
      </div>
      <div className="poster-grid pf-albums">
        {albums.map((al) => (
          <Link key={al.id} to={`/album/${al.id}`} className="media-card">
            <div className="media-card-poster">
              <Poster url={al.cover_url} title={al.title} kind="music" className="poster-square" />
            </div>
            <div className="media-card-meta">
              <div className="media-card-title" title={al.title}>
                {al.title}
              </div>
              <div className="media-card-sub">
                <span className="muted small">
                  {al.year ?? ""} {al.album_type !== "Album" && `· ${al.album_type}`}
                </span>
              </div>
            </div>
          </Link>
        ))}
      </div>
    </MediaHero>
  );
}

export function AlbumPage() {
  const id = Number(useParams().id);
  const album = useQuery({ queryKey: ["album", id], queryFn: () => api.album(id) });
  const [current, setCurrent] = useState<number | null>(null);
  const ratings = useRatings();
  if (album.isPending) return <Loading />;
  if (album.isError) return <ErrorState error={album.error} retry={() => void album.refetch()} />;
  const a = album.data;
  const tracks = a.tracks.filter((t) => t.file).sort((x, y) => x.disc - y.disc || x.number - y.number);
  const discs = new Set(tracks.map((t) => t.disc)).size;
  const playing: Track | undefined = current === null ? undefined : tracks[current];
  const runtime = tracks.reduce((n, t) => n + (t.duration_ms ?? 0), 0) / 1000;
  const entry = (t: Track): NewEntry => ({ kind: "track", item_id: t.id, parent_id: a.id, title: t.title, subtitle: `${a.artist_name} · ${a.title}`, poster_url: a.cover_url, duration: t.duration_ms ? t.duration_ms / 1000 : null });
  return (
    <MediaHero
      title={a.title}
      year={a.year}
      posterUrl={a.cover_url}
      backdropUrl={null}
      kind="music"
      square
      facts={
        <>
          <Link to={`/artist/${a.artist_id}`}>{a.artist_name}</Link>
          <span className="muted">
            {" "}
            · {tracks.length} track{tracks.length === 1 ? "" : "s"}
            {runtime > 0 && ` · ${clock(runtime)}`}
          </span>
        </>
      }
      actions={
        tracks.length > 0 && (
          <>
            <button className="btn btn-primary" onClick={() => setCurrent(0)}>
              ▶ Play album
            </button>
            <AddToPlaylist kind="music" items={() => tracks.map(entry)} />
            <Stars kind="album" id={a.id} rating={ratings.get(`album:${a.id}`)} />
          </>
        )
      }
    >
      <ol className="pf-tracks">
        {tracks.map((t, i) => (
          <li key={t.id} className={i === current ? "playing" : undefined}>
            <button className="pf-track" onClick={() => setCurrent(i)}>
              <span className="pf-track-no">{i === current ? "▶" : discs > 1 ? `${t.disc}-${t.number}` : t.number}</span>
              <span className="pf-track-title">{t.title}</span>
              <span className="pf-track-len muted small">{t.duration_ms ? clock(t.duration_ms / 1000) : ""}</span>
            </button>
            <AddToPlaylist kind="music" label="+" className="icon-btn" items={() => [entry(t)]} />
          </li>
        ))}
      </ol>
      {playing && (
        <div className="pf-audio-bar">
          <div className="pf-audio-now">
            <strong>{playing.title}</strong>
            <span className="muted small">{a.artist_name}</span>
          </div>
          <audio
            key={playing.id}
            src={streamUrl.track(a.id, playing.id)}
            controls
            autoPlay
            onEnded={() => setCurrent((c) => (c !== null && c + 1 < tracks.length ? c + 1 : null))}
          />
          <button className="icon-btn" onClick={() => setCurrent(null)} aria-label="Stop">
            ✕
          </button>
        </div>
      )}
    </MediaHero>
  );
}
