// web/src/LiveTv.tsx
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Live TV: the guide (channels down, time across) and the live player.

import { useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type KeyboardEvent as ReactKeyboardEvent } from "react";
import { useNavigate, useParams } from "react-router";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ErrorState, Loading, Spinner } from "@libfish/web/components/ui";
import { img } from "@libfish/web/lib/images";
import { api, type LiveChannel, type LiveProgram } from "./api";
import { nativeHls } from "./caps";
import { bridge } from "./tv";
import { NO_POSTER, tvLayout } from "./shared";

const CHANNELS_KEY = ["livetv"];
/** The guide's filter (Favourites, All channels or a category), kept on this device. */
const FILTER_KEY = "playfish.live.filter";
/** The channel watched last: the guide opens on it. */
const LAST_KEY = "playfish.live.last";
const FAVOURITES = "Favourites";
const ALL = "All channels";
/** How far ahead the guide goes. */
const HOURS = 12;
const HALF_HOUR = 1800;
/** A channel's guide is asked for again after this. */
const GUIDE_FOR_MS = 15 * 60_000;

const nowSecs = () => Math.floor(Date.now() / 1000);
const hhmm = (t: number) => new Date(t * 1000).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });

function useChannels() {
  return useQuery({ queryKey: CHANNELS_KEY, queryFn: api.liveChannels, staleTime: 10 * 60_000 });
}

function useFilter(): [string, (f: string) => void] {
  const [f, setF] = useState(() => localStorage.getItem(FILTER_KEY) ?? ALL);
  return [
    f,
    (x) => {
      localStorage.setItem(FILTER_KEY, x);
      setF(x);
    },
  ];
}

/** The channels a filter shows (all of them when it shows none: no favourites yet, a category gone). */
function shownBy(channels: LiveChannel[], favourites: string[], filter: string): LiveChannel[] {
  const favs = new Set(favourites);
  const out = filter === FAVOURITES ? channels.filter((c) => favs.has(c.id)) : filter === ALL ? channels : channels.filter((c) => c.category === filter);
  return out.length ? out : channels;
}

// The guide's programmes, kept between pages (the player shows what's on, and back in the guide it's there).
const guideCache = new Map<string, { at: number; to: number; programs: LiveProgram[] }>();
const asked = new Set<string>();

/** Programmes for some channels from `from` to `to`, asked for (a batch at a time) when missing or old. */
function useGuide(ids: string[], from: number, to: number): (id: string) => LiveProgram[] | undefined {
  const [, redraw] = useState(0);
  const key = ids.join(",");
  useEffect(() => {
    const t = window.setTimeout(() => {
      const fresh = (id: string) => {
        const g = guideCache.get(id);
        return !!g && Date.now() - g.at < GUIDE_FOR_MS && g.to >= to;
      };
      const want = key.split(",").filter((id) => id && !fresh(id) && !asked.has(id));
      for (let i = 0; i < want.length; i += 40) {
        const batch = want.slice(i, i + 40);
        batch.forEach((id) => asked.add(id));
        api
          .liveGuide(batch, from, to)
          .then((r) => batch.forEach((id) => guideCache.set(id, { at: Date.now(), to, programs: r[id] ?? [] })))
          .catch(() => undefined)
          .finally(() => {
            batch.forEach((id) => asked.delete(id));
            redraw((n) => n + 1);
          });
      }
    }, 120);
    return () => window.clearTimeout(t);
  }, [key, from, to]);
  return (id) => guideCache.get(id)?.programs;
}

/** What's on a channel at a time. */
const onAt = (programs: LiveProgram[] | undefined, t: number) => programs?.find((p) => p.start <= t && t < p.end) ?? null;

function Logo({ c, size }: { c: LiveChannel; size: number }) {
  const [broken, setBroken] = useState(false);
  const src = img(c.logo, size * 2);
  if (!src || broken) return <span className="pf-live-logo pf-live-logo-text">{c.name.slice(0, 2)}</span>;
  return <img className="pf-live-logo" src={src} alt="" loading="lazy" onError={() => setBroken(true)} />;
}

// ------------------------------------------------------------------ the guide

