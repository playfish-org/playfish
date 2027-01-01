// web/src/Player.tsx
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// The player: direct play or converted streams, subtitles, chapters and resume.

import { useCallback, useEffect, useRef, useState } from "react";
import { Link, Navigate, useNavigate, useParams, useSearchParams } from "react-router";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Loading, Spinner } from "@libfish/web/components/ui";
import { episodeCode, errorMessage } from "@libfish/web/lib/format";
import { api, QUALITIES, type VideoKind, type Caps, type Choice, type Markers, type PlaybackInfo, type Prefs, type PreviewManifest, type SaveProgress, type Tracks } from "./api";
import { browserCaps, nativeHls } from "./caps";
import { bridge } from "./tv";
import { clock, NO_POSTER } from "./shared";
import { activeCues, parseVtt, type Cue } from "./vtt";

/** How often the position is saved while playing. */
const SAVE_EVERY_MS = 10_000;
/** After a decode error, playing on the same way is tried this often within this long; then a file
 *  played as it is is converted instead. */
const RECOVER_TRIES = 2;
const RECOVER_WINDOW_MS = 60_000;
/** A jump past what's converted waits this long for more presses before converting from there. */
const SEEK_SETTLE_MS = 700;
/** A lost stream (a network error hls.js gave up on) is started again at most this often. */
const REOPEN_EVERY_MS = 30_000;
/** Saved positions this close to the start or end aren't resumed from. */
const RESUME_MIN = 30;

export default function Player() {
  const { kind, id } = useParams();
  const [search] = useSearchParams();
  const n = Number(id);
  const seriesId = Number(search.get("series")) || null;
  const isMovie = kind === "movie";
  const isEpisode = kind === "episode";
  // (A Live TV recording plays as a film does.)
  const isRecording = kind === "recording";
  const vkind: VideoKind = isMovie ? "movie" : isRecording ? "recording" : "episode";
  const movie = useQuery({ queryKey: ["movie", n], queryFn: () => api.movie(n), enabled: isMovie });
  const episode = useQuery({ queryKey: ["episode", n], queryFn: () => api.episode(n), enabled: isEpisode });
  const recording = useQuery({ queryKey: ["recording", n], queryFn: () => api.recording(n), enabled: isRecording });
  const sid = seriesId ?? episode.data?.series_id ?? null;
  const series = useQuery({ queryKey: ["series", sid], queryFn: () => api.seriesDetail(sid!), enabled: isEpisode && !!sid });
  const saved = useQuery({ queryKey: ["progress", kind, n], queryFn: () => api.progress(vkind, n), staleTime: 0, enabled: isMovie || isEpisode || isRecording });
  const playlistId = Number(search.get("playlist")) || null;
  const pos = Number(search.get("pos") ?? -1);
  const playlist = useQuery({ queryKey: ["playlist", playlistId], queryFn: () => api.playlist(playlistId!), enabled: !!playlistId });
  const tracks = useQuery({ queryKey: ["tracks", kind, n], queryFn: () => api.tracks(vkind, n), enabled: isMovie || isEpisode || isRecording, retry: false });
  const prefs = useQuery({ queryKey: ["prefs"], queryFn: api.prefs });

  if (!isMovie && !isEpisode && !isRecording) return <Navigate to="/" replace />;
  const details = isMovie ? movie : isRecording ? recording : episode;
  if (details.isPending || saved.isPending || tracks.isPending || prefs.isPending || (isEpisode && !!sid && series.isPending)) return <div className="pf-player"><Loading /></div>;
  if (details.isError) return <div className="pf-player"><div className="pf-player-msg">Couldn't load this: {String(details.error)}</div></div>;

  let meta: SaveProgress & { title: string; subtitle: string };
  let next: Next | null = null;
  if (isRecording) {
    const rec = recording.data!;
    const day = new Date(rec.start * 1000).toLocaleDateString([], { weekday: "short", month: "short", day: "numeric" });
    meta = { position: 0, duration: 0, title: rec.title, subtitle: [rec.episode, `${rec.channel_name}, ${day}`].filter(Boolean).join(" · "), poster_url: null, series_id: null };
  } else if (isMovie) {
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
    if (i >= 0 && i + 1 < eps.length) next = { id: eps[i + 1].id, label: `${episodeCode(eps[i + 1].season, eps[i + 1].episode)} · ${eps[i + 1].title}`, kind: "episode", query: `series=${e.series_id}` };
  }
  // In a playlist, "next" is its next video.
  if (playlistId && playlist.data) {
    const entries = playlist.data.entries;
    const after = entries.slice(pos + 1).findIndex((e) => e.kind !== "track");
    const e = after >= 0 ? entries[pos + 1 + after] : undefined;
    next = e ? { id: e.item_id, label: `${e.title}${e.subtitle ? ` · ${e.subtitle}` : ""}`, kind: e.kind as "movie" | "episode", query: `playlist=${playlistId}&pos=${pos + 1 + after}${e.kind === "episode" && e.parent_id ? `&series=${e.parent_id}` : ""}` } : null;
  }
  const p = saved.data;
  const start = search.get("from") === "0" ? 0 : p && !p.watched && p.position >= RESUME_MIN && p.position < p.duration - RESUME_MIN ? p.position : 0;
  const t: Tracks = tracks.data ?? { duration: 0, audio: [], subtitles: [], chapters: [] };
  const pr: Prefs = prefs.data ?? { audio_language: null, subtitle_language: null, subtitle_mode: "forced", subtitle_size: "medium", quality: "original", autoplay_next: true, home: null };
  return (
    <Video
      key={`${kind}:${n}`}
      kind={vkind}
      id={n}
      start={start}
      meta={meta}
      next={next}
      tracks={t}
      prefs={pr}
      initial={firstChoice(t, pr)}
    />
  );
}

