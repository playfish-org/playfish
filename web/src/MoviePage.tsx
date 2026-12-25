import { Link, useParams } from "react-router";
import { useQuery } from "@tanstack/react-query";
import MediaHero from "../src/components/MediaHero";
import { Badge, ErrorState, Loading } from "../src/components/ui";
import { languageName, resolutionLabel } from "../src/lib/listView";
import { api } from "./api";
import { clock, progressOf, useProgress } from "./shared";

export default function MoviePage() {
  const id = Number(useParams().id);
  const movie = useQuery({ queryKey: ["movie", id], queryFn: () => api.movie(id) });
  const progress = useProgress();
  if (movie.isPending) return <Loading />;
  if (movie.isError) return <ErrorState error={movie.error} retry={() => void movie.refetch()} />;
  const m = movie.data;
  const p = progressOf(progress, "movie", m.id);
  const resume = p && !p.watched && p.position >= 30;
  return (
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
      actions={
        m.file ? (
          <>
            <Link to={`/play/movie/${m.id}`} className="btn btn-primary">
              ▶ {resume ? `Resume from ${clock(p.position)}` : "Play"}
            </Link>
            {resume && (
              <Link to={`/play/movie/${m.id}?from=0`} className="btn">
                Play from the start
              </Link>
            )}
          </>
        ) : (
          <span className="muted">Not on disk yet.</span>
        )
      }
    >
      <p className="overview">{m.overview}</p>
    </MediaHero>
  );
}