export function LiveGuide() {
  const ch = useChannels();
  const qc = useQueryClient();
  const navigate = useNavigate();
  const [filter, setFilter] = useFilter();
  const tv = tvLayout();
  // Sizes: a row, the channel column, pixels per minute.
  const ROW = tv ? 50 : 56;
  const CHAN = tv ? 190 : 220;
  const PX = tv ? 3.2 : 4;
  const [now, setNow] = useState(nowSecs);
  useEffect(() => {
    const i = window.setInterval(() => setNow(nowSecs()), 30_000);
    return () => window.clearInterval(i);
  }, []);
  const origin = Math.floor(now / HALF_HOUR) * HALF_HOUR;
  const end = origin + HOURS * 3600;
  // Time across is moved by the guide itself (not scrolled): a long film's start stays in view.
  const [offset, setOffset] = useState(0);
  const body = useRef<HTMLDivElement>(null);
  const [view, setView] = useState({ top: 0, height: 600, width: 1000, maxHeight: 600 });
  const span = Math.max(3600, ((view.width - CHAN) / PX) * 60);
  const maxOffset = Math.max(0, HOURS * 3600 - span);
  const left = origin + offset;
  const moveTo = (o: number) => setOffset(Math.max(0, Math.min(maxOffset, Math.round(o))));

  const data = ch.data;
  const all = useMemo(() => data?.channels ?? [], [data]);
  const favourites = useMemo(() => data?.favourites ?? [], [data]);
  const favSet = useMemo(() => new Set(favourites), [favourites]);
  const categories = useMemo(() => [...new Set(all.map((c) => c.category))], [all]);
  const channels = useMemo(() => shownBy(all, favourites, filter), [all, favourites, filter]);

  // The guide fills the screen below its top; its rows scroll.
  useLayoutEffect(() => {
    const el = body.current;
    if (!el) return;
    const measure = () => setView((v) => ({ ...v, width: el.clientWidth, height: el.clientHeight, maxHeight: Math.max(240, window.innerHeight - el.getBoundingClientRect().top - 12) }));
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    window.addEventListener("resize", measure);
    return () => {
      ro.disconnect();
      window.removeEventListener("resize", measure);
    };
  }, [ch.isSuccess]);

  const first = Math.max(0, Math.floor(view.top / ROW) - 3);
  const last = Math.min(channels.length, Math.ceil((view.top + view.height) / ROW) + 3);
  const rows = channels.slice(first, last);
  const programsOf = useGuide(
    rows.map((c) => c.id),
    origin,
    end,
  );

  // What the details at the top are about: what has the focus (or the mouse), else the first channel now.
  const [picked, setPicked] = useState<{ channel: string; start: number | null } | null>(null);
  const pickedChannel = all.find((c) => c.id === picked?.channel) ?? channels[0];
  const pickedProgram = pickedChannel
    ? picked?.start != null
      ? (programsOf(pickedChannel.id)?.find((p) => p.start === picked.start) ?? null)
      : onAt(programsOf(pickedChannel.id), now)
    : null;

  // Opens on the channel watched last, else the first (its programme on now has the focus, with a
  // remote), once its guide is in.
  const [want, setWant] = useState<string | null>(() => sessionStorage.getItem(LAST_KEY) ?? "");
  const wantId = want === "" ? (channels[0]?.id ?? null) : want;
  const wantLoaded = !!wantId && programsOf(wantId) !== undefined;
  useEffect(() => {
    const id = wantId;
    if (!id || !channels.length || !body.current) return;
    const i = channels.findIndex((c) => c.id === id);
    if (i < 0) return;
    const el = body.current.querySelector<HTMLElement>(`[data-ch="${CSS.escape(id)}"] .pf-prog.now, [data-ch="${CSS.escape(id)}"] .pf-prog`);
    if (el && wantLoaded) {
      setWant(null);
      if (tv) el.focus({ preventScroll: true });
      setPicked({ channel: id, start: null });
      return;
    }
    // Not drawn yet: scroll to it, and look again once it is.
    if (i >= first && i < last) return;
    body.current.scrollTop = Math.max(0, i * ROW - ROW * 2);
    setView((v) => ({ ...v, top: body.current?.scrollTop ?? v.top }));
  }, [wantId, channels, first, last, wantLoaded, ROW, tv]);

  const play = (c: LiveChannel) => navigate(`/live/${encodeURIComponent(c.id)}`);
  const favourite = async (c: LiveChannel) => {
    const on = !favSet.has(c.id);
    qc.setQueryData(CHANNELS_KEY, (d: typeof ch.data) => d && { ...d, favourites: on ? [...d.favourites, c.id] : d.favourites.filter((x) => x !== c.id) });
    await api.liveFavourite(c.id, on).catch(() => void qc.invalidateQueries({ queryKey: CHANNELS_KEY }));
  };
  // Left on a programme begun before the guide's left edge: the one before it, the guide moved back to
  // its start (the remote alone would go to the channel: that one is out of sight, further away).
  const refocus = useRef<{ channel: string; start: number } | null>(null);
  useEffect(() => {
    const f = refocus.current;
    const el = f && body.current?.querySelector<HTMLElement>(`[data-ch="${CSS.escape(f.channel)}"] [data-start="${f.start}"]`);
    if (!el) return;
    refocus.current = null;
    el.focus({ preventScroll: true });
  });
  const back = (e: ReactKeyboardEvent, c: LiveChannel, p: LiveProgram, programs: LiveProgram[]) => {
    if (e.key !== "ArrowLeft" || offset === 0 || p.start > left + 60) return;
    e.preventDefault();
    e.stopPropagation();
    const before = programs.filter((x) => x.end <= p.start && x.end > origin).pop();
    if (!before) return moveTo(0);
    refocus.current = { channel: c.id, start: before.start };
    moveTo(before.start - origin);
  };
  // A programme with the focus is brought into view across: an earlier one by its start, a later
  // one with half an hour before it.
  const focusProgram = (c: LiveChannel, p: LiveProgram) => {
    setPicked({ channel: c.id, start: p.start });
    if (p.end <= left + 60) moveTo(p.start - origin);
    else if (p.start >= left + span - HALF_HOUR) moveTo(p.start - origin - HALF_HOUR);
  };

  if (ch.isPending) return <Loading />;
  if (ch.isError) return <ErrorState error={ch.error} retry={() => void ch.refetch()} />;
  if (!all.length)
    return (
      <div className="page">
        <h1>Live TV</h1>
        <p className="muted">No channels right now: the services didn't answer. Try again in a minute.</p>
      </div>
    );

  const x = (t: number) => ((t - left) / 60) * PX;
  const nowX = x(now);
  const ticks: number[] = [];
  for (let t = Math.floor(left / HALF_HOUR) * HALF_HOUR; t < left + span; t += HALF_HOUR) if (t >= left) ticks.push(t);
  const filters = [...(favourites.length ? [FAVOURITES] : []), ALL, ...categories];
  const shownFilter = filters.includes(filter) && !(filter === FAVOURITES && !favourites.length) ? filter : ALL;
  const vars = { "--row": `${ROW}px`, "--chan": `${CHAN}px` } as CSSProperties;

  return (
    <div className="page pf-live" style={vars}>
      <div className="pf-live-head">
        <h1>Live TV</h1>
        <div className="pf-live-when">
          <button className="btn btn-sm" disabled={offset === 0} onClick={() => moveTo(offset - 3600)} title="An hour earlier">
            ◀
          </button>
          <button className="btn btn-sm" disabled={offset === 0} onClick={() => moveTo(0)}>
            Now
          </button>
          <button className="btn btn-sm" disabled={offset >= maxOffset} onClick={() => moveTo(offset + 3600)} title="An hour later">
            ▶
          </button>
        </div>
      </div>
      <div className="pf-live-chips" role="tablist" aria-label="Channels">
        {filters.map((f) => (
          <button
            key={f}
            role="tab"
            aria-selected={f === shownFilter}
            className={f === shownFilter ? "on" : ""}
            onClick={() => {
              setFilter(f);
              if (body.current) body.current.scrollTop = 0;
            }}
          >
            {f === FAVOURITES ? "★ Favourites" : f}
          </button>
        ))}
      </div>
      {pickedChannel && <Details c={pickedChannel} p={pickedProgram} now={now} />}
      <div className="pf-guide" onWheel={(e) => Math.abs(e.deltaX) > Math.abs(e.deltaY) && moveTo(offset + e.deltaX * 8)}>
        <div className="pf-guide-times">
          <div className="pf-guide-corner">{new Date(left * 1000).toDateString() === new Date(now * 1000).toDateString() ? "Today" : new Date(left * 1000).toLocaleDateString([], { weekday: "long" })}</div>
          <div className="pf-guide-axis">
            {ticks.map((t) => (
              <span key={t} style={{ left: x(t) }}>
                {hhmm(t)}
              </span>
            ))}
            {nowX >= 0 && <i className="pf-guide-now" style={{ left: nowX }} />}
          </div>
        </div>
        <div
          ref={body}
          className="pf-guide-body"
          style={{ maxHeight: view.maxHeight }}
          onScroll={(e) => {
            const top = e.currentTarget.scrollTop;
            window.requestAnimationFrame(() => setView((v) => (v.top === top ? v : { ...v, top })));
          }}
        >
          <div style={{ height: first * ROW }} />
          {rows.map((c) => {
            const programs = programsOf(c.id);
            const drawn = programs?.filter((p) => p.end > origin && p.end > left - 3600 && p.start < left + span + 3 * 3600) ?? [];
            return (
              <div key={c.id} className="pf-guide-row" data-ch={c.id}>
                <div className="pf-guide-chan">
                  <button className={favSet.has(c.id) ? "pf-fav on" : "pf-fav"} onClick={() => void favourite(c)} title={favSet.has(c.id) ? "Remove from favourites" : "Add to favourites"} aria-pressed={favSet.has(c.id)}>
                    {favSet.has(c.id) ? "★" : "☆"}
                  </button>
                  <button className="pf-chan" onClick={() => play(c)} onFocus={() => setPicked({ channel: c.id, start: null })} onMouseEnter={() => setPicked({ channel: c.id, start: null })} title={`Watch ${c.name}`}>
                    <Logo c={c} size={44} />
                    <span className="pf-chan-name">
                      {c.number != null && <small>{c.number}</small>}
                      <span>{c.name}</span>
                    </span>
                  </button>
                </div>
                <div className="pf-guide-progs">
                  {drawn.length === 0 ? (
                    // (Keyed as the programme on now is: the remote's focus stays when the guide comes in.)
                    <button key="now" className="pf-prog now" style={{ left: 0, width: (span / 60) * PX - 4 }} onClick={() => play(c)} onFocus={() => setPicked({ channel: c.id, start: null })}>
                      <strong>{programs ? c.name : "…"}</strong>
                      <small>{programs ? "No guide for this channel" : ""}</small>
                    </button>
                  ) : (
                    drawn.map((p) => {
                      let from = x(p.start);
                      const to = x(p.end);
                      // (Begun before the left edge: its title stays in view.)
                      if (from < 0 && to > 0) from = 0;
                      const airing = p.start <= now && now < p.end;
                      return (
                        <button
                          key={airing ? "now" : p.start}
                          data-start={p.start}
                          className={airing ? "pf-prog now" : p.end <= now ? "pf-prog past" : "pf-prog"}
                          style={{ left: from, width: Math.max(4, to - from - 4) }}
                          onFocus={() => focusProgram(c, p)}
                          onKeyDown={(e) => back(e, c, p, programs ?? [])}
                          onMouseEnter={() => setPicked({ channel: c.id, start: p.start })}
                          onClick={() => (airing ? play(c) : setPicked({ channel: c.id, start: p.start }))}
                          title={airing ? `Watch ${c.name}` : undefined}
                        >
                          <strong>{p.title}</strong>
                          <small>{p.episode ?? `${hhmm(p.start)} – ${hhmm(p.end)}`}</small>
                        </button>
                      );
                    })
                  )}
                  {nowX >= 0 && <i className="pf-guide-now" style={{ left: nowX }} />}
                </div>
              </div>
            );
          })}
          <div style={{ height: (channels.length - last) * ROW }} />
        </div>
      </div>
    </div>
  );
}