/**
 * The sound track and subtitles to start with, from someone's preferences: the sound in their
 * language (else the file's default), and subtitles as their subtitle mode says. Text subtitles
 * are preferred to pictures, which mean converting the video.
 */
export function firstChoice(t: Tracks, p: Prefs): Choice {
  const audio = (p.audio_language && t.audio.find((a) => a.language === p.audio_language)) || t.audio.find((a) => a.default) || t.audio[0];
  const lang = p.subtitle_language ?? audio?.language ?? null;
  const mine = t.subtitles.filter((s) => !lang || s.language === lang).sort((a, b) => Number(b.text) - Number(a.text));
  const forced = mine.find((s) => s.forced);
  const full = mine.find((s) => !s.forced && !s.sdh) ?? mine.find((s) => !s.forced);
  const foreign = !!audio?.language && !!lang && audio.language !== lang;
  const sub = p.subtitle_mode === "always" ? (full ?? forced) : p.subtitle_mode === "foreign" ? (foreign ? (full ?? forced) : forced) : p.subtitle_mode === "forced" ? forced : undefined;
  return { audio: audio?.index ?? null, subtitle: sub?.id ?? null, quality: p.quality };
}

/** A thumbnail, the time and the chapter above the timeline where the pointer is. */
function SeekPreview({ t, x, ratio, manifest, sheetUrl, chapter }: { t: number; x?: number; ratio: number; manifest: PreviewManifest | null; sheetUrl: (n: number) => string; chapter?: string }) {
  let thumb = null;
  if (manifest) {
    const i = Math.min(manifest.count - 1, Math.max(0, Math.floor(t / manifest.interval)));
    const perSheet = manifest.columns * manifest.rows;
    const sheet = Math.floor(i / perSheet);
    const cell = i % perSheet;
    if (sheet < manifest.sheets)
      thumb = (
        <div
          className="pf-thumb"
          style={{
            width: manifest.width,
            height: manifest.height,
            backgroundImage: `url("${sheetUrl(sheet)}")`,
            backgroundPosition: `-${(cell % manifest.columns) * manifest.width}px -${Math.floor(cell / manifest.columns) * manifest.height}px`,
          }}
        />
      );
  }
  return (
    <div className="pf-seek-preview" style={x === undefined ? { left: `${ratio * 100}%` } : { left: x }}>
      {thumb}
      <span>
        {chapter && <span className="pf-seek-chapter">{chapter}</span>}
        {clock(t)}
      </span>
    </div>
  );
}

