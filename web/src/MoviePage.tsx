// web/src/MoviePage.tsx
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// A film's page: Play or Resume, the trailer, watched, watchlist and rating; then TMDB's crew,
// facts, cast, recommendations and similar titles.

import { Link, useParams } from "react-router";
import { useQuery } from "@tanstack/react-query";
import MediaHero from "@libfish/web/components/MediaHero";
import { Badge, ErrorState, Loading } from "@libfish/web/components/ui";
import { languageName, resolutionLabel } from "@libfish/web/lib/listView";
import { api } from "./api";
import { clock, ManageInBlofish, progressOf, tvLayout, useProgress } from "./shared";
import { TvDetail } from "./TvDetail";
import { TmdbMore } from "./TmdbMore";
import { AddToPlaylist, Stars, TrailerButton, useRatings, useWatchlist, WatchedButton, WatchlistButton } from "./actions";

export default function MoviePage() {
  const id = Number(useParams().id);
  const movie = useQuery({ queryKey: ["movie", id], queryFn: () => api.movie(id) });
  const progress = useProgress();
  const ratings = useRatings();
  const watchlist = useWatchlist();
  if (movie.isPending) return <Loading />;
  if (movie.isError) return <ErrorState error={movie.error} retry={() => void movie.refetch()} />;
  const m = movie.data;
  const p = progressOf(progress, "movie", m.id);
  const resume = p && !p.watched && p.position >= 30;
  const actions = m.file ? (
    <>
      <Link to={`/play/movie/${m.id}`} className="btn btn-primary">
        ▶ {resume ? `Resume from ${clock(p.position)}` : "Play"}
      </Link>
      {resume && (
        <Link to={`/play/movie/${m.id}?from=0`} className="btn">
          Play from the start
        </Link>
      )}
      <TrailerButton kind="movie" id={m.id} title={m.title} />
      <WatchedButton watched={!!p?.watched} items={[{ kind: "movie", id: m.id, title: m.title, subtitle: m.year ? String(m.year) : "", poster_url: m.poster_url }]} />
      <WatchlistButton kind="movie" id={m.id} listed={watchlist.has.has(`movie:${m.id}`)} />
      <AddToPlaylist kind="video" items={() => [{ kind: "movie", item_id: m.id, parent_id: null, title: m.title, subtitle: m.year ? String(m.year) : "", poster_url: m.poster_url, duration: null }]} />
      <Stars kind="movie" id={m.id} rating={ratings.get(`movie:${m.id}`)} />
      <ManageInBlofish path={`/movies/${m.id}`} />
    </>
  ) : (
    <>
      <span className="muted">Not on disk yet.</span>
      <ManageInBlofish path={`/movies/${m.id}`} />
    </>
  );
  if (tvLayout())
    return (
      <TvDetail
        title={m.title}
        backdrop={m.backdrop_url}
        kind="movie"
        facts={[m.year && String(m.year), m.certification, m.file && (resolutionLabel(m.file.quality.resolution) || m.file.quality.name), m.genres.slice(0, 3).join(", "), m.language && languageName(m.language), p?.watched && "Watched"]}
        overview={m.overview}
        actions={actions}
      >
        <TmdbMore kind="movie" id={m.id} />
      </TvDetail>
    );
  return (
    <>
      <MediaHero
        title={m.title}
        year={m.year}
        posterUrl={m.poster_url}
        backdropUrl={m.backdrop_url}
        kind="movie"
        badges={
          <>
            {m.certification && <Badge>{m.certification}</Badge>}
            {m.file && <Badge>{resolutionLabel(m.file.quality.resolution) || m.file.quality.name}</Badge>}
            {p?.watched && <Badge tone="good">Watched</Badge>}
          </>
        }
        facts={
          <>
            {m.genres.join(", ")}
            {m.language && <span className="muted"> · {languageName(m.language)}</span>}
          </>
        }
        actions={actions}
      >
        <p className="overview">{m.overview}</p>
      </MediaHero>
      <TmdbMore kind="movie" id={m.id} />
    </>
  );
}
