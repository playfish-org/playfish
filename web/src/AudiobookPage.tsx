// web/src/AudiobookPage.tsx
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// An audiobook's page: Resume where you left off, its chapters, and a player for long listening.
// A series' page: its books in order, and the one to go on with.

import { useEffect, useRef, useState } from "react";
import { Link, useParams } from "react-router";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import MediaHero from "@libfish/web/components/MediaHero";
import { EmptyState, ErrorState, Loading } from "@libfish/web/components/ui";
import { api, streamUrl, type AudiobookDetail, type Progress } from "./api";
import { AudiobookCard, authorsOf, clock, length, ManageInBlofish, progressOf, seriesOrder, useProgress } from "./shared";

/** Listening speeds, as the speed button steps through them. */
const SPEEDS = [1, 1.1, 1.25, 1.5, 1.75, 2, 0.8, 0.9];
const SPEED_KEY = "playfish.audiobookSpeed";
/** Sleep timer steps, minutes (0: off). */
const SLEEP = [0, 15, 30, 45, 60];
/** How often the place is saved while listening. */
const SAVE_EVERY_MS = 15_000;
/** How far the skip buttons go, seconds. */
const SKIP = 30;

export function AudiobookPage() {
  const id = Number(useParams().id);
  const book = useQuery({ queryKey: ["audiobook", id], queryFn: () => api.audiobook(id) });
  const saved = useQuery({ queryKey: ["progress", "audiobook", id], queryFn: () => api.progress("audiobook", id) });
  if (book.isPending || saved.isPending) return <Loading />;
  if (book.isError) return <ErrorState error={book.error} retry={() => void book.refetch()} />;
  return <Book key={id} b={book.data} saved={saved.data ?? null} />;
}

const seriesCollator = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });

/** A series of audiobooks: its books in order, and a button for the one to listen to next. */
export function AudiobookSeriesPage() {
  const name = useParams().name ?? "";
  const books = useQuery({ queryKey: ["audiobooks"], queryFn: api.audiobooks });
  const progress = useProgress();
  if (books.isPending) return <Loading />;
  if (books.isError) return <ErrorState error={books.error} retry={() => void books.refetch()} />;
  const key = name.trim().toLowerCase();
  const list = books.data.filter((b) => b.series?.trim().toLowerCase() === key).sort((a, b) => seriesCollator.compare(seriesOrder(a)!, seriesOrder(b)!));
  if (!list.length) return <EmptyState title="No such series" />;
  const p = (b: (typeof list)[number]) => progressOf(progress, "audiobook", b.id);
  // Next: the book most recently listened to and not finished; else the first not finished.
  const going = list.filter((b) => p(b) && !p(b)!.watched).sort((a, b) => (p(b)!.updated_at > p(a)!.updated_at ? 1 : -1))[0];
  const next = going ?? list.find((b) => !p(b)?.watched);
  const minutes = list.reduce((n, b) => n + (b.runtime_min ?? 0), 0);
  const finished = list.filter((b) => p(b)?.watched).length;
  return (
    <MediaHero
      title={list[0].series!.trim()}
      year={null}
      posterUrl={list[0].cover_url}
      backdropUrl={null}
      kind="audiobook"
      square
      facts={
        <>
          {authorsOf(list)}
          <span className="muted">
            {` · ${list.length} books`}
            {minutes > 0 && ` · ${length(minutes * 60)}`}
            {finished > 0 && ` · ${finished} finished`}
          </span>
        </>
      }
      actions={
        next && (
          <Link className="btn btn-primary" to={`/audiobook/${next.id}`}>
            ▶ {going ? "Continue" : finished ? "Next" : "Start"}: {next.title}
          </Link>
        )
      }
    >
      <div className="poster-grid pf-series-books">
        {list.map((b) => (
          <AudiobookCard key={b.id} b={b} p={p(b)} />
        ))}
      </div>
    </MediaHero>
  );
}

/** Where each part starts in the book. */
const startsOf = (b: AudiobookDetail) => b.parts.map((_, i) => b.parts.slice(0, i).reduce((n, p) => n + p.duration, 0));

/** The chapter playing at `t` (its index). */
const chapterAt = (b: AudiobookDetail, t: number) => Math.max(0, b.chapters.findLastIndex((c) => c.start <= t + 0.5));