/** "Skip intro" while the intro plays; "Skip credits" (to the next episode, if any) during them. */
function SkipButtons({ time, markers, onSeek, next }: { time: number; markers: Markers | undefined; onSeek: (t: number) => void; next: Next | null }) {
  const navigate = useNavigate();
  const intro = markers?.intro;
  const credits = markers?.credits;
  const showing = intro && time >= intro.start && time < intro.end - 2 ? "intro" : credits && time >= credits.start && time < credits.end - 2 ? "credits" : null;
  // On a TV the button takes the focus when it appears, so one press of OK skips (as on Netflix).
  const button = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    const a = document.activeElement;
    if (showing && document.documentElement.classList.contains("remote") && (!a || a === document.body)) button.current?.focus();
  }, [showing]);
  if (showing === "intro" && intro)
    return (
      <button ref={button} className="pf-skip" onClick={() => onSeek(intro.end)}>
        Skip intro ⏭
      </button>
    );
  if (showing === "credits" && credits)
    return (
      <button ref={button} className="pf-skip" onClick={() => (next ? navigate(nextLink(next), { replace: true }) : onSeek(credits.end - 1))}>
        {next ? "Skip credits · next ⏭" : "Skip credits ⏭"}
      </button>
    );
  return null;
}

/** What plays after this: the next episode, or the next video in a playlist. */
interface Next { id: number; label: string; kind: "movie" | "episode"; query: string }
const nextLink = (n: Next) => `/play/${n.kind}/${n.id}?${n.query}`;

/** What in a choice changes how the file is played (subtitle files beside it don't). */
const serverKey = (c: Choice) => `${c.audio}|${c.subtitle?.startsWith("e") ? c.subtitle : ""}|${c.quality}`;

/** A transparent pixel, for the video's picture before it starts. */

const SPEEDS = [0.5, 0.75, 1, 1.25, 1.5, 2];
/** Seconds before the next episode starts by itself. */
const AUTOPLAY_SECONDS = 10;

/** A subtitle cue's text as HTML: escaped, with its line breaks and i/b/u kept. */
function cueHtml(text: string): string {
  const esc = text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  return esc.replace(/&lt;(\/?[ibu])&gt;/g, "<$1>").replace(/\n/g, "<br>");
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
  settings: svg("M12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 0 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 0 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 0 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 0 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z"),
};

/** Asked for when a file the browser was expected to play won't: convert everything. */
const CONVERT_ALL: Caps = { h264: false, hevc: false, vp9: false, av1: false, ac3: false, eac3: false, flac: false, opus: false };