/** About a channel and a programme on it: at the top of the guide. */
function Details({ c, p, now }: { c: LiveChannel; p: LiveProgram | null; now: number }) {
  const airing = !!p && p.start <= now && now < p.end;
  const when = !p ? null : airing ? `Now · ${Math.max(1, Math.round((p.end - now) / 60))} min left` : p.end <= now ? `Was on ${hhmm(p.start)}` : `${hhmm(p.start)} – ${hhmm(p.end)}`;
  return (
    <div className="pf-live-details">
      <Logo c={c} size={64} />
      <div>
        <div className="muted small">
          {c.number != null && `${c.number} · `}
          {c.name} · {c.category}
        </div>
        <h2>{p ? p.title : c.name}</h2>
        <div className="small">
          {[p?.episode, when, p?.rating].filter(Boolean).join(" · ")}
          {airing && <span className="pf-live-bar"><i style={{ width: `${Math.round(((now - p.start) / (p.end - p.start)) * 100)}%` }} /></span>}
        </div>
        <p className="muted small pf-live-summary">{p?.summary || c.summary}</p>
      </div>
    </div>
  );
}

// ------------------------------------------------------------------ the player

export function LivePlayer() {
  const { id = "" } = useParams();
  const navigate = useNavigate();
  const ch = useChannels();
  const [filter] = useFilter();
  const all = ch.data?.channels ?? [];
  // Up and down go through the channels the guide shows (all of them when this one isn't there).
  const shown = shownBy(all, ch.data?.favourites ?? [], filter);
  const list = shown.some((c) => c.id === id) ? shown : all;
  const index = list.findIndex((c) => c.id === id);
  const channel = list[index];
  const video = useRef<HTMLVideoElement>(null);
  const [error, setError] = useState<string | null>(null);
  const [waiting, setWaiting] = useState(true);
  const [info, setInfo] = useState(true);
  const infoTimer = useRef(0);
  const [now, setNow] = useState(nowSecs);
  const origin = Math.floor(now / HALF_HOUR) * HALF_HOUR;
  const programsOf = useGuide([id], origin, origin + 3 * 3600);
  const programs = programsOf(id);
  const on = onAt(programs, now);
  const next = on ? (programs?.find((p) => p.start >= on.end) ?? null) : null;

  const showInfo = () => {
    setInfo(true);
    window.clearTimeout(infoTimer.current);
    infoTimer.current = window.setTimeout(() => setInfo(false), 5000);
  };
  const zap = (by: number) => {
    if (list.length < 2 || index < 0) return;
    const to = list[(index + by + list.length) % list.length];
    navigate(`/live/${encodeURIComponent(to.id)}`, { replace: true });
  };

  useEffect(() => {
    const i = window.setInterval(() => setNow(nowSecs()), 15_000);
    return () => window.clearInterval(i);
  }, []);

  // The stream: hls.js where Media Source works, else the browser's own HLS (older iPhones).
  useEffect(() => {
    const v = video.current;
    if (!v || !id) return;
    sessionStorage.setItem(LAST_KEY, id);
    setError(null);
    setWaiting(true);
    showInfo();
    const url = `/api/livetv/play/${encodeURIComponent(id)}`;
    let live = true;
    let destroy = () => undefined as void;
    void import("hls.js").then(({ default: Hls }) => {
      if (!live) return;
      if (!Hls.isSupported()) {
        if (nativeHls()) {
          v.src = url;
          void v.play().catch(() => undefined);
        } else setError("This browser can't play live TV.");
        return;
      }
      let retries = 0;
      const hls = new Hls({ backBufferLength: 30, maxBufferLength: 30, liveSyncDurationCount: 3 });
      hls.on(Hls.Events.MANIFEST_PARSED, () => void v.play().catch(() => undefined));
      hls.on(Hls.Events.ERROR, (_e, d) => {
        if (!d.fatal) return;
        if (d.type === Hls.ErrorTypes.MEDIA_ERROR && retries < 3) {
          retries++;
          hls.recoverMediaError();
        } else if (d.type === Hls.ErrorTypes.NETWORK_ERROR && retries < 3) {
          retries++;
          window.setTimeout(() => live && hls.loadSource(url), 2000 * retries);
        } else setError("This channel isn't playing right now.");
      });
      hls.loadSource(url);
      hls.attachMedia(v);
      destroy = () => hls.destroy();
    });
    return () => {
      live = false;
      destroy();
      v.removeAttribute("src");
      v.load();
    };
  }, [id]);

  useEffect(() => {
    bridge()?.keepAwake(true);
    return () => {
      bridge()?.keepAwake(false);
      window.clearTimeout(infoTimer.current);
    };
  }, []);

  // Keys (a remote's while nothing in the player has the focus): up and down change channel (the
  // guide's order; Channel Up is the next number), OK shows what's on, play/pause pauses.
  const keys = useRef<(e: KeyboardEvent) => void>(() => undefined);
  useEffect(() => {
    keys.current = (e) => {
    const v = video.current;
    const active = document.activeElement;
    if (active && active !== document.body && active !== v) return;
    if (e.key === "ArrowUp" || e.key === "ChannelDown" || e.key === "PageDown") zap(-1);
    else if (e.key === "ArrowDown" || e.key === "ChannelUp" || e.key === "PageUp") zap(1);
    else if (e.key === "Enter" || e.key === " " || e.key === "ArrowLeft" || e.key === "ArrowRight") showInfo();
    else if (e.key === "MediaPlayPause" && v) void (v.paused ? v.play() : v.pause());
    else return;
    e.preventDefault();
    };
  });
  useEffect(() => {
    const on = (e: KeyboardEvent) => keys.current(e);
    document.addEventListener("keydown", on);
    return () => document.removeEventListener("keydown", on);
  }, []);

  if (ch.isPending) return <div className="pf-player"><Loading /></div>;
  if (!channel) return <div className="pf-player"><div className="pf-player-msg"><h2>That channel isn't here</h2><button className="btn" onClick={() => navigate("/live", { replace: true })}>Live TV</button></div></div>;
  return (
    <div className={info ? "pf-player pf-live-player" : "pf-player pf-live-player idle"} onMouseMove={showInfo} onClick={showInfo}>
      <div className="pf-player-top">
        <button className="icon-btn" onClick={() => navigate(-1)} aria-label="Back to the guide">
          ←
        </button>
        <div className="pf-player-title">
          <strong>{channel.name}</strong>
          <span className="muted small">Live TV</span>
        </div>
        <button className="icon-btn" onClick={() => zap(-1)} aria-label="Channel above">
          ▲
        </button>
        <button className="icon-btn" onClick={() => zap(1)} aria-label="Channel below">
          ▼
        </button>
      </div>
      {/* (The video stays when a channel fails: the next one plays in it.) */}
      <video
        ref={video}
        className="pf-video"
        poster={NO_POSTER}
        autoPlay
        playsInline
        onWaiting={() => setWaiting(true)}
        onPlaying={() => setWaiting(false)}
        onCanPlay={() => setWaiting(false)}
        onError={(e) => e.currentTarget.getAttribute("src") && setError("This channel isn't playing right now.")}
      />
      {error && (
        <div className="pf-player-msg pf-live-error">
          <h2>{error}</h2>
          <p className="muted">The service may be busy, or the channel off the air. Up and down go to other channels.</p>
          <button className="btn btn-primary" onClick={() => zap(1)}>
            Next channel
          </button>
        </div>
      )}
      {waiting && !error && (
        <div className="pf-spinner">
          <Spinner />
        </div>
      )}
      <div className="pf-live-info">
        <Logo c={channel} size={56} />
        <div>
          <div className="small">
            {channel.number != null && <strong>{channel.number} </strong>}
            {channel.name}
          </div>
          <h2>{on ? on.title : channel.name}</h2>
          {on && (
            <div className="small">
              {[on.episode, `${hhmm(on.start)} – ${hhmm(on.end)}`, on.rating].filter(Boolean).join(" · ")}
              <span className="pf-live-bar">
                <i style={{ width: `${Math.round(((now - on.start) / (on.end - on.start)) * 100)}%` }} />
              </span>
            </div>
          )}
          {next && (
            <div className="muted small">
              Next at {hhmm(next.start)}: {next.title}
            </div>
          )}
        </div>
        <div className="muted small pf-live-keys">▲ ▼ channels · OK what's on</div>
      </div>
    </div>
  );
}
