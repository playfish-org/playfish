import { Fragment, useState, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "react-router";
import Shelf from "../src/components/Shelf";
import { Button, EmptyState, Loading, Modal, Poster, Toggle } from "../src/components/ui";
import { episodeCode } from "../src/lib/format";
import { api, type HomeShelf, type Prefs, type Progress, type ShelfId } from "./api";
import { ArtistCard, MovieCard, ProgressBar, SeriesCard, useProgress, progressOf, watchedEpisodes } from "./shared";
import { Popover, useRatings, useRefreshState, useWatchlist } from "./actions";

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

/** The shelves Home can show, in their standard order. */
const SHELVES: [ShelfId, string][] = [
  ["continue", "Continue watching"],
  ["next_up", "Next up"],
  ["watchlist", "Your watchlist"],
  ["recent_movies", "Recently added movies"],
  ["recent_series", "Recently added series"],
  ["recent_music", "Recently added music"],
  ["top_rated", "Top rated by you"],
  ["playlists", "Your playlists"],
  ["unseen", "Haven't seen these yet"],
];

/** Someone's shelves in their order, with any new ones at the end. */
function shelfOrder(saved: HomeShelf[] | null | undefined): HomeShelf[] {
  const known = (saved ?? []).filter((x) => SHELVES.some(([id]) => id === x.id));
  const missing = SHELVES.filter(([id]) => !known.some((x) => x.id === id)).map(([id]) => ({ id, shown: true }));
  return [...known, ...missing];
}

export default function Home() {
  const cont = useQuery({ queryKey: ["progress", "continue"], queryFn: api.continueWatching });
  const movies = useQuery({ queryKey: ["movies"], queryFn: api.movies });
  const series = useQuery({ queryKey: ["series"], queryFn: api.series });
  const artists = useQuery({ queryKey: ["artists"], queryFn: api.artists });
  const prefs = useQuery({ queryKey: ["prefs"], queryFn: api.prefs });
  const progress = useProgress();
  const watchlist = useWatchlist();
  const ratings = useRatings();
  const order = shelfOrder(prefs.data?.home);
  const shown = (id: ShelfId) => order.some((x) => x.id === id && x.shown);
  const nextUp = useQuery({ queryKey: ["progress", "next-up"], queryFn: api.nextUp, enabled: shown("next_up") });
  const playlists = useQuery({ queryKey: ["playlists"], queryFn: api.playlists, enabled: shown("playlists") });
  const [customising, setCustomising] = useState(false);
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
  const newArtists = (artists.data ?? [])
    .filter((a) => a.track_file_count > 0)
    .sort((a, b) => b.added_at.localeCompare(a.added_at))
    .slice(0, 24);
  const unwatched = (movies.data ?? []).filter((m) => m.file && !progressOf(progress, "movie", m.id));
  const pick = unwatched.length ? [...unwatched].sort((a, b) => shuffle(a.id, seed) - shuffle(b.id, seed)).slice(0, 12) : [];
  const rated = [
    ...(movies.data ?? []).filter((m) => (ratings.get(`movie:${m.id}`) ?? 0) >= 7).map((m) => ({ r: ratings.get(`movie:${m.id}`)!, el: <MovieCard key={`m${m.id}`} m={m} p={progressOf(progress, "movie", m.id)} /> })),
    ...(series.data ?? []).filter((x) => (ratings.get(`series:${x.id}`) ?? 0) >= 7).map((x) => ({ r: ratings.get(`series:${x.id}`)!, el: <SeriesCard key={`s${x.id}`} s={x} watched={seen.get(x.id)} /> })),
  ].sort((a, b) => b.r - a.r);
  if (!newMovies.length && !newSeries.length && !newArtists.length)
    return <div className="page"><EmptyState title="Nothing to play yet" hint="Movies, series and music show up here once Blofish has them on disk." /></div>;

  const shelves: Record<ShelfId, ReactNode> = {
    continue: !!cont.data?.length && (
      <Shelf title="Continue watching">
        {cont.data.map((p) => (
          <ContinueCard key={`${p.kind}:${p.item_id}`} p={p} />
        ))}
      </Shelf>
    ),
    next_up: !!nextUp.data?.length && (
      <Shelf title="Next up">
        {nextUp.data.map((n) => (
          <Link key={n.series_id} to={`/play/episode/${n.episode.id}?series=${n.series_id}`} className="media-card">
            <div className="media-card-poster">
              <Poster url={n.poster_url} title={n.series_title} kind="tv" />
              <span className="pf-play-over" aria-hidden>
                ▶
              </span>
            </div>
            <div className="media-card-meta">
              <div className="media-card-title" title={n.series_title}>
                {n.series_title}
              </div>
              <div className="media-card-sub">
                <span className="muted small" title={n.episode.title}>
                  {episodeCode(n.episode.season, n.episode.episode)} · {n.episode.title}
                </span>
              </div>
            </div>
          </Link>
        ))}
      </Shelf>
    ),
    watchlist: watchlist.list.length > 0 && (
      <Shelf title={<Link to="/watchlist">Your watchlist</Link>}>
        {watchlist.list.map((w) => {
          if (w.kind === "movie") {
            const m = movies.data?.find((x) => x.id === w.item_id);
            return m && <MovieCard key={`m${m.id}`} m={m} p={progressOf(progress, "movie", m.id)} />;
          }
          const x = series.data?.find((y) => y.id === w.item_id);
          return x && <SeriesCard key={`s${x.id}`} s={x} watched={seen.get(x.id)} />;
        })}
      </Shelf>
    ),
    recent_movies: !!newMovies.length && (
      <Shelf title="Recently added movies">
        {newMovies.map((m) => (
          <MovieCard key={m.id} m={m} p={progressOf(progress, "movie", m.id)} />
        ))}
      </Shelf>
    ),
    recent_series: !!newSeries.length && (
      <Shelf title="Recently added series">
        {newSeries.map((x) => (
          <SeriesCard key={x.id} s={x} watched={seen.get(x.id)} />
        ))}
      </Shelf>
    ),
    recent_music: !!newArtists.length && (
      <Shelf title="Recently added music">
        {newArtists.map((a) => (
          <ArtistCard key={a.id} a={a} />
        ))}
      </Shelf>
    ),
    top_rated: rated.length > 0 && <Shelf title="Top rated by you">{rated.map((x) => x.el)}</Shelf>,
    playlists: !!playlists.data?.length && (
      <Shelf title={<Link to="/playlists">Your playlists</Link>}>
        {playlists.data.map((p) => (
          <Link key={p.id} to={`/playlist/${p.id}`} className="media-card">
            <div className="media-card-poster">
              <Poster url={p.posters[0] ?? null} title={p.name} className="poster-square" />
            </div>
            <div className="media-card-meta">
              <div className="media-card-title">{p.name}</div>
              <div className="media-card-sub">
                <span className="muted small">
                  {p.items} item{p.items === 1 ? "" : "s"}
                </span>
              </div>
            </div>
          </Link>
        ))}
      </Shelf>
    ),
    unseen: !!pick.length && (
      <Shelf title="Haven't seen these yet">
        {pick.map((m) => (
          <MovieCard key={m.id} m={m} />
        ))}
      </Shelf>
    ),
  };
  return (
    <div className="page pf-home">
      <div className="pf-home-head">
        <button className="btn btn-sm" onClick={() => setCustomising(true)}>
          Customise Home
        </button>
      </div>
      {order.filter((x) => x.shown).map((x) => (
        <Fragment key={x.id}>{shelves[x.id]}</Fragment>
      ))}
      {customising && prefs.data && <CustomiseHome prefs={prefs.data} order={order} onClose={() => setCustomising(false)} />}
    </div>
  );
}

/** Which shelves Home shows, and in what order. */
function CustomiseHome({ prefs, order: initial, onClose }: { prefs: Prefs; order: HomeShelf[]; onClose: () => void }) {
  const qc = useQueryClient();
  const [order, setOrder] = useState(initial);
  const [busy, setBusy] = useState(false);
  const move = (i: number, d: number) => {
    const next = [...order];
    [next[i], next[i + d]] = [next[i + d], next[i]];
    setOrder(next);
  };
  const save = async (home: HomeShelf[] | null) => {
    setBusy(true);
    try {
      qc.setQueryData(["prefs"], await api.setPrefs({ ...prefs, home }));
      onClose();
    } finally {
      setBusy(false);
    }
  };
  return (
    <Modal
      title="Customise Home"
      onClose={onClose}
      footer={
        <>
          <Button onClick={() => void save(null)}>Back to standard</Button>
          <span style={{ flex: 1 }} />
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" loading={busy} onClick={() => void save(order)}>
            Save
          </Button>
        </>
      }
    >
      <p className="muted small">Shelves with nothing in them stay hidden anyway.</p>
      <ol className="pf-shelf-list">
        {order.map((x, i) => (
          <li key={x.id}>
            <Toggle checked={x.shown} onChange={(on) => setOrder(order.map((y) => (y.id === x.id ? { ...y, shown: on } : y)))} label={SHELVES.find(([id]) => id === x.id)?.[1] ?? x.id} />
            <span>
              <button className="icon-btn" disabled={i === 0} onClick={() => move(i, -1)} aria-label="Move up">
                ↑
              </button>
              <button className="icon-btn" disabled={i === order.length - 1} onClick={() => move(i, 1)} aria-label="Move down">
                ↓
              </button>
            </span>
          </li>
        ))}
      </ol>
    </Modal>
  );
}
