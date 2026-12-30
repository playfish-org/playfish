// web/src/SeriesPage.tsx
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// A series' page: its seasons and episodes, and which episode to carry on with.

import { useState } from "react";
import { Link, useParams } from "react-router";
import { useQuery } from "@tanstack/react-query";
import type { Episode, SeasonGroup, SeriesDetail } from "@libfish/web/api/types";
import MediaHero from "@libfish/web/components/MediaHero";
import { Badge, ErrorState, Loading } from "@libfish/web/components/ui";
import { episodeCode, formatDate } from "@libfish/web/lib/format";
import { api, type Mark, type Progress } from "./api";
import { AddToPlaylist, Stars, TrailerButton, useRatings, useRefreshState, useWatchlist, WatchedButton, WatchlistButton } from "./actions";
import { clock, ManageInBlofish, progressOf, tvLayout, useProgress } from "./shared";
import { TvDetail, TvSeasons } from "./TvDetail";
import { TmdbMore } from "./TmdbMore";

/** The episode to carry on with: the one in progress, else the first not watched. */
function nextUp(seasons: SeasonGroup[], progress: Map<string, Progress>): Episode | undefined {
  const eps = playable(seasons).filter((e) => e.season > 0);
  return eps.find((e) => progressOf(progress, "episode", e.id) && !progressOf(progress, "episode", e.id)!.watched) ?? eps.find((e) => !progressOf(progress, "episode", e.id)?.watched);
}

/** Episodes on disk, in order. */
function playable(seasons: SeasonGroup[]): Episode[] {
  return seasons
    .flatMap((s) => s.episodes)
    .filter((e) => e.file)
    .sort((a, b) => a.season - b.season || a.episode - b.episode);
}

/** An episode to mark, with what Continue watching shows for it. */
function mark(s: SeriesDetail, e: Episode): Mark {
  return { kind: "episode", id: e.id, title: s.title, subtitle: `${episodeCode(e.season, e.episode)} · ${e.title}`, poster_url: s.poster_url, series_id: s.id };
}

export default function SeriesPage() {
  const id = Number(useParams().id);
  const series = useQuery({ queryKey: ["series", id], queryFn: () => api.seriesDetail(id) });
  const progress = useProgress();
  const ratings = useRatings();
  const watchlist = useWatchlist();
  if (series.isPending) return <Loading />;
  if (series.isError) return <ErrorState error={series.error} retry={() => void series.refetch()} />;
  const s = series.data;
  const seasons = s.seasons.filter((g) => g.episodes.some((e) => e.file)).sort((a, b) => (a.season === 0 ? 1 : b.season === 0 ? -1 : a.season - b.season));
  const next = nextUp(s.seasons, progress);
  const all = playable(s.seasons).filter((e) => e.season > 0);
  const watchedAll = all.length > 0 && all.every((e) => progressOf(progress, "episode", e.id)?.watched);
  const left = all.filter((e) => !progressOf(progress, "episode", e.id)?.watched).length;
  const actions = (
    <>
      {next && (
        <Link to={`/play/episode/${next.id}?series=${s.id}`} className="btn btn-primary">
          ▶ {progressOf(progress, "episode", next.id) ? "Resume" : "Play"} {episodeCode(next.season, next.episode)}
        </Link>
      )}
      {next && (progressOf(progress, "episode", next.id)?.position ?? 0) >= 30 && (
        <Link to={`/play/episode/${next.id}?series=${s.id}&from=0`} className="btn">
          Play from the start
        </Link>
      )}
      <TrailerButton kind="series" id={s.id} title={s.title} />
      <WatchedButton watched={watchedAll} items={all.map((e) => mark(s, e))} label={["Mark all watched", "Mark all unwatched"]} />
      <WatchlistButton kind="series" id={s.id} listed={watchlist.has.has(`series:${s.id}`)} />
      <Stars kind="series" id={s.id} rating={ratings.get(`series:${s.id}`)} />
      <ManageInBlofish path={`/tv/${s.id}`} />
    </>
  );
  if (tvLayout())
    return (
      <TvDetail
        title={s.title}
        backdrop={s.backdrop_url}
        kind="tv"
        facts={[s.year && String(s.year), s.certification, s.genres.slice(0, 3).join(", "), watchedAll ? "Watched" : left < all.length && `${left} left to watch`]}
        overview={s.overview}
        actions={actions}
      >
        <TvSeasons series={s} seasons={seasons} progress={progress} start={next?.season ?? seasons[0]?.season} mark={(e) => mark(s, e)} />
        <TmdbMore kind="tv" id={s.id} />
      </TvDetail>
    );
  return (
    <>
      <MediaHero
        title={s.title}
        year={s.year}
        posterUrl={s.poster_url}
        backdropUrl={s.backdrop_url}
        kind="tv"
        badges={
          <>
            {s.certification && <Badge>{s.certification}</Badge>}
            <Badge>{s.status}</Badge>
            {watchedAll ? <Badge tone="good">Watched</Badge> : left < all.length && <Badge>{left} left to watch</Badge>}
          </>
        }
        facts={s.genres.join(", ")}
        actions={actions}
      >
        <p className="overview">{s.overview}</p>
        <div className="pf-seasons">
          {seasons.map((g) => (
            <Season key={g.season} series={s} group={g} progress={progress} open={g.season === (next?.season ?? seasons[0]?.season)} />
          ))}
        </div>
      </MediaHero>
      <TmdbMore kind="tv" id={s.id} />
    </>
  );
}

