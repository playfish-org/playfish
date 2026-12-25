import { useCallback, useEffect, useRef, useState } from "react";
import { Link, Navigate, useNavigate, useParams, useSearchParams } from "react-router";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Loading, Spinner } from "../src/components/ui";
import { episodeCode, errorMessage } from "../src/lib/format";
import { api, type Caps, type PlaybackInfo, type SaveProgress } from "./api";
import { browserCaps, nativeHls } from "./caps";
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
  return <Video key={`${kind}:${n}`} kind={isMovie ? "movie" : "episode"} id={n} start={start} meta={meta} next={next} seriesId={meta.series_id ?? null} />;
}

const svg = (d: string, fill = false) => (
  <svg viewBox="0 0 24 24" width="22" height="22" aria-hidden fill={fill ? "currentColor" : "none"} stroke={fill ? "none" : "currentColor"} strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
    <path d={d} />
  </svg>
);
const PlayerIcons = {
  play: svg("M7 4.5v15a1 1 0 0 0 1.5.86l12-7.5a1 1 0 0 0 0-1.72l-12-7.5A1 1 0 0 0 7 4.5z", true),
  pause: svg("M6 4h4v16H6zM14 4h4v16h-4z", true),
  volume: svg("M11 5 6 9H2v6h4l5 4zM15.5 8.5a5 5 0 0 1 0 7M19 5a10 10 0 0 1 0 14"),
  muted: svg("M11 5 6 9H2v6h4l5 4zM22 9l-6 6M16 9l6 6"),
  fullscreen: svg("M8 3H5a2 2 0 0 0-2 2v3M21 8V5a2 2 0 0 0-2-2h-3M3 16v3a2 2 0 0 0 2 2h3M16 21h3a2 2 0 0 0 2-2v-3"),
};

/** Asked for when a file the browser was expected to play won't: convert everything. */
const CONVERT_ALL: Caps = { h264: false, hevc: false, vp9: false, av1: false, ac3: false, eac3: false, flac: false, opus: false };

