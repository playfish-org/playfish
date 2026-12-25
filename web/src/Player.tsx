import { useEffect, useRef, useState } from "react";
import { Link, Navigate, useNavigate, useParams, useSearchParams } from "react-router";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Loading } from "../src/components/ui";
import { episodeCode } from "../src/lib/format";
import { api, streamUrl, type SaveProgress } from "./api";
import { clock } from "./shared";

/** How often the position is saved while playing. */
const SAVE_EVERY_MS = 10_000;
/** Saved positions this close to the start or end aren't resumed from. */
const RESUME_MIN = 30;

export default function Player() {
  const { kind, id } = useParams();
  const [search] = useSearchParams();
  const n = Number(id);
  const seriesId = Number(search.get("series")) || null;
  const isMovie = kind === "movie";
  const isEpisode = kind === "episode";
  const movie = useQuery({ queryKey: ["movie", n], queryFn: () => api.movie(n), enabled: isMovie });
  const episode = useQuery({ queryKey: ["episode", n], queryFn: () => api.episode(n), enabled: isEpisode });
  const sid = seriesId ?? episode.data?.series_id ?? null;
  const series = useQuery({ queryKey: ["series", sid], queryFn: () => api.seriesDetail(sid!), enabled: isEpisode && !!sid });
  const saved = useQuery({ queryKey: ["progress", kind, n], queryFn: () => api.progress(isMovie ? "movie" : "episode", n), staleTime: 0, enabled: isMovie || isEpisode });

  if (!isMovie && !isEpisode) return <Navigate to="/" replace />;
  const details = isMovie ? movie : episode;
  if (details.isPending || saved.isPending || (isEpisode && !!sid && series.isPending)) return <div className="pf-player"><Loading /></div>;
  if (details.isError) return <div className="pf-player"><div className="pf-player-msg">Couldn't load this: {String(details.error)}</div></div>;

  let meta: SaveProgress & { title: string; subtitle: string };
  let next: { id: number; label: string } | null = null;
  if (isMovie) {
    const m = movie.data!;
    meta = { position: 0, duration: 0, title: m.title, subtitle: m.year ? String(m.year) : "", poster_url: m.poster_url, series_id: null };
  } else {
    const e = episode.data!;
    const s = series.data;
    meta = { position: 0, duration: 0, title: s?.title ?? "Episode", subtitle: `${episodeCode(e.season, e.episode)} · ${e.title}`, poster_url: s?.poster_url ?? null, series_id: e.series_id };
    const eps = (s?.seasons ?? [])
      .flatMap((g) => g.episodes)
      .filter((x) => x.file && x.season > 0)
      .sort((a, b) => a.season - b.season || a.episode - b.episode);
    const i = eps.findIndex((x) => x.id === e.id);
    if (i >= 0 && i + 1 < eps.length) next = { id: eps[i + 1].id, label: `${episodeCode(eps[i + 1].season, eps[i + 1].episode)} · ${eps[i + 1].title}` };
  }
  const p = saved.data;
  const start = search.get("from") === "0" ? 0 : p && !p.watched && p.position >= RESUME_MIN && p.position < p.duration - RESUME_MIN ? p.position : 0;
  const src = isMovie ? streamUrl.movie(n) : streamUrl.episode(n);
  return <Video key={`${kind}:${n}`} kind={isMovie ? "movie" : "episode"} id={n} src={src} start={start} meta={meta} next={next} seriesId={meta.series_id ?? null} />;
}

function Video({
  kind,
  id,
  src,
  start,
  meta,
  next,
  seriesId,
}: {
  kind: "movie" | "episode";
  id: number;
  src: string;
  start: number;
  meta: SaveProgress & { title: string; subtitle: string };
  next: { id: number; label: string } | null;
  seriesId: number | null;
}) {
  const ref = useRef<HTMLVideoElement>(null);
  const lastSave = useRef(0);
  const metaRef = useRef(meta);
  const navigate = useNavigate();
  const qc = useQueryClient();
  const [error, setError] = useState<string | null>(null);
  const [ended, setEnded] = useState(false);
  const [resumed, setResumed] = useState(start > 0);

  useEffect(() => {
    metaRef.current = meta;
  }, [meta]);

  useEffect(() => {
    const v = ref.current;
    return () => {
      if (v) void saveFrom(v, true);
    };
    // Saving on leaving only; saveFrom reads the latest details from refs.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  async function saveFrom(v: HTMLVideoElement, leaving = false) {
    if (!v.duration || !Number.isFinite(v.duration) || v.currentTime < 1) return;
    lastSave.current = Date.now();
    const m = metaRef.current;
    try {
      await api.saveProgress(kind, id, { ...m, position: v.currentTime, duration: v.duration });
    } finally {
      if (leaving) void qc.invalidateQueries({ queryKey: ["progress"] });
    }
  }

  return (
    <div className="pf-player">
      <div className="pf-player-top">
        <button className="icon-btn" onClick={() => navigate(-1)} aria-label="Back">
          ←
        </button>
        <div className="pf-player-title">
          <strong>{meta.title}</strong>
          <span className="muted small">{meta.subtitle}</span>
        </div>
        {next && (
          <Link to={`/play/episode/${next.id}?series=${seriesId ?? ""}`} replace className="btn btn-sm" title={next.label}>
            Next episode ▶
          </Link>
        )}
      </div>
      {error ? (
        <div className="pf-player-msg">
          <h2>This file won't play in your browser</h2>
          <p className="muted">{error}</p>
          <p className="muted small">
            Playfish plays files as they are for now. Browsers handle H.264 or VP9 video with AAC, MP3 or Opus sound; HEVC (x265), 10-bit video and
            sound like DTS or TrueHD need converting, which Playfish can't do yet.
          </p>
        </div>
      ) : (
        <video
          ref={ref}
          className="pf-video"
          src={src}
          controls
          autoPlay
          playsInline
          onLoadedMetadata={(e) => {
            if (start > 0) e.currentTarget.currentTime = start;
          }}
          onTimeUpdate={(e) => {
            if (Date.now() - lastSave.current > SAVE_EVERY_MS) void saveFrom(e.currentTarget);
          }}
          onPause={(e) => void saveFrom(e.currentTarget)}
          onEnded={(e) => {
            void saveFrom(e.currentTarget);
            setEnded(true);
          }}
          onError={(e) => {
            const code = e.currentTarget.error?.code;
            setError(code === 4 ? "Your browser can't decode this file's video or sound." : code === 2 ? "The file couldn't be read (is the media share mounted in Playfish?)." : `Playback failed (error ${code ?? "?"}).`);
          }}
        />
      )}
      {resumed && !error && (
        <div className="pf-toast">
          Resumed from {clock(start)}
          <button
            className="btn btn-sm"
            onClick={() => {
              if (ref.current) ref.current.currentTime = 0;
              setResumed(false);
            }}
          >
            Start over
          </button>
          <button className="icon-btn" onClick={() => setResumed(false)} aria-label="Dismiss">
            ✕
          </button>
        </div>
      )}
      {ended && next && (
        <div className="pf-next">
          <span className="muted small">Up next</span>
          <strong>{next.label}</strong>
          <Link to={`/play/episode/${next.id}?series=${seriesId ?? ""}`} replace className="btn btn-primary">
            ▶ Play next episode
          </Link>
        </div>
      )}
    </div>
  );
}