function Video({
  kind,
  id,
  start,
  meta,
  next,
  tracks,
  prefs,
  initial,
}: {
  kind: VideoKind;
  id: number;
  start: number;
  meta: SaveProgress & { title: string; subtitle: string };
  next: Next | null;
  tracks: Tracks;
  prefs: Prefs;
  initial: Choice;
}) {
  const ref = useRef<HTMLVideoElement>(null);
  const box = useRef<HTMLDivElement>(null);
  const info = useRef<PlaybackInfo | null>(null);
  const directSeek = useRef(0);
  const lastSave = useRef(0);
  // Where in the film it is, kept as it plays: what's saved on leaving, when the video element is
  // already gone (React lets go of it before the clean-up below runs, so it can't be asked).
  const lastPos = useRef(start);
  const metaRef = useRef(meta);
  const idleTimer = useRef<number | undefined>(undefined);
  const keys = useRef<(e: KeyboardEvent) => void>(() => {});
  // A jump past what's converted, waiting for the remote's presses to stop (one new conversion,
  // not one a press), and when.
  const pendingSeek = useRef<number | null>(null);
  const seekTimer = useRef<number | undefined>(undefined);
  // When a lost stream was last started again (once in a while, not in a loop).
  const lastReopen = useRef(0);
  // When playing on after a decode error was last tried (recover).
  const recoveries = useRef<number[]>([]);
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
  const [converted, setConverted] = useState(false);
  const [choice, setChoice] = useState<Choice>(initial);
  const choiceRef = useRef<Choice>(initial);
  const [menu, setMenu] = useState(false);
  // Escape (and a TV remote's Back) closes the menu, back to its button.
  useEffect(() => {
    if (!menu) return;
    const key = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      e.stopPropagation();
      setMenu(false);
      document.querySelector<HTMLElement>('.pf-controls button[aria-label="Sound, subtitles and quality"]')?.focus();
    };
    document.addEventListener("keydown", key, true);
    return () => document.removeEventListener("keydown", key, true);
  }, [menu]);
  const [speed, setSpeed] = useState(1);
  const [countdown, setCountdown] = useState<number | null>(null);
  // Subtitle cues (times in the film), for the subtitles and stream they were read for.
  const [cues, setCues] = useState<{ key: string; cues: Cue[] }>({ key: "", cues: [] });
  const [hover, setHover] = useState<{ x: number; t: number } | null>(null);
  // Intro and credits, and the timeline's thumbnails: asked again while they're still being made.
  const markers = useQuery({ queryKey: ["markers", kind, id], queryFn: () => api.markers(kind, id), refetchInterval: (q) => (q.state.data?.pending ? 15_000 : false), retry: false });
  const previews = useQuery({ queryKey: ["previews", kind, id], queryFn: () => api.previews(kind, id), refetchInterval: (q) => (q.state.data ? false : 30_000), retry: false });
  const subsBox = useRef<HTMLDivElement>(null);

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
      if (!i || !i.duration || (!v && !leaving)) return;
      const position = v && !leaving ? filmTime(v) : lastPos.current;
      if (position < 1) return;
      lastSave.current = Date.now();
      try {
        const r = await api.saveProgress(kind, id, { ...metaRef.current, position, duration: i.duration, paused: leaving || !v || v.paused });
        if (r?.stopped && !leaving) {
          v?.pause();
          setError(`${r.stopped}. You can start it again later.`);
        }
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
        adopt(await api.playback(kind, id, at, caps ?? browserCaps(), choiceRef.current), at);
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
    lastPos.current = at;
    // (The first save comes after a while of playing, not straight away: that'd only repeat `at`.)
    lastSave.current = Date.now();
  }

  /**
   * After a decode error (often after jumping about: the TV's decoder gives up): carry on where it
   * was, playing the same way (the file again, or a new conversion), a couple of times a minute;
   * then a file played as it is is converted instead. False: nothing left to try, say so.
   */
  const recover = (): boolean => {
    const i = info.current;
    if (!i) return false;
    const now = Date.now();
    // (The video and hls.js can both report the same error: once is enough.)
    if (now - (recoveries.current.at(-1) ?? 0) < 1500) return true;
    recoveries.current = recoveries.current.filter((t) => now - t < RECOVER_WINDOW_MS);
    const at = lastPos.current;
    if (recoveries.current.length < RECOVER_TRIES) {
      recoveries.current.push(now);
      setWaiting(true);
      if (i.mode === "direct") adopt({ ...i }, at);
      else void open(at);
      return true;
    }
    if (i.mode === "direct" && !converted) {
      recoveries.current.push(now);
      setConverted(true);
      setWaiting(true);
      void open(at, CONVERT_ALL);
      return true;
    }
    return false;
  };
  // (For hls.js's handler, set up once a stream: the latest recover, which knows what's converted.)
  const recoverRef = useRef(recover);
  useEffect(() => {
    recoverRef.current = recover;
  });

  // Start, and stop the conversion on leaving.
  useEffect(() => {
    api
      .playback(kind, id, start, browserCaps(), choiceRef.current)
      .then((i) => adopt(i, start))
      .catch((e: unknown) => setError(errorMessage(e)));
    // Gone to the background (the TV's Home button, another app): saved then too, as the page may
    // not be back.
    const hidden = () => document.visibilityState === "hidden" && void save();
    document.addEventListener("visibilitychange", hidden);
    return () => {
      document.removeEventListener("visibilitychange", hidden);
      void save(true);
      bridge()?.keepAwake(false);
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
          if (!d.fatal) return;
          // The conversion is gone (stopped while the TV slept, say): start it again where it was,
          // once in a while.
          if (d.type === Hls.ErrorTypes.NETWORK_ERROR && Date.now() - lastReopen.current > REOPEN_EVERY_MS) {
            lastReopen.current = Date.now();
            setWaiting(true);
            void open(lastPos.current);
            return;
          }
          if (d.type === Hls.ErrorTypes.MEDIA_ERROR && recoverRef.current()) return;
          setError(`Playback failed (${d.details}).`);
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
    // (open is the same for the title: the component is keyed by it.)
  }, [current, open]);

  const toggle = () => {
    const v = ref.current;
    if (!v) return;
    if (v.paused) void v.play();
    else v.pause();
  };

  /** Picks another sound track, subtitles or quality: played afresh from here when it matters. */
  const change = (next: Partial<Choice>) => {
    const was = choiceRef.current;
    const now = { ...was, ...next };
    choiceRef.current = now;
    setChoice(now);
    setMenu(false);
    const v = ref.current;
    if (v && serverKey(was) !== serverKey(now)) {
      setWaiting(true);
      void open(filmTime(v));
    }
  };

  const subKey = `${choice.subtitle ?? ""}|${current?.session ?? current?.url ?? ""}`;
  const subTrack = tracks.subtitles.find((t) => t.id === choice.subtitle);

  // Text subtitles: a file beside the video (read once), or a track inside it that the
  // conversion writes as it goes (read again every few seconds).
  useEffect(() => {
    if (!subTrack?.text || !current) return;
    const key = subKey;
    let stop = false;
    let timer: number | undefined;
    const load = async (url: string, offset: number) => {
      try {
        const r = await fetch(url, { credentials: "include" });
        if (r.ok && !stop) setCues({ key, cues: parseVtt(await r.text(), offset) });
      } catch {
        /* try again next time */
      }
    };
    if (subTrack.url) void load(subTrack.url, 0);
    else if (current.session) {
      const url = `/api/hls/${current.session}/subs.vtt`;
      const tick = () => {
        void load(url, current.start);
        timer = window.setTimeout(tick, 4000);
      };
      tick();
    }
    return () => {
      stop = true;
      window.clearTimeout(timer);
    };
  }, [subKey, subTrack, current]);

  // Draw the cues showing now (every frame, without re-rendering the player).
  useEffect(() => {
    const list = cues.key === subKey && subTrack?.text ? cues.cues : [];
    let raf = 0;
    let last = "";
    const draw = () => {
      const v = ref.current;
      const box = subsBox.current;
      if (v && box) {
        const html = activeCues(list, filmTime(v)).map((c) => cueHtml(c.text)).join("<br>");
        if (html !== last) {
          box.innerHTML = html ? `<span>${html}</span>` : "";
          last = html;
        }
      }
      raf = requestAnimationFrame(draw);
    };
    raf = requestAnimationFrame(draw);
    return () => cancelAnimationFrame(raf);
  }, [cues, subKey, subTrack]);

  // The next episode by itself, after a countdown.
  useEffect(() => {
    if (countdown === null) return;
    if (countdown <= 0) {
      if (next) navigate(nextLink(next), { replace: true });
      return;
    }
    const t = window.setTimeout(() => setCountdown((c) => (c === null ? null : c - 1)), 1000);
    return () => window.clearTimeout(t);
  }, [countdown, next, navigate]);

  const seek = (to: number) => {
    const v = ref.current;
    const i = info.current;
    if (!v || !i) return;
    const t = Math.max(0, Math.min(to, (i.duration || to + 1) - 1));
    setTime(t);
    setEnded(false);
    window.clearTimeout(seekTimer.current);
    pendingSeek.current = null;
    if (i.mode === "direct") {
      v.currentTime = t;
      return;
    }
    // Within what's been converted: just go there. Past it (or before the start): convert from
    // there, once the presses stop (holding → would otherwise start a conversion a press).
    const rel = t - i.start;
    const end = v.seekable.length ? v.seekable.end(v.seekable.length - 1) : 0;
    if (rel >= 0 && rel <= end) v.currentTime = rel;
    else {
      setWaiting(true);
      pendingSeek.current = t;
      seekTimer.current = window.setTimeout(() => {
        pendingSeek.current = null;
        void open(t);
      }, SEEK_SETTLE_MS);
    }
  };

  /** Where the film is, or is about to be (a jump waiting for the presses to stop). */
  const here = (v: HTMLVideoElement) => pendingSeek.current ?? filmTime(v);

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
      // (With a TV remote: OK plays or pauses, Down goes to the controls, media keys work.)
      const onControl = document.activeElement && document.activeElement !== document.body && document.activeElement !== v;
      if (onControl) return;
      if (e.key === " " || e.key === "k" || e.key === "Enter" || e.key === "MediaPlayPause") toggle();
      else if (e.key === "MediaPlay") void v.play();
      else if (e.key === "MediaPause") v.pause();
      else if (e.key === "ArrowRight") seek(here(v) + 10);
      else if (e.key === "ArrowLeft") seek(here(v) - 10);
      else if (e.key === "MediaFastForward") seek(here(v) + 30);
      else if (e.key === "MediaRewind") seek(here(v) - 30);
      else if (e.key === "MediaTrackNext" && next) navigate(nextLink(next), { replace: true });
      else if (e.key === "ArrowDown" || e.key === "ArrowUp") document.querySelector<HTMLElement>(".pf-controls button")?.focus();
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
      window.clearTimeout(seekTimer.current);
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
        {next && (
          <Link to={nextLink(next)} replace className="btn btn-sm" title={next.label}>
            {next.kind === "episode" && !next.query.includes("playlist") ? "Next episode ▶" : "Next ▶"}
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
            // An empty picture until the first frame: without one, Android's web view shows its own
            // placeholder (a grey play button on white).
            poster={NO_POSTER}
            autoPlay
            playsInline
            onClick={toggle}
            onDoubleClick={fullscreen}
            onDurationChange={(e) => setMediaDuration(Number.isFinite(e.currentTarget.duration) ? e.currentTarget.duration : 0)}
            onLoadedMetadata={(e) => {
              if (directSeek.current > 0) e.currentTarget.currentTime = directSeek.current;
              directSeek.current = 0;
              e.currentTarget.playbackRate = speed;
            }}
            onTimeUpdate={(e) => {
              // (Not while a jump waits: the bar shows where it's going.)
              if (pendingSeek.current === null) setTime(filmTime(e.currentTarget));
              // (Not before it has started: a new stream reads 0 until its first frame.)
              if (e.currentTarget.currentTime > 0 && directSeek.current === 0) lastPos.current = filmTime(e.currentTarget);
              // Playing again after a stall doesn't always say so: moving is enough.
              if (!e.currentTarget.paused && e.currentTarget.readyState >= 3) setWaiting(false);
              if (Date.now() - lastSave.current > SAVE_EVERY_MS) void save();
            }}
            onPlay={() => {
              setPlaying(true);
              bridge()?.keepAwake(true);
            }}
            onPause={() => {
              setPlaying(false);
              bridge()?.keepAwake(false);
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
              if (next && prefs.autoplay_next) setCountdown(AUTOPLAY_SECONDS);
            }}
            onError={(e) => {
              const err = e.currentTarget.error;
              if (!e.currentTarget.getAttribute("src") && !current) return;
              const code = err?.code;
              if (code === 3 && recover()) return;
              const what = code === 4 ? "Your browser can't decode this file's video or sound." : code === 2 ? "The file couldn't be read (is the media share mounted in Playfish?)." : `Playback failed (error ${code ?? "?"}).`;
              setError(err?.message ? `${what} (${err.message})` : what);
            }}
          />
          <div ref={subsBox} className={`pf-subs pf-subs-${prefs.subtitle_size}`} aria-live="off" />
          {waiting && (
            <div className="pf-spinner">
              <Spinner />
            </div>
          )}
          <div className="pf-controls">
            <button className="icon-btn" onClick={toggle} aria-label={playing ? "Pause" : "Play"}>
              {playing ? PlayerIcons.pause : PlayerIcons.play}
            </button>
            <span className="pf-time">{clock(shown)}</span>
            <div
              className="pf-seekwrap"
              onMouseMove={(e) => {
                const r = e.currentTarget.getBoundingClientRect();
                const x = Math.min(Math.max(e.clientX - r.left, 0), r.width);
                setHover({ x, t: (x / r.width) * duration });
              }}
              onMouseLeave={() => setHover(null)}
            >
              {duration > 0 &&
                tracks.chapters.slice(1).map((c) => <span key={c.start} className="pf-chapter-tick" style={{ left: `${(c.start / duration) * 100}%` }} />)}
              {(hover || scrub !== null) && duration > 0 && (
                <SeekPreview
                  t={scrub ?? hover!.t}
                  x={scrub !== null ? undefined : hover!.x}
                  ratio={(scrub ?? hover!.t) / duration}
                  manifest={previews.data ?? null}
                  sheetUrl={(n) => `/api/previews/${kind}/${id}/${n}.jpg`}
                  chapter={tracks.chapters.findLast((c) => c.start <= (scrub ?? hover!.t))?.title}
                />
              )}
            <input
              type="range"
              className="pf-seek"
              tabIndex={document.documentElement.classList.contains("remote") ? -1 : undefined}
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
            </div>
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
            <button className={menu ? "icon-btn on" : "icon-btn"} onClick={() => setMenu((m) => !m)} aria-label="Sound, subtitles and quality" aria-expanded={menu}>
              {PlayerIcons.settings}
            </button>
            <button className="icon-btn" onClick={fullscreen} aria-label="Full screen">
              {PlayerIcons.fullscreen}
            </button>
          </div>
          {menu && (
            <div className="pf-menu" role="dialog" aria-label="Sound, subtitles and quality">
              {tracks.audio.length > 1 && (
                <section>
                  <h4>Sound</h4>
                  {tracks.audio.map((a) => (
                    <button key={a.index} className={choice.audio === a.index ? "on" : ""} onClick={() => change({ audio: a.index })}>
                      {a.label}
                    </button>
                  ))}
                </section>
              )}
              <section>
                <h4>Subtitles</h4>
                <button className={choice.subtitle === null ? "on" : ""} onClick={() => change({ subtitle: null })}>
                  Off
                </button>
                {tracks.subtitles.map((t) => (
                  <button key={t.id} className={choice.subtitle === t.id ? "on" : ""} onClick={() => change({ subtitle: t.id })} title={t.text ? undefined : "Drawn into the picture: the video is converted"}>
                    {t.label}
                    {!t.text && <span className="muted small"> · drawn in</span>}
                  </button>
                ))}
              </section>
              {tracks.chapters.length > 1 && (
                <section>
                  <h4>Chapters</h4>
                  {tracks.chapters.map((c) => (
                    <button
                      key={c.start}
                      className={time >= c.start && time < c.end ? "on" : ""}
                      onClick={() => {
                        setMenu(false);
                        seek(c.start);
                      }}
                    >
                      <span className="muted small">{clock(c.start)}</span> {c.title}
                    </button>
                  ))}
                </section>
              )}
              <section>
                <h4>Quality</h4>
                {QUALITIES.map(([q, label]) => (
                  <button key={q} className={choice.quality === q ? "on" : ""} onClick={() => change({ quality: q })}>
                    {label}
                  </button>
                ))}
              </section>
              <section>
                <h4>Speed</h4>
                <div className="pf-speeds">
                  {SPEEDS.map((x) => (
                    <button
                      key={x}
                      className={speed === x ? "on" : ""}
                      onClick={() => {
                        setSpeed(x);
                        if (ref.current) ref.current.playbackRate = x;
                      }}
                    >
                      {x === 1 ? "Normal" : `${x}×`}
                    </button>
                  ))}
                </div>
              </section>
              {/* How it's being played, for the curious (e.g. "Converting video HEVC 10-bit HDR → 1080p H.264"). */}
              {current && <p className="pf-menu-info muted small">{current.mode === "direct" ? "Playing the file as it is" : current.summary}</p>}
            </div>
          )}
        </>
      )}
      {!error && <SkipButtons time={time} markers={markers.data} onSeek={seek} next={next} />}
      {ended && next && (
        <div className="pf-next">
          <span className="muted small">{countdown !== null ? `Up next in ${countdown} s` : "Up next"}</span>
          <strong>{next.label}</strong>
          <div className="pf-next-actions">
            <Link to={nextLink(next)} replace className="btn btn-primary">
              ▶ Play now
            </Link>
            {countdown !== null && (
              <button className="btn" onClick={() => setCountdown(null)}>
                Cancel
              </button>
            )}
          </div>
        </div>
      )}
    </div>
  );
}