function Book({ b, saved }: { b: AudiobookDetail; saved: Progress | null }) {
  const qc = useQueryClient();
  const audio = useRef<HTMLAudioElement>(null);
  const starts = startsOf(b);
  // The part loaded in the player (null: the player isn't open), and where in it to go once it's loaded.
  const [part, setPart] = useState<number | null>(null);
  const pending = useRef<number | null>(null);
  const [playing, setPlaying] = useState(false);
  const [at, setAt] = useState(saved && !saved.watched ? saved.position : 0);
  const [speed, setSpeed] = useState(() => Number(localStorage.getItem(SPEED_KEY)) || 1);
  const [sleep, setSleep] = useState(0);
  // (For the handlers set up once: the latest place, whether it's playing, and save.)
  const atRef = useRef(at);
  const playingRef = useRef(playing);
  const lastSave = useRef(0);
  const total = b.duration;
  const chapter = chapterAt(b, at);
  const resumable = saved && !saved.watched && saved.position > 5;

  const save = (paused: boolean) => {
    lastSave.current = Date.now();
    const position = atRef.current;
    if (position < 5 && !saved) return;
    void api
      .saveProgress("audiobook", b.id, { position, duration: total, paused, title: b.title, subtitle: b.author_name, poster_url: b.cover_url })
      .then(() => paused && void qc.invalidateQueries({ queryKey: ["progress"] }));
  };
  const saveRef = useRef(save);
  useEffect(() => {
    atRef.current = at;
    playingRef.current = playing;
    saveRef.current = save;
  });

  /** Goes to `t` seconds into the book (the part it's in, then the place in it). */
  const seek = (t: number) => {
    const to = Math.min(Math.max(0, t), Math.max(0, total - 0.5));
    const i = Math.max(0, starts.findLastIndex((s) => s <= to));
    setAt(to);
    if (i === part && audio.current) audio.current.currentTime = to - starts[i];
    else {
      pending.current = to - starts[i];
      setPart(i);
    }
  };
  const play = (t: number) => {
    seek(t);
    setPlaying(true);
    void audio.current?.play().catch(() => {});
  };
  const toggle = () => {
    const a = audio.current;
    if (!a) return;
    if (a.paused) void a.play().catch(() => {});
    else a.pause();
  };

  // Save on leaving the page or hiding it (closing the tab, switching apps on a phone).
  useEffect(() => {
    const hidden = () => document.visibilityState === "hidden" && saveRef.current(true);
    document.addEventListener("visibilitychange", hidden);
    return () => {
      document.removeEventListener("visibilitychange", hidden);
      if (playingRef.current) saveRef.current(true);
    };
  }, []);

  useEffect(() => {
    if (audio.current) audio.current.playbackRate = speed;
    localStorage.setItem(SPEED_KEY, String(speed));
  }, [speed]);

  // The sleep timer: pauses after so many minutes (counted from when it's set).
  useEffect(() => {
    if (!sleep) return;
    const t = window.setTimeout(() => {
      audio.current?.pause();
      setSleep(0);
    }, sleep * 60_000);
    return () => window.clearTimeout(t);
  }, [sleep]);

  // The phone's lock screen and headphone buttons.
  useEffect(() => {
    if (!("mediaSession" in navigator) || part === null) return;
    const ms = navigator.mediaSession;
    ms.metadata = new MediaMetadata({ title: b.title, artist: b.author_name, album: b.chapters[chapterAt(b, atRef.current)]?.title ?? "" });
    ms.setActionHandler("seekbackward", () => seek(atRef.current - SKIP));
    ms.setActionHandler("seekforward", () => seek(atRef.current + SKIP));
    return () => {
      ms.setActionHandler("seekbackward", null);
      ms.setActionHandler("seekforward", null);
    };
  });

  const prevChapter = () => seek(at - b.chapters[chapter].start > 3 || chapter === 0 ? b.chapters[chapter].start : b.chapters[chapter - 1].start);
  const nextChapter = () => chapter + 1 < b.chapters.length && seek(b.chapters[chapter + 1].start);
  const series = b.series ? `${b.series}${b.series_position ? ` #${b.series_position}` : ""}` : null;

  return (
    <MediaHero
      title={b.title}
      year={b.year}
      posterUrl={b.cover_url}
      backdropUrl={null}
      kind="audiobook"
      square
      facts={
        <>
          {b.author_name}
          <span className="muted">
            {b.narrators.length > 0 && ` · read by ${b.narrators.join(", ")}`}
            {series && ` · ${series}`}
            {total > 0 && ` · ${length(total)}`}
          </span>
        </>
      }
      actions={
        <>
          {resumable ? (
            <>
              <button className="btn btn-primary" onClick={() => play(saved.position)}>
                ▶ Resume · {length(total - saved.position)} left
              </button>
              <button className="btn" onClick={() => play(0)}>
                Start over
              </button>
            </>
          ) : (
            <button className="btn btn-primary" onClick={() => play(0)}>
              ▶ {saved?.watched ? "Listen again" : "Play"}
            </button>
          )}
          <ManageInBlofish path={`/books/${b.id}`} />
        </>
      }
    >
      {b.subtitle && <p className="muted">{b.subtitle}</p>}
      {b.overview && <p className="overview">{b.overview.replace(/<[^>]+>/g, " ")}</p>}
      {resumable && part === null && (
        <p className="muted small pf-book-where">
          You're in {b.chapters[chapter]?.title ?? "the book"}, {clock(at)} of {clock(total)}.
        </p>
      )}
      {b.chapters.length > 1 && (
        <ol className="pf-tracks pf-chapters">
          {b.chapters.map((c, i) => (
            <li key={i} className={part !== null && i === chapter ? "playing" : undefined}>
              <button className="pf-track" onClick={() => play(c.start)}>
                <span className="pf-track-no">{part !== null && i === chapter ? "▶" : i + 1}</span>
                <span className="pf-track-title">{c.title}</span>
                <span className="pf-track-len muted small">{clock(c.start)}</span>
              </button>
            </li>
          ))}
        </ol>
      )}
      {part !== null && (
        <div className="pf-audio-bar pf-book-bar">
          <div className="pf-audio-now">
            <strong>{b.title}</strong>
            <span className="muted small">{b.chapters[chapter]?.title ?? b.author_name}</span>
          </div>
          <div className="pf-book-controls">
            <button className="icon-btn" onClick={prevChapter} aria-label="Previous chapter" title="Previous chapter">
              ⏮
            </button>
            <button className="icon-btn" onClick={() => seek(at - SKIP)} aria-label={`Back ${SKIP} seconds`} title={`Back ${SKIP} seconds`}>
              ↺{SKIP}
            </button>
            <button className="icon-btn pf-book-play" onClick={toggle} aria-label={playing ? "Pause" : "Play"}>
              {playing ? "❚❚" : "▶"}
            </button>
            <button className="icon-btn" onClick={() => seek(at + SKIP)} aria-label={`Forward ${SKIP} seconds`} title={`Forward ${SKIP} seconds`}>
              {SKIP}↻
            </button>
            <button className="icon-btn" onClick={nextChapter} aria-label="Next chapter" title="Next chapter" disabled={chapter + 1 >= b.chapters.length}>
              ⏭
            </button>
          </div>
          <div className="pf-book-time">
            <div
              className="pf-book-seek"
              onClick={(e) => {
                const r = e.currentTarget.getBoundingClientRect();
                seek(((e.clientX - r.left) / r.width) * total);
              }}
            >
              <div style={{ width: `${total ? (at / total) * 100 : 0}%` }} />
            </div>
            <span className="muted small">
              {clock(at)} / {clock(total)} · {length((total - at) / speed)} left
            </span>
          </div>
          <button className="btn pf-book-opt" onClick={() => setSpeed((s) => SPEEDS[(SPEEDS.indexOf(s) + 1) % SPEEDS.length] ?? 1)} title="Speed">
            {speed}×
          </button>
          <button className="btn pf-book-opt" onClick={() => setSleep((m) => SLEEP[(SLEEP.indexOf(m) + 1) % SLEEP.length])} title="Sleep timer: pauses after this long">
            {sleep ? `☾ ${sleep} min` : "☾ Off"}
          </button>
          <audio
            ref={audio}
            src={streamUrl.audiobook(b.id, part)}
            autoPlay
            onLoadedMetadata={(e) => {
              const a = e.currentTarget;
              a.playbackRate = speed;
              if (pending.current !== null) a.currentTime = pending.current;
              pending.current = null;
            }}
            onPlay={() => setPlaying(true)}
            onPause={() => {
              setPlaying(false);
              save(true);
            }}
            onTimeUpdate={(e) => {
              if (pending.current !== null) return;
              setAt(starts[part] + e.currentTarget.currentTime);
              if (Date.now() - lastSave.current > SAVE_EVERY_MS && !e.currentTarget.paused) save(false);
            }}
            onEnded={() => {
              if (part + 1 < b.parts.length) {
                pending.current = 0;
                setPart(part + 1);
              } else {
                setAt(total);
                atRef.current = total;
                save(true);
                setPlaying(false);
              }
            }}
          />
          <button
            className="icon-btn"
            onClick={() => {
              audio.current?.pause();
              setPart(null);
            }}
            aria-label="Close the player"
          >
            ✕
          </button>
        </div>
      )}
    </MediaHero>
  );
}