function Season({ series, group, progress, open: initiallyOpen }: { series: SeriesDetail; group: SeasonGroup; progress: Map<string, Progress>; open: boolean }) {
  const [open, setOpen] = useState(initiallyOpen);
  const refresh = useRefreshState();
  const eps = group.episodes.filter((e) => e.file).sort((a, b) => a.episode - b.episode);
  const watched = eps.filter((e) => progressOf(progress, "episode", e.id)?.watched).length;
  const toggle = async (e: Episode, isWatched: boolean) => {
    await api.setWatched(!isWatched, [mark(series, e)]);
    refresh();
  };
  return (
    <section className={open ? "season open" : "season"}>
      <div className="season-head">
        <button className="season-toggle" onClick={() => setOpen((o) => !o)} aria-expanded={open}>
          <span className="season-name">{group.season === 0 ? "Specials" : `Season ${group.season}`}</span>
          <span className="season-count muted small">
            {eps.length} episode{eps.length === 1 ? "" : "s"}
            {watched > 0 && ` · ${watched === eps.length ? "all" : watched} watched`}
          </span>
        </button>
        <span className="pf-season-actions">
          <WatchedButton watched={watched === eps.length} items={eps.map((e) => mark(series, e))} label={["Season watched", "Season unwatched"]} />
          <AddToPlaylist
            kind="video"
            label="+ Playlist"
            items={() => eps.map((e) => ({ kind: "episode", item_id: e.id, parent_id: series.id, title: series.title, subtitle: `${episodeCode(e.season, e.episode)} · ${e.title}`, poster_url: series.poster_url, duration: null }))}
          />
        </span>
      </div>
      {open && (
        <ol className="pf-episodes">
          {eps.map((e) => {
            const p = progressOf(progress, "episode", e.id);
            return (
              <li key={e.id} className={p?.watched ? "watched" : undefined}>
                <Link to={`/play/episode/${e.id}?series=${series.id}`} className="pf-ep">
                  <span className="pf-ep-play" aria-hidden>
                    ▶
                  </span>
                  <span className="pf-ep-code">{episodeCode(e.season, e.episode)}</span>
                  <span className="pf-ep-main">
                    <span className="pf-ep-title">{e.title || "Episode " + e.episode}</span>
                    {e.overview && <span className="pf-ep-overview muted small">{e.overview}</span>}
                  </span>
                  <span className="pf-ep-side muted small">{p && !p.watched && p.position >= 30 ? `${clock(p.position)} of ${clock(p.duration)}` : e.air_date ? formatDate(e.air_date) : ""}</span>
                </Link>
                <span className="pf-ep-tools">
                  <button className={p?.watched ? "pf-tick on" : "pf-tick"} title={p?.watched ? "Watched (click to unmark)" : "Mark watched"} onClick={() => void toggle(e, !!p?.watched)}>
                    ✓
                  </button>
                  <AddToPlaylist
                    kind="video"
                    label="+"
                    className="icon-btn"
                    items={() => [{ kind: "episode", item_id: e.id, parent_id: series.id, title: series.title, subtitle: `${episodeCode(e.season, e.episode)} · ${e.title}`, poster_url: series.poster_url, duration: null }]}
                  />
                </span>
              </li>
            );
          })}
        </ol>
      )}
    </section>
  );
}
