// web/src/TvDetail.tsx
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// A film's or series' page in the TV layout, with backdrop and episode rows.

import { useRef, useState, type ReactNode } from "react";
import { Link } from "react-router";
import type { Episode, SeasonGroup, SeriesDetail } from "@libfish/web/api/types";
import Shelf from "@libfish/web/components/Shelf";
import { episodeCode, formatDate } from "@libfish/web/lib/format";
import { img } from "@libfish/web/lib/images";
import type { LibraryKind } from "@libfish/web/api/types";
import { api, type Mark, type Progress } from "./api";
import { Popover, useRefreshState } from "./actions";
import { progressOf, WatchedTick, WideCard } from "./shared";
import { reveal } from "./motion";

/**
 * A film's or a series' page on a TV: its backdrop across the screen, the title, what it is and
 * the buttons over it, and (a series) its seasons as rows of episodes.
 */
export function TvDetail({
  title,
  backdrop,
  kind,
  facts,
  overview,
  actions,
  children,
}: {
  title: string;
  backdrop: string | null;
  kind: LibraryKind;
  facts: (string | number | null | undefined | false)[];
  overview: string;
  actions: ReactNode;
  children?: ReactNode;
}) {
  const src = img(backdrop, 1280, kind);
  const shown = facts.filter(Boolean).map(String);
  return (
    <div className="page pf-detail-tv">
      {src && <img className="pf-detail-art" src={src} alt="" decoding="async" fetchPriority="high" onLoad={(e) => e.currentTarget.classList.add("loaded")} />}
      <div className="pf-detail-info">
        <h1>{title}</h1>
        {shown.length > 0 && <div className="pf-banner-facts">{shown.join("  ·  ")}</div>}
        {overview && <p className="pf-detail-overview">{overview}</p>}
        <div className="detail-actions">{actions}</div>
      </div>
      {children}
    </div>
  );
}

const minutesLeft = (p: Progress) => `${Math.max(1, Math.round((p.duration - p.position) / 60))} min left`;
const seasonName = (n: number) => (n === 0 ? "Specials" : `Season ${n}`);

/**
 * A series' seasons on a TV: a tab for each (OK picks one), and its episodes as a row of stills.
 * The episode with the focus says what it's about underneath.
 */
export function TvSeasons({ series, seasons, progress, start, mark }: { series: SeriesDetail; seasons: SeasonGroup[]; progress: Map<string, Progress>; start: number | undefined; mark: (e: Episode) => Mark }) {
  const [season, setSeason] = useState(start ?? seasons[0]?.season);
  const [about, setAbout] = useState<Episode | null>(null);
  const aboutBox = useRef<HTMLParagraphElement>(null);
  // An episode with the focus: the page scrolls far enough to show what it's about too.
  const onFocus = (e: React.FocusEvent) => {
    if ((e.target as Element).closest(".shelf")) window.requestAnimationFrame(() => aboutBox.current && reveal(aboutBox.current, { my: 16 }));
  };
  const group = seasons.find((g) => g.season === season) ?? seasons[0];
  if (!group) return null;
  const eps = group.episodes.filter((e) => e.file).sort((a, b) => a.episode - b.episode);
  const watched = eps.filter((e) => progressOf(progress, "episode", e.id)?.watched).length;
  return (
    <section className="pf-tv-seasons" onFocus={onFocus}>
      {seasons.length > 1 && (
        <div className="pf-season-tabs" role="tablist">
          {seasons.map((g) => (
            <button key={g.season} role="tab" aria-selected={g.season === group.season} className={g.season === group.season ? "pf-season-tab on" : "pf-season-tab"} onClick={() => setSeason(g.season)}>
              {seasonName(g.season)}
            </button>
          ))}
        </div>
      )}
      <Shelf key={group.season} title={`${seasonName(group.season)} · ${eps.length} episode${eps.length === 1 ? "" : "s"}${watched ? ` · ${watched === eps.length ? "all" : watched} watched` : ""}`}>
        {eps.map((e) => (
          <EpisodeCard key={e.id} series={series} e={e} p={progressOf(progress, "episode", e.id)} mark={mark(e)} onFocus={() => setAbout(e)} />
        ))}
      </Shelf>
      <p className="pf-ep-about" ref={aboutBox}>
        {about && (
          <>
            <strong>{about.title || `Episode ${about.episode}`}</strong>
            {about.air_date && <span className="muted"> · {formatDate(about.air_date)}</span>}
            {about.overview && <span className="pf-ep-about-text">{about.overview}</span>}
          </>
        )}
      </p>
    </section>
  );
}

/** An episode: its still (else the series' backdrop), code and title; hold OK for its menu. */
function EpisodeCard({ series, e, p, mark, onFocus }: { series: SeriesDetail; e: Episode; p?: Progress; mark: Mark; onFocus: () => void }) {
  const refresh = useRefreshState();
  const play = `/play/episode/${e.id}?series=${series.id}`;
  const sub = p?.watched ? "Watched" : p && p.position >= 30 ? minutesLeft(p) : e.air_date ? formatDate(e.air_date) : "";
  const setWatched = async (on: boolean, close: () => void) => {
    await api.setWatched(on, [mark]);
    refresh();
    close();
  };
  return (
    <div className="pf-card-wrap" onFocus={onFocus}>
      <Popover label="⋯" className="pf-card-menu" title="More">
        {(close) => (
          <>
            {p && !p.watched && p.position >= 30 && (
              <Link to={`${play}&from=0`} onClick={close}>
                Play from the start
              </Link>
            )}
            <button onClick={() => void setWatched(!p?.watched, close)}>{p?.watched ? "Mark unwatched" : "Mark watched"}</button>
          </>
        )}
      </Popover>
      <WideCard to={play} art={e.still_url ?? series.backdrop_url} title={`${episodeCode(e.season, e.episode)} · ${e.title || `Episode ${e.episode}`}`} sub={sub} p={p}>
        <WatchedTick p={p} />
      </WideCard>
    </div>
  );
}
