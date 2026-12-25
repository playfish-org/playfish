import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router";
import Shelf from "../src/components/Shelf";
import { EmptyState, Loading, Poster } from "../src/components/ui";
import { api, type Progress } from "./api";
import { MovieCard, ProgressBar, SeriesCard, useProgress, progressOf, watchedEpisodes } from "./shared";
import { Popover, useRefreshState, useWatchlist } from "./actions";

function ContinueCard({ p }: { p: Progress }) {
  const to = p.kind === "episode" ? `/play/episode/${p.item_id}?series=${p.series_id ?? ""}` : `/play/${p.kind}/${p.item_id}`;
  const refresh = useRefreshState();
  return (
    <div className="pf-card-wrap">
      <Popover label="⋯" className="pf-card-menu" title="More">
        {(close) => (
          <>
            <button
              onClick={async () => {
                await api.hideProgress(p.kind, p.item_id);
                refresh();
                close();
              }}
            >
              Remove from Continue watching
            </button>
            <button
              onClick={async () => {
                await api.setWatched(true, [{ kind: p.kind, id: p.item_id, series_id: p.series_id }]);
                refresh();
                close();
              }}
            >
              Mark watched
            </button>
            {p.kind === "episode" && p.series_id && <Link to={`/series/${p.series_id}`}>Go to the series</Link>}
            {p.kind === "movie" && <Link to={`/movie/${p.item_id}`}>Go to the movie</Link>}
          </>
        )}
      </Popover>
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
    </div>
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
  const watchlist = useWatchlist();
  const seen = watchedEpisodes(progress);
  // A fresh pick each visit, steady while on the page.
  const [seed] = useState(() => Math.floor(Math.random() * 2 ** 31));
  if (movies.isPending || series.isPending) return <Loading />;
  const newMovies = (movies.data ?? [])
    .filter((m) => m.file)
    .sort((a, b) => b.added_at.localeCompare(a.added_at))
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
      {watchlist.list.length > 0 && (
        <Shelf title={<Link to="/watchlist">Your watchlist</Link>}>
          {watchlist.list.map((w) => {
            if (w.kind === "movie") {
              const m = movies.data?.find((x) => x.id === w.item_id);
              return m && <MovieCard key={`m${m.id}`} m={m} p={progressOf(progress, "movie", m.id)} />;
            }
            const s = series.data?.find((x) => x.id === w.item_id);
            return s && <SeriesCard key={`s${s.id}`} s={s} watched={seen.get(s.id)} />;
          })}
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
            <SeriesCard key={s.id} s={s} watched={seen.get(s.id)} />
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