function Video({
  kind,
  id,
  start,
  meta,
  next,
  seriesId,
}: {
  kind: "movie" | "episode";
  id: number;
  start: number;
  meta: SaveProgress & { title: string; subtitle: string };
  next: { id: number; label: string } | null;
  seriesId: number | null;
}) {
  const ref = useRef<HTMLVideoElement>(null);
  const box = useRef<HTMLDivElement>(null);
  const info = useRef<PlaybackInfo | null>(null);
  const directSeek = useRef(0);
  const lastSave = useRef(0);
  const metaRef = useRef(meta);
  const idleTimer = useRef<number | undefined>(undefined);
  const keys = useRef<(e: KeyboardEvent) => void>(() => {});
  const navigate = useNavigate();
  const qc = useQueryClient();
  const [current, setCurrent] = useState<PlaybackInfo | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [time, setTime] = useState(start);
  const [scrub, setScrub] = useState<number | null>(null);
  const [playing, setPlaying] = useState(false);
  const [waiting, setWaiting] = useState(true);
  const [muted, setMuted] = useState(false);
  const [volume, setVolume] = useState(1);
  const [idle, setIdle] = useState(false);
  const [ended, setEnded] = useState(false);
  const [resumed, setResumed] = useState(start > 0);
  const [converted, setConverted] = useState(false);

  useEffect(() => {
    metaRef.current = meta;
  }, [meta]);

  /** Where in the film the video element is. */
  const filmTime = (v: HTMLVideoElement) => (info.current?.mode === "hls" ? info.current.start : 0) + v.currentTime;
  const [mediaDuration, setMediaDuration] = useState(0);
  const duration = current ? (current.mode === "direct" && mediaDuration > 0 ? mediaDuration : current.duration) : 0;

  const save = useCallback(
    async (leaving = false) => {
      const v = ref.current;
      const i = info.current;
      if (!v || !i || !i.duration) return;
      const position = filmTime(v);
      if (position < 1) return;
      lastSave.current = Date.now();
      try {
        await api.saveProgress(kind, id, { ...metaRef.current, position, duration: i.duration });
      } finally {
        if (leaving) void qc.invalidateQueries({ queryKey: ["progress"] });
      }
    },
    [kind, id, qc],
  );

  /** Starts playing from `at` seconds into the film (a new conversion, when one's needed). */
  const open = useCallback(
    async (at: number, caps?: Caps) => {
      try {
        adopt(await api.playback(kind, id, at, caps ?? browserCaps()), at);
      } catch (e) {
        setError(errorMessage(e));
      }
    },
    [kind, id],
  );

  /** Switches to a new way of playing (stopping the conversion it replaces). */
  function adopt(i: PlaybackInfo, at: number) {
    const old = info.current;
    if (old?.session && old.session !== i.session) void api.stopHls(old.session);
    setError(null);
    directSeek.current = i.mode === "direct" ? at : 0;
    info.current = i;
    setCurrent(i);
    setTime(at);
  }

  // Start, and stop the conversion on leaving.
  useEffect(() => {
    api
      .playback(kind, id, start, browserCaps())
      .then((i) => adopt(i, start))
      .catch((e: unknown) => setError(errorMessage(e)));
    return () => {
      void save(true);
      if (info.current?.session) void api.stopHls(info.current.session);
    };
    // Once per title: the component is keyed by it.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Point the video at the stream: the file, Safari's own HLS, or hls.js.
  useEffect(() => {
    const v = ref.current;
    if (!v || !current) return;
    let cancelled = false;
    let destroy = () => {};
    if (current.mode === "direct") {
      v.src = current.url;
    } else {
      // hls.js wherever Media Source works; the browser's own HLS only without it (older iPhones).
      // (Chrome says it plays HLS itself, but its player turns down streams hls.js plays fine.)
      void import("hls.js").then(({ default: Hls }) => {
        if (cancelled) return;
        if (!Hls.isSupported()) {
          if (nativeHls()) v.src = current.url;
          else setError("This browser can't play converted video (no Media Source support).");
          return;
        }
        // Segments can take a few seconds to be made: be patient with them.
        const patient = { maxTimeToFirstByteMs: 60_000, maxLoadTimeMs: 90_000 };
        const policy = { default: { ...patient, timeoutRetry: { maxNumRetry: 2, retryDelayMs: 1000, maxRetryDelayMs: 4000 }, errorRetry: { maxNumRetry: 3, retryDelayMs: 1000, maxRetryDelayMs: 8000 } } };
        const hls = new Hls({ startPosition: 0, maxBufferLength: 60, backBufferLength: 90, fragLoadPolicy: policy, playlistLoadPolicy: policy, manifestLoadPolicy: policy });
        hls.on(Hls.Events.ERROR, (_e, d) => {
          if (d.fatal) setError(`Playback failed (${d.details}).`);
        });
        hls.loadSource(current.url);
        hls.attachMedia(v);
        destroy = () => hls.destroy();
      });
    }
    void v.play().catch(() => undefined);
    return () => {
      cancelled = true;
      destroy();
    };
  }, [current]);

  const toggle = () => {
    const v = ref.current;
    if (!v) return;
    if (v.paused) void v.play();
    else v.pause();
  };

  const seek = (to: number) => {
    const v = ref.current;
    const i = info.current;
    if (!v || !i) return;
    const t = Math.max(0, Math.min(to, (i.duration || to + 1) - 1));
    setTime(t);
    setEnded(false);
    if (i.mode === "direct") {
      v.currentTime = t;
      return;
    }
    // Within what's been converted: just go there. Past it (or before the start): convert from there.
    const rel = t - i.start;
    const end = v.seekable.length ? v.seekable.end(v.seekable.length - 1) : 0;
    if (rel >= 0 && rel <= end) v.currentTime = rel;
    else {
      setWaiting(true);
      void open(t);
    }
  };

  const fullscreen = () => {
    if (document.fullscreenElement) void document.exitFullscreen();
    else void box.current?.requestFullscreen();
  };

  const poke = () => {
    setIdle(false);
    window.clearTimeout(idleTimer.current);
    idleTimer.current = window.setTimeout(() => setIdle(true), 2500);
  };

  // Keys: space/k play or pause, ←/→ 10 seconds, f fullscreen, m mute.
  useEffect(() => {
    keys.current = (e: KeyboardEvent) => {
      const v = ref.current;
      if (!v || (e.target as HTMLElement).tagName === "INPUT") return;
      if (e.key === " " || e.key === "k") toggle();
      else if (e.key === "ArrowRight") seek(filmTime(v) + 10);
      else if (e.key === "ArrowLeft") seek(filmTime(v) - 10);
      else if (e.key === "f") fullscreen();
      else if (e.key === "m") v.muted = !v.muted;
      else return;
      e.preventDefault();
      poke();
    };
  });
  useEffect(() => {
    const on = (e: KeyboardEvent) => keys.current(e);
    document.addEventListener("keydown", on);
    return () => {
      document.removeEventListener("keydown", on);
      window.clearTimeout(idleTimer.current);
    };
  }, []);

  const shown = scrub ?? time;
  return (
    <div ref={box} className={idle && playing ? "pf-player idle" : "pf-player"} onMouseMove={poke}>
      <div className="pf-player-top">
        <button className="icon-btn" onClick={() => navigate(-1)} aria-label="Back">
          ←
        </button>
        <div className="pf-player-title">
          <strong>{meta.title}</strong>
          <span className="muted small">{meta.subtitle}</span>
        </div>
        {current && current.mode === "hls" && (
          <span className="pf-chip" title={current.summary}>
            {current.video === "convert" || current.audio === "convert" ? "Converting" : "Repackaging"}
          </span>
        )}
        {next && (
          <Link to={`/play/episode/${next.id}?series=${seriesId ?? ""}`} replace className="btn btn-sm" title={next.label}>
            Next episode ▶
          </Link>
        )}
      </div>
      {error ? (
        <div className="pf-player-msg">
          <h2>This won't play</h2>
          <p className="muted">{error}</p>
          {current?.mode === "direct" && !converted && (
            <button
              className="btn btn-primary"
              onClick={() => {
                setConverted(true);
                setWaiting(true);
                void open(time, CONVERT_ALL);
              }}
            >
              Convert it instead
            </button>
          )}
        </div>
      ) : (
        <>
          <video
            ref={ref}
            className="pf-video"
            autoPlay
            playsInline
            onClick={toggle}
            onDoubleClick={fullscreen}
            onDurationChange={(e) => setMediaDuration(Number.isFinite(e.currentTarget.duration) ? e.currentTarget.duration : 0)}
            onLoadedMetadata={(e) => {
              if (directSeek.current > 0) e.currentTarget.currentTime = directSeek.current;
              directSeek.current = 0;
            }}
            onTimeUpdate={(e) => {
              setTime(filmTime(e.currentTarget));
              // Playing again after a stall doesn't always say so: moving is enough.
              if (!e.currentTarget.paused && e.currentTarget.readyState >= 3) setWaiting(false);
              if (Date.now() - lastSave.current > SAVE_EVERY_MS) void save();
            }}
            onPlay={() => setPlaying(true)}
            onPause={() => {
              setPlaying(false);
              void save();
            }}
            onWaiting={() => setWaiting(true)}
            onPlaying={() => setWaiting(false)}
            onCanPlay={() => setWaiting(false)}
            onVolumeChange={(e) => {
              setMuted(e.currentTarget.muted);
              setVolume(e.currentTarget.volume);
            }}
            onEnded={() => {
              void save();
              setPlaying(false);
              setEnded(true);
            }}
            onError={(e) => {
              const err = e.currentTarget.error;
              if (!e.currentTarget.getAttribute("src") && !current) return;
              const code = err?.code;
              const what = code === 4 ? "Your browser can't decode this file's video or sound." : code === 2 ? "The file couldn't be read (is the media share mounted in Playfish?)." : `Playback failed (error ${code ?? "?"}).`;
              setError(err?.message ? `${what} (${err.message})` : what);
            }}
          />
          {waiting && (
            <div className="pf-spinner">
              <Spinner />
              {current?.mode === "hls" && <span className="muted small">{current.summary}…</span>}
            </div>
          )}
          <div className="pf-controls">
            <button className="icon-btn" onClick={toggle} aria-label={playing ? "Pause" : "Play"}>
              {playing ? PlayerIcons.pause : PlayerIcons.play}
            </button>
            <span className="pf-time">{clock(shown)}</span>
            <input
              type="range"
              className="pf-seek"
              min={0}
              max={Math.max(1, Math.floor(duration))}
              step={1}
              value={Math.floor(shown)}
              onChange={(e) => setScrub(Number(e.target.value))}
              onPointerUp={() => {
                if (scrub !== null) seek(scrub);
                setScrub(null);
              }}
              onKeyUp={() => {
                if (scrub !== null) seek(scrub);
                setScrub(null);
              }}
              aria-label="Position"
            />
            <span className="pf-time muted">{clock(duration)}</span>
            <button className="icon-btn" onClick={() => ref.current && (ref.current.muted = !ref.current.muted)} aria-label={muted ? "Unmute" : "Mute"}>
              {muted || volume === 0 ? PlayerIcons.muted : PlayerIcons.volume}
            </button>
            <input
              type="range"
              className="pf-volume"
              min={0}
              max={1}
              step={0.05}
              value={muted ? 0 : volume}
              onChange={(e) => {
                const v = ref.current;
                if (!v) return;
                v.volume = Number(e.target.value);
                v.muted = v.volume === 0;
              }}
              aria-label="Volume"
            />
            <button className="icon-btn" onClick={fullscreen} aria-label="Full screen">
              {PlayerIcons.fullscreen}
            </button>
          </div>
        </>
      )}
      {resumed && !error && (
        <div className="pf-toast">
          Resumed from {clock(start)}
          <button
            className="btn btn-sm"
            onClick={() => {
              seek(0);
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
