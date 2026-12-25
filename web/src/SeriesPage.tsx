import { useState } from "react";
import { Link, useParams } from "react-router";
import { useQuery } from "@tanstack/react-query";
import type { Episode, SeasonGroup } from "../src/api/types";
import MediaHero from "../src/components/MediaHero";
import { Badge, ErrorState, Loading } from "../src/components/ui";
import { episodeCode, formatDate } from "../src/lib/format";
import { api, type Progress } from "./api";
import { clock, progressOf, useProgress } from "./shared";

/** The episode to carry on with: the one in progress, else the first not watched. */
function nextUp(seasons: SeasonGroup[], progress: Map<string, Progress>): Episode | undefined {
  const eps = seasons
    .filter((s) => s.season > 0)
    .flatMap((s) => s.episodes)
    .filter((e) => e.file)
    .sort((a, b) => a.season - b.season || a.episode - b.episode);
  return eps.find((e) => progressOf(progress, "episode", e.id) && !progressOf(progress, "episode", e.id)!.watched) ?? eps.find((e) => !progressOf(progress, "episode", e.id)?.watched);
}

export default function SeriesPage() {
  const id = Number(useParams().id);
  const series = useQuery({ queryKey: ["series", id], queryFn: () => api.seriesDetail(id) });
  const progress = useProgress();
  if (series.isPending) return <Loading />;
  if (series.isError) return <ErrorState error={series.error} retry={() => void series.refetch()} />;
  const s = series.data;
  const seasons = s.seasons.filter((g) => g.episodes.some((e) => e.file)).sort((a, b) => (a.season === 0 ? 1 : b.season === 0 ? -1 : a.season - b.season));
  const next = nextUp(s.seasons, progress);
  return (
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
        </>
      }
      facts={s.genres.join(", ")}
      actions={
        next && (
          <Link to={`/play/episode/${next.id}?series=${s.id}`} className="btn btn-primary">
            ▶ {progressOf(progress, "episode", next.id) ? "Resume" : "Play"} {episodeCode(next.season, next.episode)}
          </Link>
        )
      }
    >
      <p className="overview">{s.overview}</p>
      <div className="pf-seasons">
        {seasons.map((g) => (
          <Season key={g.season} seriesId={s.id} group={g} progress={progress} open={g.season === (next?.season ?? seasons[0]?.season)} />
        ))}
      </div>
    </MediaHero>
  );
}

function Season({ seriesId, group, progress, open: initiallyOpen }: { seriesId: number; group: SeasonGroup; progress: Map<string, Progress>; open: boolean }) {
  const [open, setOpen] = useState(initiallyOpen);
  const eps = group.episodes.filter((e) => e.file).sort((a, b) => a.episode - b.episode);
  const watched = eps.filter((e) => progressOf(progress, "episode", e.id)?.watched).length;
  return (
    <section className={open ? "season open" : "season"}>
      <div className="season-head">
        <button className="season-toggle" onClick={() => setOpen((o) => !o)} aria-expanded={open}>
          <span className="season-name">{group.season === 0 ? "Specials" : `Season ${group.season}`}</span>
          <span className="season-count muted small">
            {eps.length} episode{eps.length === 1 ? "" : "s"}
            {watched > 0 && ` · ${watched} watched`}
          </span>
        </button>
      </div>
      {open && (
        <ol className="pf-episodes">
          {eps.map((e) => {
            const p = progressOf(progress, "episode", e.id);
            return (
              <li key={e.id} className={p?.watched ? "watched" : undefined}>
                <Link to={`/play/episode/${e.id}?series=${seriesId}`} className="pf-ep">
                  <span className="pf-ep-play" aria-hidden>▶</span>
                  <span className="pf-ep-code">{episodeCode(e.season, e.episode)}</span>
                  <span className="pf-ep-main">
                    <span className="pf-ep-title">{e.title || "Episode " + e.episode}</span>
                    {e.overview && <span className="pf-ep-overview muted small">{e.overview}</span>}
                  </span>
                  <span className="pf-ep-side muted small">
                    {p?.watched ? "✓ Watched" : p && p.position >= 30 ? `${clock(p.position)} of ${clock(p.duration)}` : e.air_date ? formatDate(e.air_date) : ""}
                  </span>
                </Link>
              </li>
            );
          })}
        </ol>
      )}
    </section>
  );
}
