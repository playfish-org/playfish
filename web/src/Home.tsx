// web/src/Home.tsx
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// The Home page: continue watching, next up and the customisable rows.

import { Fragment, useEffect, useRef, useState, type FocusEvent, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "react-router";
import Shelf from "@libfish/web/components/Shelf";
import { Button, EmptyState, Loading, Modal, Poster, Toggle } from "@libfish/web/components/ui";
import { episodeCode } from "@libfish/web/lib/format";
import { img } from "@libfish/web/lib/images";
import { glide } from "./motion";
import { useWatchNext } from "./watchNext";
import { tvLayout } from "./shared";
import type { Artist, Movie, Series } from "@libfish/web/api/types";
import { api, type HomeShelf, type NextUp, type Prefs, type Progress, type ShelfId } from "./api";
import { ArtistCard, MovieCard, ProgressBar, SeriesCard, useProgress, progressOf, watchedEpisodes, WideCard } from "./shared";
import { Popover, useRatings, useRefreshState, useWatchlist } from "./actions";

/** The TV layout (Home then has a banner, and wide cards for carrying on). */

/** What Home's TV banner shows for a card. */
interface Feature {
  title: string;
  backdrop: string | null;
  facts: string[];
  line?: string;
  overview: string;
}

const movieFeature = (m: Movie): Feature => ({ title: m.title, backdrop: m.backdrop_url, facts: [m.year ? String(m.year) : "", m.certification ?? "", m.genres.slice(0, 3).join(", ")], overview: m.overview });
const seriesFeature = (s: Series): Feature => ({
  title: s.title,
  backdrop: s.backdrop_url,
  facts: [s.year ? String(s.year) : "", s.certification ?? "", `${s.episode_file_count} episode${s.episode_file_count === 1 ? "" : "s"}`, s.genres.slice(0, 3).join(", ")],
  overview: s.overview,
});
const artistFeature = (a: Artist): Feature => ({ title: a.name, backdrop: a.backdrop_url ?? a.image_url, facts: [`${a.album_file_count} album${a.album_file_count === 1 ? "" : "s"}`, a.genres.slice(0, 3).join(", ")], overview: a.overview });
const minutesLeft = (p: Progress) => `${Math.max(1, Math.round((p.duration - p.position) / 60))} min left`;

/** A backdrop that has loaded fades in, and the one before it out (it'd show through the new
 * one's faded edges otherwise). One that couldn't be loaded isn't shown, and the one before it
 * still fades out: the banner is then without a picture, not showing the last card's. */
function crossfade(art: HTMLImageElement, loaded: boolean) {
  art.classList.toggle("in", loaded);
  art.classList.toggle("failed", !loaded);
  for (let p = art.previousElementSibling; p; p = p.previousElementSibling) if (p.classList.contains("pf-banner-art")) p.classList.remove("in");
}

/**
 * The banner at the top of Home on a TV: the focused card's backdrop, title and summary. A new
 * backdrop fades in over the last one once it has loaded (so there's never a gap).
 */
function Banner({ f }: { f: Feature | undefined }) {
  const src = img(f?.backdrop, 1280);
  // The last backdrop and the new one (React's "adjusting state while rendering"). Each showing
  // is a new picture (`n`), even of a backdrop it has just shown: one kept from before has loaded
  // already, so it wouldn't say so again and fade back in (the last card's would stay up).
  const [layers, setLayers] = useState<{ src: string; n: number }[]>([]);
  const top = layers[layers.length - 1];
  if ((src ?? undefined) !== top?.src) setLayers(src ? [...layers.slice(-1), { src, n: (top?.n ?? 0) + 1 }] : []);
  if (!f) return null;
  const facts = f.facts.filter(Boolean);
  return (
    <div className="pf-banner" aria-hidden>
      {layers.map((l) => (
        <img key={l.n} className="pf-banner-art" src={l.src} alt="" decoding="async" fetchPriority="high" onLoad={(e) => crossfade(e.currentTarget, true)} onError={(e) => crossfade(e.currentTarget, false)} />
      ))}
      <div className="pf-banner-info" key={f.title}>
        <h1>{f.title}</h1>
        {facts.length > 0 && <div className="pf-banner-facts">{facts.join("  ·  ")}</div>}
        {f.line && <div className="pf-banner-line">{f.line}</div>}
        {f.overview && <p>{f.overview}</p>}
      </div>
    </div>
  );
}

/** Backdrops already fetched ahead. */
const preloaded = new Set<string>();

/** The banner, for whichever card has the focus (`showRef` is handed the card's key). */
function FocusBanner({ features, showRef }: { features: Map<string, Feature>; showRef: React.RefObject<(key: string) => void> }) {
  const [focused, setFocused] = useState<string | null>(null);
  useEffect(() => {
    showRef.current = setFocused;
  }, [showRef]);
  return <Banner f={(focused && features.get(focused)) || features.values().next().value} />;
}

function ContinueCard({ p, art, feature }: { p: Progress; art?: string | null; feature?: string }) {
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
    {feature ? (
      <WideCard to={to} art={art ?? p.poster_url} title={p.title} sub={[p.subtitle, minutesLeft(p)].filter(Boolean).join(" · ")} p={p} feature={feature} />
    ) : (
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
          <span className="muted small">{p.subtitle || minutesLeft(p)}</span>
        </div>
      </div>
    </Link>
    )}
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
  const libs = useQuery({ queryKey: ["libraries"], queryFn: api.libraries });
  const prefs = useQuery({ queryKey: ["prefs"], queryFn: api.prefs });
  const progress = useProgress();
  const watchlist = useWatchlist();
  const ratings = useRatings();
  const order = shelfOrder(prefs.data?.home);
  const shown = (id: ShelfId) => order.some((x) => x.id === id && x.shown);
  const nextUp = useQuery({ queryKey: ["progress", "next-up"], queryFn: api.nextUp, enabled: shown("next_up") });
  const playlists = useQuery({ queryKey: ["playlists"], queryFn: api.playlists, enabled: shown("playlists") });
  const [customising, setCustomising] = useState(false);
  // Titles of libraries kept off Home (Admin → Libraries) aren't on any of its rows.
  const offHome = new Set((libs.data ?? []).filter((l) => l.on_home === false).flatMap((l) => l.root_folders.map((r) => r.id)));
  const onHome = <T extends { root_folder_id: number }>(xs: T[] | undefined) => (offHome.size ? xs?.filter((x) => !offHome.has(x.root_folder_id)) : xs);
  const homeMovies = onHome(movies.data);
  const homeSeries = onHome(series.data);
  const homeArtists = onHome(artists.data);
  useWatchNext(cont.data, nextUp.data, homeMovies, homeSeries);
  // The banner follows the focus (only the banner is drawn again, not the page), a moment later:
  // holding an arrow down doesn't flash every backdrop.
  const showFeature = useRef<(key: string) => void>(() => {});
  const bannerTimer = useRef(0);
  const bannerMoved = useRef(false);
  const tv = tvLayout();
  const seen = watchedEpisodes(progress);
  // A fresh pick each visit, steady while on the page.
  const [seed] = useState(() => Math.floor(Math.random() * 2 ** 31));
  if (movies.isPending || series.isPending || libs.isPending) return <Loading />;
  const newMovies = (homeMovies ?? [])
    .filter((m) => m.file)
    .sort((a, b) => b.added_at.localeCompare(a.added_at))
    .slice(0, 24);
  const newSeries = (homeSeries ?? [])
    .filter((s) => s.episode_file_count > 0)
    .sort((a, b) => b.added_at.localeCompare(a.added_at))
    .slice(0, 24);
  const newArtists = (homeArtists ?? [])
    .filter((a) => a.track_file_count > 0)
    .sort((a, b) => b.added_at.localeCompare(a.added_at))
    .slice(0, 24);
  const unwatched = (homeMovies ?? []).filter((m) => m.file && !progressOf(progress, "movie", m.id));
  const pick = unwatched.length ? [...unwatched].sort((a, b) => shuffle(a.id, seed) - shuffle(b.id, seed)).slice(0, 12) : [];
  const rated = [
    ...(homeMovies ?? []).filter((m) => (ratings.get(`movie:${m.id}`) ?? 0) >= 7).map((m) => ({ r: ratings.get(`movie:${m.id}`)!, m, x: undefined })),
    ...(homeSeries ?? []).filter((x) => (ratings.get(`series:${x.id}`) ?? 0) >= 7).map((x) => ({ r: ratings.get(`series:${x.id}`)!, m: undefined, x })),
  ].sort((a, b) => b.r - a.r);
  if (!movies.data?.some((m) => m.file) && !series.data?.some((x) => x.episode_file_count > 0) && !artists.data?.some((a) => a.track_file_count > 0))
    return <div className="page"><EmptyState title="Nothing to play yet" hint="Movies, series and music show up here once Blofish has them on disk." /></div>;

  // On a TV, each card says what the banner shows for it: "<shelf>:<kind>:<id>" → its feature.
  const features = new Map<string, Feature>();
  const feature = (key: string, f: () => Feature | undefined): string | undefined => {
    if (!tv) return undefined;
    const got = f();
    if (got) features.set(key, got);
    return got ? key : undefined;
  };
  const movieById = (id: number | null) => homeMovies?.find((m) => m.id === id);
  const seriesById = (id: number | null) => homeSeries?.find((x) => x.id === id);
  const progressFeature = (p: Progress): Feature | undefined => {
    const base = p.kind === "episode" ? seriesById(p.series_id) : p.kind === "movie" ? movieById(p.item_id) : undefined;
    const f = base ? ("episode_file_count" in base ? seriesFeature(base) : movieFeature(base)) : { title: p.title, backdrop: null, facts: [], overview: "" };
    // (A film's subtitle is its year, which the banner already shows.)
    return { ...f, line: [p.kind === "episode" ? p.subtitle : "", minutesLeft(p)].filter(Boolean).join("  ·  ") };
  };
  const nextUpFeature = (n: NextUp): Feature => {
    const x = seriesById(n.series_id);
    const f = x ? seriesFeature(x) : { title: n.series_title, backdrop: null, facts: [], overview: "" };
    return { ...f, line: `${episodeCode(n.episode.season, n.episode.episode)} · ${n.episode.title}`, overview: n.episode.overview || f.overview };
  };

  const shelves: Record<ShelfId, ReactNode> = {
    continue: !!cont.data?.length && (
      <Shelf title="Continue watching">
        {cont.data.map((p) => (
          <ContinueCard
            key={`${p.kind}:${p.item_id}`}
            p={p}
            art={(p.kind === "episode" ? seriesById(p.series_id)?.backdrop_url : movieById(p.item_id)?.backdrop_url) ?? null}
            feature={feature(`continue:${p.kind}:${p.item_id}`, () => progressFeature(p))}
          />
        ))}
      </Shelf>
    ),
    next_up: !!nextUp.data?.length && (
      <Shelf title="Next up">
        {nextUp.data.map((n) =>
          tv ? (
            <WideCard
              key={n.series_id}
              to={`/play/episode/${n.episode.id}?series=${n.series_id}`}
              art={seriesById(n.series_id)?.backdrop_url ?? n.poster_url}
              title={n.series_title}
              sub={`${episodeCode(n.episode.season, n.episode.episode)} · ${n.episode.title}`}
              feature={feature(`next:${n.series_id}`, () => nextUpFeature(n))!}
            />
          ) : (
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
          ),
        )}
      </Shelf>
    ),
    watchlist: watchlist.list.length > 0 && (
      <Shelf title={<Link to="/watchlist">Your watchlist</Link>}>
        {watchlist.list.map((w) => {
          if (w.kind === "movie") {
            const m = homeMovies?.find((x) => x.id === w.item_id);
            return m && <MovieCard key={`m${m.id}`} m={m} p={progressOf(progress, "movie", m.id)} feature={feature(`watchlist:m${m.id}`, () => movieFeature(m))} />;
          }
          const x = homeSeries?.find((y) => y.id === w.item_id);
          return x && <SeriesCard key={`s${x.id}`} s={x} watched={seen.get(x.id)} feature={feature(`watchlist:s${x.id}`, () => seriesFeature(x))} />;
        })}
      </Shelf>
    ),
    recent_movies: !!newMovies.length && (
      <Shelf title="Recently added movies">
        {newMovies.map((m) => (
          <MovieCard key={m.id} m={m} p={progressOf(progress, "movie", m.id)} feature={feature(`recent:m${m.id}`, () => movieFeature(m))} />
        ))}
      </Shelf>
    ),
    recent_series: !!newSeries.length && (
      <Shelf title="Recently added series">
        {newSeries.map((x) => (
          <SeriesCard key={x.id} s={x} watched={seen.get(x.id)} feature={feature(`recent:s${x.id}`, () => seriesFeature(x))} />
        ))}
      </Shelf>
    ),
    recent_music: !!newArtists.length && (
      <Shelf title="Recently added music">
        {newArtists.map((a) => (
          <ArtistCard key={a.id} a={a} feature={feature(`recent:a${a.id}`, () => artistFeature(a))} />
        ))}
      </Shelf>
    ),
    top_rated: rated.length > 0 && (
      <Shelf title="Top rated by you">
        {rated.map(({ m, x }) =>
          m ? (
            <MovieCard key={`m${m.id}`} m={m} p={progressOf(progress, "movie", m.id)} feature={feature(`top:m${m.id}`, () => movieFeature(m))} />
          ) : (
            x && <SeriesCard key={`s${x.id}`} s={x} watched={seen.get(x.id)} feature={feature(`top:s${x.id}`, () => seriesFeature(x))} />
          ),
        )}
      </Shelf>
    ),
    playlists: !!playlists.data?.length && (
      <Shelf title={<Link to="/playlists">Your playlists</Link>}>
        {playlists.data.map((p) => (
          <Link key={p.id} to={`/playlist/${p.id}`} className="media-card" data-feature={feature(`playlist:${p.id}`, () => ({ title: p.name, backdrop: null, facts: [`${p.items} item${p.items === 1 ? "" : "s"}`], overview: "" }))}>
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
          <MovieCard key={m.id} m={m} feature={feature(`unseen:m${m.id}`, () => movieFeature(m))} />
        ))}
      </Shelf>
    ),
  };
  const rows = order.filter((x) => x.shown).map((x) => <Fragment key={x.id}>{shelves[x.id]}</Fragment>);
  const customise = (
    <div className="pf-home-head">
      <button className="btn btn-sm" onClick={() => setCustomising(true)}>
        Customise Home
      </button>
    </div>
  );
  if (tv) {
    // The banner follows the focus; the focused row sits just under it.
    const onFocus = (e: FocusEvent<HTMLDivElement>) => {
      const el = e.target as HTMLElement;
      const key = el.closest<HTMLElement>("[data-feature]")?.dataset.feature;
      if (key) {
        window.clearTimeout(bannerTimer.current);
        bannerTimer.current = window.setTimeout(() => showFeature.current(key), bannerMoved.current ? 160 : 0);
        bannerMoved.current = true;
        // The backdrops either side, fetched ahead (so they're there by the time the banner shows them).
        const card = el.closest<HTMLElement>("[data-feature]")!;
        const wrap = card.parentElement?.matches(".pf-card-wrap") ? card.parentElement : card;
        for (const near of [wrap.previousElementSibling, wrap.nextElementSibling]) {
          const k = (near?.matches("[data-feature]") ? (near as HTMLElement) : near?.querySelector<HTMLElement>("[data-feature]"))?.dataset.feature;
          const src = k && img(features.get(k)?.backdrop, 1280);
          if (src && !preloaded.has(src)) {
            preloaded.add(src);
            new Image().src = src;
          }
        }
      }
      // A row, or whatever else has the focus (Customise Home), sits just under the banner.
      const row = el.closest(".shelf") ?? el;
      // (After the remote's own scrolling, which only brings the card into view.)
      window.requestAnimationFrame(() => {
        const top = row.getBoundingClientRect().top + window.scrollY - window.innerHeight * 0.5;
        glide(window, "y", Math.max(0, top));
      });
    };
    return (
      <div className="page pf-home pf-home-tv" onFocus={onFocus}>
        <FocusBanner features={features} showRef={showFeature} />
        {rows}
        {customise}
        {customising && prefs.data && <CustomiseHome prefs={prefs.data} order={order} onClose={() => setCustomising(false)} />}
      </div>
    );
  }
  return (
    <div className="page pf-home">
      {customise}
      {rows}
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
