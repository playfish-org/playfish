import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router";
import Shelf from "../src/components/Shelf";
import { EmptyState, Loading, Poster } from "../src/components/ui";
import { api, type Progress } from "./api";
import { MovieCard, ProgressBar, SeriesCard, useProgress, progressOf } from "./shared";

function ContinueCard({ p }: { p: Progress }) {
  const to = p.kind === "episode" ? `/play/episode/${p.item_id}?series=${p.series_id ?? ""}` : `/play/${p.kind}/${p.item_id}`;
  return (
    <Link to={to} className="media-card">
      <div className="media-card-poster">
        <Poster url={p.poster_url} title={p.title} kind={p.kind === "episode" ? "tv" : "movie"} />
        <span className="pf-play-over" aria-hidden>▶</span>
        <ProgressBar p={p} />
      </div>
      <div className="media-card-meta">
        <div className="media-card-title" title={p.title}>
          {p.title}
        </div>
        <div className="media-card-sub">
          <span className="muted small">{p.subtitle || `${Math.round(((p.duration - p.position) / 60))} min left`}</span>
        </div>
      </div>
    </Link>
  );
}

/** A number from an id and a seed, the same each time: sorting by it shuffles. */
function shuffle(id: number, seed: number): number {
  let h = (id ^ seed) >>> 0;
  h = Math.imul(h ^ (h >>> 16), 0x45d9f3b);
  h = Math.imul(h ^ (h >>> 16), 0x45d9f3b);
  return (h ^ (h >>> 16)) >>> 0;
}

export default function Home() {
  const cont = useQuery({ queryKey: ["progress", "continue"], queryFn: api.continueWatching });
  const movies = useQuery({ queryKey: ["movies"], queryFn: api.movies });
  const series = useQuery({ queryKey: ["series"], queryFn: api.series });
  const progress = useProgress();
  // A fresh pick each visit, steady while on the page.
  const [seed] = useState(() => Math.floor(Math.random() * 2 ** 31));
  if (movies.isPending || series.isPending) return <Loading />;
  const newMovies = (movies.data ?? [])
    .filter((m) => m.file)
    .sort((a, b) => (b.file?.imported_at ?? "").localeCompare(a.file?.imported_at ?? ""))
    .slice(0, 24);
  const newSeries = (series.data ?? [])
    .filter((s) => s.episode_file_count > 0)
    .sort((a, b) => b.added_at.localeCompare(a.added_at))
    .slice(0, 24);
  const unwatched = (movies.data ?? []).filter((m) => m.file && !progressOf(progress, "movie", m.id));
  const pick = unwatched.length ? [...unwatched].sort((a, b) => shuffle(a.id, seed) - shuffle(b.id, seed)).slice(0, 12) : [];
  if (!newMovies.length && !newSeries.length)
    return <div className="page"><EmptyState title="Nothing to play yet" hint="Movies and series show up here once Blofish has them on disk." /></div>;
  return (
    <div className="page pf-home">
      {!!cont.data?.length && (
        <Shelf title="Continue watching">
          {cont.data.map((p) => (
            <ContinueCard key={`${p.kind}:${p.item_id}`} p={p} />
          ))}
        </Shelf>
      )}
      {!!newMovies.length && (
        <Shelf title="Recently added movies">
          {newMovies.map((m) => (
            <MovieCard key={m.id} m={m} p={progressOf(progress, "movie", m.id)} />
          ))}
        </Shelf>
      )}
      {!!newSeries.length && (
        <Shelf title="Recently added series">
          {newSeries.map((s) => (
            <SeriesCard key={s.id} s={s} />
          ))}
        </Shelf>
      )}
      {!!pick.length && (
        <Shelf title="Haven't seen these yet">
          {pick.map((m) => (
            <MovieCard key={m.id} m={m} />
          ))}
        </Shelf>
      )}
    </div>
  );
}
