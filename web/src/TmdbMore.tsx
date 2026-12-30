// web/src/TmdbMore.tsx
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// A film's or series' page, below the rest: what TMDB says about it, as Discover shows it.

import { Link } from "react-router";
import { useQuery } from "@tanstack/react-query";
import type { DiscoverItem } from "@libfish/web/api/types";
import Shelf from "@libfish/web/components/Shelf";
import { CastCard, Crew, Facts } from "@libfish/web/components/TmdbFacts";
import { Poster } from "@libfish/web/components/ui";
import { api } from "./api";
import { STATUS_KEY, tvLayout } from "./shared";

/**
 * Who made the film or series, TMDB's facts about it, its cast, and TMDB's recommendations and
 * similar titles (from Blofish, which asks TMDB). Nothing when there's no Blofish or TMDB doesn't know it.
 * A suggestion opens its page here when it's in the library, Discover's (to request it) for those
 * who have Discover; for anyone else it's left out, having nowhere to go.
 */
export function TmdbMore({ kind, id }: { kind: "movie" | "tv"; id: number }) {
  const more = useQuery({ queryKey: ["tmdb", kind, id], queryFn: () => api.tmdb(kind, id), staleTime: 3_600_000, retry: false });
  const status = useQuery({ queryKey: STATUS_KEY, queryFn: api.status, staleTime: Infinity });
  if (!more.data) return null;
  const d = more.data;
  const explore = status.data?.user?.explore ?? false;
  const to = (i: DiscoverItem) =>
    i.available && i.library_id !== null ? `/${i.media_type === "movie" ? "movie" : "series"}/${i.library_id}` : explore ? `/blofish/discover/${i.media_type}/${i.tmdb_id}` : null;
  const cards = (items: DiscoverItem[]) =>
    items.flatMap((i) => {
      const where = to(i);
      return where ? [<Suggestion key={`${i.media_type}-${i.tmdb_id}`} item={i} to={where} />] : [];
    });
  const recommended = cards(d.recommendations);
  const similar = cards(d.similar);
  // (On a TV, nothing that would leave Playfish: no links to TMDB, IMDb or where to watch.)
  const tv = tvLayout();
  return (
    <div className="dd-wrap pf-tmdb">
      <div className="dd-grid">
        <div className="dd-main">
          <Crew crew={d.crew} />
        </div>
        <Facts d={tv ? { ...d, watch_link: null } : d} />
      </div>
      {d.cast.length > 0 && (
        <Shelf title="Cast">
          {d.cast.map((p, i) => (
            <CastCard key={`${p.name}-${i}`} p={p} kind={kind} />
          ))}
        </Shelf>
      )}
      {recommended.length > 0 && <Shelf title="Recommendations">{recommended}</Shelf>}
      {similar.length > 0 && <Shelf title="Similar titles">{similar}</Shelf>}
    </div>
  );
}

/** A recommended or similar title: its poster, name and year. */
function Suggestion({ item, to }: { item: DiscoverItem; to: string }) {
  return (
    <Link to={to} className="media-card">
      <div className="media-card-poster">
        <Poster url={item.poster_url} title={item.title} kind={item.media_type} />
        {item.vote_average !== null && item.vote_average > 0 && (
          <span className="rating-chip" title="TMDB rating">
            ★ {item.vote_average.toFixed(1)}
          </span>
        )}
      </div>
      <div className="media-card-meta">
        <div className="media-card-title" title={item.title}>
          {item.title}
        </div>
        <div className="media-card-sub">
          <span className="muted small">{item.year ?? ""}</span>
        </div>
      </div>
    </Link>
  );
}
