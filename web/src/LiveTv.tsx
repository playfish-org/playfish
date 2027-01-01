// web/src/LiveTv.tsx
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Live TV: the guide (channels down, time across) and the live player.

import { useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties } from "react";
import { Link, useNavigate, useParams } from "react-router";
import { useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { Badge, Button, EmptyState, ErrorState, Loading, Modal, PageHeader, Spinner } from "@libfish/web/components/ui";
import { img } from "@libfish/web/lib/images";
import { errorMessage, formatBytes } from "@libfish/web/lib/format";
import { api, type LiveChannel, type LiveProgram, type LiveReminder, type ProgramRef, type Recording } from "./api";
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

const REMINDERS_KEY = ["live-reminders"];
const RECORDINGS_KEY = ["recordings"];

const nowSecs = () => Math.floor(Date.now() / 1000);
const day = (t: number) => {
  const d = new Date(t * 1000);
  const today = new Date();
  const tomorrow = new Date(Date.now() + 86_400_000);
  return d.toDateString() === today.toDateString() ? "Today" : d.toDateString() === tomorrow.toDateString() ? "Tomorrow" : d.toLocaleDateString([], { weekday: "long", month: "short", day: "numeric" });
};
const ref = (c: LiveChannel, p: LiveProgram): ProgramRef => ({ channel_id: c.id, start: p.start, end: p.end, title: p.title, episode: p.episode, summary: p.summary });
/** Reminders and recordings changed: asked for again (the guide marks them, the pop-up watches them). */
const refresh = (qc: QueryClient) => {
  void qc.invalidateQueries({ queryKey: REMINDERS_KEY });
  void qc.invalidateQueries({ queryKey: RECORDINGS_KEY });
};
// Times ("4:30 PM"): one formatter, each time formatted once. (toLocaleTimeString makes a new one
// each call, and on a TV the guide's few hundred took a second and a half.)
const clockFormat = new Intl.DateTimeFormat([], { hour: "numeric", minute: "2-digit" });
const clockTimes = new Map<number, string>();
const hhmm = (t: number) => {
  let s = clockTimes.get(t);
  if (s === undefined) {
    if (clockTimes.size > 5000) clockTimes.clear();
    s = clockFormat.format(new Date(t * 1000));
    clockTimes.set(t, s);
  }
  return s;
};

function useChannels() {
  // (Kept a good while: coming back to the guide draws it at once, and asks again behind it.)
  return useQuery({ queryKey: CHANNELS_KEY, queryFn: api.liveChannels, staleTime: 10 * 60_000, gcTime: 6 * 3600_000 });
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

/** The services, as the guide names them, and their own app icons (from their sites, through the image cache). */
const SERVICES: [LiveChannel["source"], string][] = [
  ["pluto", "Pluto TV"],
  ["plex", "Plex"],
  ["tubi", "Tubi"],
];
const SERVICE_ICON: Record<LiveChannel["source"], string> = {
  pluto: "https://pluto.tv/favicon/large.png",
  plex: "https://www.plex.tv/wp-content/themes/plex/assets/img/favicons/plex-180.png",
  tubi: "https://mcdn.tubitv.com/web/apple-touch-icon.png",
};

/** A service's switch: its icon alone (dimmed when off); a dot of its colour if the icon won't load. */
function ServiceIcon({ src }: { src: LiveChannel["source"] }) {
  const [broken, setBroken] = useState(false);
  const url = img(SERVICE_ICON[src], 96);
  if (!url || broken) return <i className={`pf-svc-dot ${src}`} />;
  return <img className="pf-svc-icon" src={url} alt="" onError={() => setBroken(true)} />;
}
/** The services whose channels this device leaves out of the guide (its toggles at the top). */
const HIDDEN_KEY = "playfish.live.hidden";

function useHidden(): [Set<string>, (source: string) => void] {
  const [hidden, setHidden] = useState(() => {
    try {
      return new Set<string>(JSON.parse(localStorage.getItem(HIDDEN_KEY) ?? "[]"));
    } catch {
      return new Set<string>();
    }
  });
  return [
    hidden,
    (source) => {
      const next = new Set(hidden);
      if (!next.delete(source)) next.add(source);
      localStorage.setItem(HIDDEN_KEY, JSON.stringify([...next]));
      setHidden(next);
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
  const page = useRef<HTMLDivElement>(null);
  const [view, setView] = useState({ top: 0, height: 600, width: 1000, pageHeight: 0, measured: false });
  const span = Math.max(3600, ((view.width - CHAN) / PX) * 60);
  const maxOffset = Math.max(0, HOURS * 3600 - span);
  const left = origin + offset;
  const moveTo = (o: number) => setOffset(Math.max(0, Math.min(maxOffset, Math.round(o))));

  const data = ch.data;
  const [hidden, toggleService] = useHidden();
  // The services there are, and the channels of those switched on here.
  const services = useMemo(() => SERVICES.filter(([src]) => (data?.channels ?? []).some((c) => c.source === src)), [data]);
  const all = useMemo(() => (data?.channels ?? []).filter((c) => !hidden.has(c.source)), [data, hidden]);
  const favourites = useMemo(() => data?.favourites ?? [], [data]);
  const favSet = useMemo(() => new Set(favourites), [favourites]);
  const categories = useMemo(() => [...new Set(all.map((c) => c.category))], [all]);
  const channels = useMemo(() => shownBy(all, favourites, filter), [all, favourites, filter]);

  // The page is the screen's height, from where it starts down (so the page itself never scrolls:
  // the remote would scroll it, heading and all, to show a row); the guide's rows scroll in it.
  useLayoutEffect(() => {
    const el = body.current;
    const p = page.current;
    if (!el || !p) return;
    const measure = () =>
      setView((v) => {
        const pageHeight = Math.max(320, Math.floor(window.innerHeight - (p.getBoundingClientRect().top + window.scrollY)));
        // (The rows' height follows the page's: measured once that has been set.)
        // (Never taller than the screen: before the page's height is set, the rows' box is as tall as
        // all of them, and every row of a thousand channels would be built, then thrown away.)
        return { ...v, width: el.clientWidth, height: Math.min(el.clientHeight, window.innerHeight), pageHeight, measured: v.measured || v.pageHeight === pageHeight };
      });
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    window.addEventListener("resize", measure);
    return () => {
      ro.disconnect();
      window.removeEventListener("resize", measure);
    };
  }, [ch.isSuccess]);

  // The rows on the screen and a few either side, and always those round the channel with the focus
  // (else measuring the guide, or a scroll still to come, could take its row away from under it).
  const [focusIndex, setFocusIndex] = useState<number | null>(null);
  const first = Math.max(0, Math.min(Math.floor(view.top / ROW) - 3, focusIndex === null ? Infinity : focusIndex - 3));
  const last = Math.min(channels.length, Math.max(Math.ceil((view.top + view.height) / ROW) + 3, focusIndex === null ? 0 : focusIndex + 4));
  const rows = channels.slice(first, last);
  const programsOf = useGuide(
    rows.map((c) => c.id),
    origin,
    end,
  );

  // The time the guide shows things at: now, or its left edge once moved along the day.
  // The time the guide is at (with a remote, Right and Left go programme to programme on the
  // channel: it's the one they land on's start, and Up and Down keep to it): now, until moved.
  const [cursor, setCursor] = useState<number | null>(null);
  const at = cursor !== null && cursor > now ? cursor : now;
  /** The guide's time to `t` (null: now), the guide moved along to show it. */
  const goTo = (t: number | null) => {
    setCursor(t);
    if (t === null) moveTo(0);
    else if (t < left || t >= left + span - HALF_HOUR) moveTo(Math.floor((t - origin) / HALF_HOUR) * HALF_HOUR);
  };
  // What the details at the top are about: the channel with the focus (or the mouse) and what's on
  // it then, or the programme the mouse is on.
  const [picked, setPicked] = useState<{ channel: string; start: number | null } | null>(null);
  const pickedChannel = all.find((c) => c.id === picked?.channel) ?? channels[0];
  const pickedProgram = pickedChannel
    ? picked?.start != null
      ? (programsOf(pickedChannel.id)?.find((p) => p.start === picked.start) ?? null)
      : onAt(programsOf(pickedChannel.id), at)
    : null;

  // Opens on the channel watched last, else the first (with a remote, the focus on it). Not once a
  // key has been pressed here: that would take the focus from where it was moved to.
  const want = useRef<string | null>(sessionStorage.getItem(LAST_KEY) ?? "");
  const moved = useRef(false);
  useEffect(() => {
    const on = () => {
      moved.current = true;
    };
    document.addEventListener("keydown", on, true);
    return () => document.removeEventListener("keydown", on, true);
  }, []);
  useEffect(() => {
    // (Once the guide's height is known: what's on the screen depends on it.)
    if (want.current === null || !channels.length || !body.current || !view.measured) return;
    const id = want.current || channels[0].id;
    const i = channels.findIndex((c) => c.id === id);
    if (moved.current || i < 0) {
      want.current = null;
      return;
    }
    const el = body.current.querySelector<HTMLElement>(`[data-ch="${CSS.escape(id)}"] .pf-chan`);
    if (el) {
      want.current = null;
      setFocusIndex(i);
      // (On the screen: the list scrolled to it when it's above or below what shows.)
      const b = body.current;
      if (i * ROW < b.scrollTop || (i + 1) * ROW > b.scrollTop + b.clientHeight) {
        b.scrollTop = Math.max(0, i * ROW - ROW * 2);
        setView((v) => ({ ...v, top: b.scrollTop }));
      }
      if (tv) el.focus({ preventScroll: true });
      setPicked({ channel: id, start: null });
      return;
    }
    // Not drawn yet: scroll to it, and look again once it is.
    if (i >= first && i < last) return;
    body.current.scrollTop = Math.max(0, i * ROW - ROW * 2);
    setView((v) => ({ ...v, top: body.current?.scrollTop ?? v.top }));
  }, [channels, first, last, ROW, tv, view.measured]);

  const play = (c: LiveChannel) => {
    sessionStorage.setItem(LAST_KEY, c.id);
    navigate(`/live/${encodeURIComponent(c.id)}`);
  };
  // A programme still to come: its own screen (remind, record), not the channel.
  const [info, setInfo] = useState<{ c: LiveChannel; p: LiveProgram } | null>(null);
  const reminders = useQuery({ queryKey: REMINDERS_KEY, queryFn: api.liveReminders, staleTime: 30_000 });
  const recordings = useQuery({ queryKey: RECORDINGS_KEY, queryFn: api.recordings, staleTime: 30_000 });
  const marks = useMemo(() => {
    const m = new Map<string, "remind" | "record">();
    for (const r of reminders.data ?? []) m.set(`${r.channel_id}|${r.start}`, "remind");
    for (const r of recordings.data ?? []) if (r.status === "scheduled" || r.status === "recording" || r.status === "finishing") m.set(`${r.channel_id}|${r.start}`, "record");
    return m;
  }, [reminders.data, recordings.data]);
  // (Closed, the focus goes back to where it was: the channel.)
  const cameFrom = useRef<HTMLElement | null>(null);
  const choose = (c: LiveChannel, p: LiveProgram | null) => {
    if (!p || p.start <= now) return play(c);
    cameFrom.current = document.activeElement as HTMLElement | null;
    setInfo({ c, p });
  };
  const closeInfo = () => {
    setInfo(null);
    window.requestAnimationFrame(() => {
      const el = cameFrom.current;
      if (el?.isConnected) el.focus({ preventScroll: true });
    });
  };
  const favourite = async (c: LiveChannel) => {
    const on = !favSet.has(c.id);
    qc.setQueryData(CHANNELS_KEY, (d: typeof ch.data) => d && { ...d, favourites: on ? [...d.favourites, c.id] : d.favourites.filter((x) => x !== c.id) });
    await api.liveFavourite(c.id, on).catch(() => void qc.invalidateQueries({ queryKey: CHANNELS_KEY }));
  };
  // With a remote the focus is on a channel (Up and Down go channel to channel); Right and Left move
  // the guide's time on to the next programme on that channel (or back) (Left at now: the channel's star, then the menu).
  // Down from the categories goes to the channel at the top of the guide (not whichever star is
  // nearest). Taken before the remote sees them (it listens on the document, first).
  const keys = useRef<(e: KeyboardEvent) => void>(() => undefined);
  useEffect(() => {
    keys.current = (e) => {
      const el = document.activeElement as HTMLElement | null;
      if (!el || !body.current) return;
      if (el.matches(".pf-chan") && body.current.contains(el)) {
        const c = channels.find((x) => x.id === el.closest(".pf-guide-row")?.getAttribute("data-ch"));
        if (!c) return;
        const shows = (programsOf(c.id) ?? []).filter((p) => p.end > now);
        const here = onAt(shows, at);
        if (e.key === "ArrowRight") {
          // The next programme on this channel, whenever it starts.
          const next = shows.find((p) => p.start > at && (!here || p.start >= here.end)) ?? shows.find((p) => p.start > at);
          if (next) goTo(next.start);
        } else if (e.key === "ArrowLeft" && at > now) {
          // The one before (from the first after now: what's on now; from there Left goes on to the star).
          const before = [...shows].reverse().find((p) => p.start < (here?.start ?? at));
          goTo(before && before.start > now ? before.start : null);
        } else if (e.key === "Enter" && at > now && !e.repeat) {
          // OK on a programme to come: its screen (on now: the channel, as the remote has it).
          choose(c, here);
        } else return;
      } else if (el.matches(".pf-live-chips button, .pf-live-services button") && e.key === "ArrowDown") {
        const top = channels[Math.min(channels.length - 1, Math.max(first, Math.round(view.top / ROW)))];
        const to = top && body.current.querySelector<HTMLElement>(`[data-ch="${CSS.escape(top.id)}"] .pf-chan`);
        if (!to) return;
        to.focus({ preventScroll: true });
      } else return;
      e.preventDefault();
      e.stopPropagation();
    };
  });
  useEffect(() => {
    const on = (e: KeyboardEvent) => keys.current(e);
    window.addEventListener("keydown", on, true);
    return () => window.removeEventListener("keydown", on, true);
  }, []);

  if (ch.isPending) return <Loading />;
  if (ch.isError) return <ErrorState error={ch.error} retry={() => void ch.refetch()} />;
  if (!all.length && data?.channels.length)
    return (
      <div className="page">
        <h1>Live TV</h1>
        <p className="muted">All the services are switched off here.</p>
        <div className="pf-live-services">
          {services.map(([src, label]) => (
            <button key={src} className="pf-svc" aria-pressed={false} aria-label={`Show ${label}'s channels`} title={`Show ${label}'s channels`} onClick={() => toggleService(src)}>
              <ServiceIcon src={src} />
            </button>
          ))}
        </div>
      </div>
    );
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
    <div className="page pf-live" ref={page} style={{ ...vars, height: view.pageHeight || undefined }}>
      <div className="pf-live-head">
        <h1>Live TV</h1>
        <div className="pf-live-when">
          <button className="btn btn-sm" disabled={offset === 0 && at === now} onClick={() => goTo(null)}>
            Now
          </button>
          <Link className="btn btn-sm" to="/live/recordings">
            Recordings
          </Link>
        </div>
      </div>
      <div className="pf-live-filters">
        {/* The services: on or off on this device (more than one to choose between). They stay put;
            the categories beside them scroll. */}
        {services.length > 1 && (
          <div className="pf-live-services" role="group" aria-label="Services">
            {services.map(([src, label]) => (
              <button
                key={src}
                className={hidden.has(src) ? "pf-svc" : "pf-svc on"}
                aria-pressed={!hidden.has(src)}
                aria-label={label}
                title={hidden.has(src) ? `Show ${label}'s channels` : `Hide ${label}'s channels`}
                onClick={() => {
                  toggleService(src);
                  if (body.current) body.current.scrollTop = 0;
                }}
              >
                <ServiceIcon src={src} />
              </button>
            ))}
          </div>
        )}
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
      </div>
      {pickedChannel && <Details c={pickedChannel} p={pickedProgram} now={now} />}
      {info && <ProgramInfo c={info.c} p={info.p} now={now} onClose={closeInfo} onWatch={() => play(info.c)} />}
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
          onFocus={(e) => {
            const id = (e.target as Element).closest(".pf-guide-row")?.getAttribute("data-ch");
            const i = id ? channels.findIndex((c) => c.id === id) : -1;
            if (i >= 0 && i !== focusIndex) setFocusIndex(i);
          }}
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
                  <button
                    className="pf-chan"
                    onClick={() => play(c)}
                    onFocus={() => setPicked({ channel: c.id, start: null })}
                    onMouseEnter={() => setPicked({ channel: c.id, start: null })}
                    title={`Watch ${c.name}`}
                  >
                    <Logo c={c} size={44} />
                    <span className="pf-chan-name">
                      {c.number != null && <small>{c.number}</small>}
                      <span>{c.name}</span>
                    </span>
                  </button>
                </div>
                <div className="pf-guide-progs">
                  {/* (Not stops for the remote: the channel is. A click watches the channel.) */}
                  {drawn.length === 0 ? (
                    <div className="pf-prog now at" style={{ left: 0, width: (span / 60) * PX - 4 }} onClick={() => play(c)}>
                      <strong>{programs ? c.name : "…"}</strong>
                      <small>{programs ? "No guide for this channel" : ""}</small>
                    </div>
                  ) : (
                    drawn.map((p) => {
                      let from = x(p.start);
                      const to = x(p.end);
                      // (Begun before the left edge: its title stays in view.)
                      if (from < 0 && to > 0) from = 0;
                      const airing = p.start <= now && now < p.end;
                      const cls = `pf-prog${airing ? " now" : p.end <= now ? " past" : ""}${p.start <= at && at < p.end ? " at" : ""}`;
                      return (
                        <div
                          key={p.start}
                          className={cls}
                          style={{ left: from, width: Math.max(4, to - from - 4) }}
                          onMouseEnter={() => setPicked({ channel: c.id, start: p.start })}
                          onMouseLeave={() => setPicked({ channel: c.id, start: null })}
                          onClick={() => choose(c, p)}
                          title={p.start > now ? `${p.title}: remind me, or record it` : `Watch ${c.name}`}
                        >
                          <strong>
                            {marks.get(`${c.id}|${p.start}`) === "record" ? <span className="pf-mark rec" title="To be recorded">●</span> : marks.get(`${c.id}|${p.start}`) === "remind" ? <span className="pf-mark" title="Reminder set">🔔</span> : null}
                            {p.title}
                          </strong>
                          <small>{p.episode ?? `${hhmm(p.start)} – ${hhmm(p.end)}`}</small>
                        </div>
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
          {c.category !== SERVICES.find(([src]) => src === c.source)?.[1] && ` · ${SERVICES.find(([src]) => src === c.source)?.[1] ?? ""}`}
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
  const [hidden] = useHidden();
  const every = ch.data?.channels ?? [];
  const all = every.filter((c) => !hidden.has(c.source));
  // Up and down go through the channels the guide shows (all of them when this one isn't there).
  const shown = shownBy(all, ch.data?.favourites ?? [], filter);
  const list = shown.some((c) => c.id === id) ? shown : all.some((c) => c.id === id) ? all : every;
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
    // (Kept now, not once it's drawn: Back pressed straight away goes to this one.)
    sessionStorage.setItem(LAST_KEY, to.id);
    navigate(`/live/${encodeURIComponent(to.id)}`, { replace: true });
  };

  useEffect(() => {
    const i = window.setInterval(() => setNow(nowSecs()), 15_000);
    return () => window.clearInterval(i);
  }, []);

  // Playfish's stream is one steady format, whatever the channel sends (the server sees to that),
  // so the player only has to notice the stream stopping: stalled ten seconds, or an error hls.js
  // can't get past. Then it starts afresh (a new video element and a new hls.js), and gives up
  // after five fresh starts that didn't play; twenty seconds of playing count them from nought again.
  const [generation, setGeneration] = useState(0);
  const starts = useRef(0);
  const lastReset = useRef(0);
  useEffect(() => {
    starts.current = 0;
  }, [id]);
  const ready = !!channel;
  /** A stream starting: no error, the spinner, and (a channel, not a fresh start) what's on. */
  const begin = (channelChanged: boolean) => {
    setError(null);
    setWaiting(true);
    if (channelChanged) showInfo();
  };
  useEffect(() => {
    const v = video.current;
    if (!v || !id || !ready) return;
    sessionStorage.setItem(LAST_KEY, id);
    begin(generation === 0);
    const url = `/api/livetv/play/${encodeURIComponent(id)}`;
    let live = true;
    let destroy = () => undefined as void;
    let watchdog = 0;
    const again = (why: string, wait = 0, expected = false) => {
      if (!live) return;
      live = false;
      // (Not a failure, a new stream: it doesn't count towards giving up.)
      if (!expected) starts.current++;
      if (starts.current > 5) {
        setError("This channel isn't playing right now.");
        return;
      }
      console.warn(`live: ${why}: starting the stream afresh (${starts.current})`);
      // (Not at once: the old video's decoder is let go first. A TV has only a few, and making new
      // ones faster than it frees the old ran it out of them: nothing played until it was restarted.)
      window.setTimeout(() => setGeneration((g) => g + 1), Math.max(wait, 1500) * Math.max(starts.current, 1));
    };
    // (A moment first: channels gone through quickly, Up held down, aren't each started on the server.)
    const settle = window.setTimeout(() => void import("hls.js").then(({ default: Hls }) => {
      if (!live) return;
      // (Opened straight on a channel, or started afresh: the channels, or the new video, first.)
      if (!Hls.isSupported()) {
        if (nativeHls()) {
          v.src = url;
          void v.play().catch(() => undefined);
        } else setError("This browser can't play live TV.");
        return;
      }
      // (The first playlist can take a while: the server starts the channel's stream for it.)
      const hls = new Hls({ backBufferLength: 30, maxBufferLength: 30, liveSyncDurationCount: 3, manifestLoadingTimeOut: 30_000 });
      hls.on(Hls.Events.MANIFEST_PARSED, () => void v.play().catch(() => undefined));
      // The server's stream for the channel can start again (the server restarted, say): its pieces
      // are then numbered from nought on a new clock, under a new stream id, and hls.js, matching
      // them to the old ones, jumps back or gets stuck. A new stream is started afresh here.
      let stream = "";
      // (Logged: what hls.js loads and plays, for finding what went wrong when something does.)
      const name = (u: string) => u.split("/").slice(-2).join("/");
      hls.on(Hls.Events.LEVEL_LOADED, (_e, d) => {
        const f = d.details.fragments;
        console.log(`live: playlist ${f.length ? `${f[0].sn}..${f[f.length - 1].sn} ${name(f[f.length - 1].url)} ${f[0].start.toFixed(1)}-${(f[f.length - 1].start + f[f.length - 1].duration).toFixed(1)} s` : "empty"}, at ${v.currentTime.toFixed(1)}`);
        const sid = /\/livetv\/s\/([^/]+)\//.exec(d.details.fragments[0]?.url ?? "")?.[1] ?? "";
        if (stream && sid && sid !== stream) again("the server's stream started again", 0, true);
        if (sid) stream = sid;
      });
      hls.on(Hls.Events.FRAG_LOADED, (_e, d) => console.log(`live: loaded ${d.frag.sn} ${name(d.frag.url)} ${d.frag.start.toFixed(1)} s +${d.frag.duration.toFixed(1)}`));
      hls.on(Hls.Events.FRAG_BUFFERED, (_e, d) => {
        const b = v.buffered;
        console.log(`live: buffered ${d.frag.sn}; at ${v.currentTime.toFixed(1)}, buffer ${b.length ? `${b.start(0).toFixed(1)}-${b.end(b.length - 1).toFixed(1)} (${b.length} ranges)` : "none"}`);
      });
      hls.on(Hls.Events.ERROR, (_e, d) => {
        console.warn(`live: hls ${d.type} ${d.details}${d.fatal ? " (fatal)" : ""}${d.frag ? ` piece ${d.frag.sn}` : ""}${d.response ? ` http ${d.response.code}` : ""}, at ${v.currentTime.toFixed(1)}`);
        if (!d.fatal || !live) return;
        if (d.type === Hls.ErrorTypes.MEDIA_ERROR && Date.now() - lastReset.current > 30_000) {
          lastReset.current = Date.now();
          hls.recoverMediaError();
        } else again(`hls ${d.details}`, d.type === Hls.ErrorTypes.NETWORK_ERROR ? 2000 : 0);
      });
      hls.loadSource(url);
      hls.attachMedia(v);
      destroy = () => hls.destroy();
      // The watchdog, every two seconds: not moving while meant to play (seeking too: hls.js can seek
      // over and over and get nowhere).
      let seen = { t: -1, stuckSince: Date.now(), smoothSince: Date.now() };
      watchdog = window.setInterval(() => {
        if (!live || v.paused) return;
        const now = Date.now();
        const moving = v.currentTime > seen.t + 0.5;
        seen = { t: v.currentTime, stuckSince: moving ? now : seen.stuckSince, smoothSince: moving ? seen.smoothSince : now };
        if (now - seen.stuckSince > 10_000) again("stalled");
        else if (now - seen.smoothSince > 20_000) starts.current = 0;
      }, 2000);
    }), 400);
    return () => {
      live = false;
      window.clearTimeout(settle);
      window.clearInterval(watchdog);
      destroy();
      v.removeAttribute("src");
      v.load();
    };
  }, [id, ready, generation]); // eslint-disable-line react-hooks/exhaustive-deps -- (begin only sets state)

  useEffect(() => {
    bridge()?.keepAwake(true);
    return () => {
      bridge()?.keepAwake(false);
      window.clearTimeout(infoTimer.current);
    };
  }, []);

  // Keys (a remote's while nothing in the player has the focus): up and down change channel (the
  // guide's order; Channel Up is the next number), OK shows what's on, play/pause pauses.
  // (Set before the page is drawn, not after: a key pressed as the next channel's page appeared,
  // before an effect had run, went by the channel before's place and zapped to the same channel.)
  const keys = useRef<(e: KeyboardEvent) => void>(() => undefined);
  useLayoutEffect(() => {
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
        key={generation}
        ref={video}
        className="pf-video"
        poster={NO_POSTER}
        autoPlay
        playsInline
        onWaiting={() => setWaiting(true)}
        onPlaying={() => setWaiting(false)}
        onCanPlay={() => setWaiting(false)}
        // (With hls.js, its errors and the watchdog above decide; the browser's own HLS only has this.)
        onError={(e) => !e.currentTarget.src.startsWith("blob:") && e.currentTarget.getAttribute("src") && setError("This channel isn't playing right now.")}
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

// ------------------------------------------------------------------ a programme to come

/**
 * A programme's own screen: what it is, and Remind me (a pop-up when it starts, anywhere in
 * Playfish) and Record (made in the background, to watch from Recordings). Watch, when it's on.
 */
function ProgramInfo({ c, p, now, onClose, onWatch }: { c: LiveChannel; p: LiveProgram; now: number; onClose: () => void; onWatch: () => void }) {
  const qc = useQueryClient();
  const reminders = useQuery({ queryKey: REMINDERS_KEY, queryFn: api.liveReminders });
  const recordings = useQuery({ queryKey: RECORDINGS_KEY, queryFn: api.recordings });
  const reminder = reminders.data?.find((r) => r.channel_id === c.id && r.start === p.start);
  const recording = recordings.data?.find((r) => r.channel_id === c.id && r.start === p.start);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const navigate = useNavigate();
  const run = async (f: () => Promise<unknown>) => {
    setBusy(true);
    setError(null);
    try {
      await f();
      refresh(qc);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };
  const airing = p.start <= now && now < p.end;
  const first = useRef<HTMLDivElement>(null);
  // (With a remote: the first choice has the focus, after the dialog has taken it.)
  useEffect(() => {
    const t = window.setTimeout(() => first.current?.querySelector<HTMLElement>("button")?.focus(), 0);
    return () => window.clearTimeout(t);
  }, []);
  return (
    <Modal
      title={p.title}
      onClose={onClose}
      footer={
        <div className="pf-program-actions" ref={first}>
          {airing && (
            <Button variant="primary" onClick={onWatch}>
              ▶ Watch now
            </Button>
          )}
          {!airing &&
            (reminder ? (
              <Button disabled={busy} onClick={() => void run(() => api.removeReminder(reminder.id))}>
                🔕 Don't remind me
              </Button>
            ) : (
              <Button variant="primary" disabled={busy} onClick={() => void run(() => api.addReminder(ref(c, p)))}>
                🔔 Remind me
              </Button>
            ))}
          {!recording ? (
            <Button disabled={busy} onClick={() => void run(() => api.addRecording(ref(c, p)))}>
              ● Record
            </Button>
          ) : recording.status === "scheduled" ? (
            <Button disabled={busy} onClick={() => void run(() => api.removeRecording(recording.id))}>
              Don't record
            </Button>
          ) : recording.status === "recording" ? (
            <Button disabled={busy} onClick={() => void run(() => api.stopRecording(recording.id))}>
              ■ Stop recording
            </Button>
          ) : recording.status === "done" ? (
            <Button onClick={() => navigate(`/play/recording/${recording.id}`)}>▶ Play the recording</Button>
          ) : null}
          <Button onClick={onClose}>Close</Button>
        </div>
      }
    >
      <div className="pf-program">
        <Logo c={c} size={64} />
        <div>
          <div className="muted small">
            {c.number != null && `${c.number} · `}
            {c.name}
          </div>
          <div>
            {[p.episode, `${day(p.start)}, ${hhmm(p.start)} – ${hhmm(p.end)}`, p.rating].filter(Boolean).join(" · ")}
          </div>
          {reminder && <Badge tone="info">🔔 You'll be reminded when it starts</Badge>}
          {recording?.status === "scheduled" && <Badge tone="warn">● It will be recorded</Badge>}
          {recording?.status === "recording" && <Badge tone="bad">● Recording now</Badge>}
          {recording?.status === "finishing" && <Badge tone="info">Recorded: finishing it</Badge>}
          {p.summary && <p className="pf-program-summary">{p.summary}</p>}
          {error && <div className="form-error">{error}</div>}
        </div>
      </div>
    </Modal>
  );
}

// ------------------------------------------------------------------ reminders

/**
 * The pop-up for a reminder whose programme is starting (or has just started), wherever someone
 * is in Playfish: Watch goes to the channel, Close puts it away. Either way the reminder is done.
 */
export function LiveReminders() {
  const qc = useQueryClient();
  const navigate = useNavigate();
  const q = useQuery({ queryKey: REMINDERS_KEY, queryFn: api.liveReminders, refetchInterval: 60_000 });
  const [now, setNow] = useState(nowSecs);
  useEffect(() => {
    const i = window.setInterval(() => setNow(nowSecs()), 10_000);
    return () => window.clearInterval(i);
  }, []);
  const due = (q.data ?? []).find((r) => r.start <= now + 15 && now < r.end);
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!due) return;
    const t = window.setTimeout(() => box.current?.querySelector<HTMLElement>("button")?.focus(), 0);
    return () => window.clearTimeout(t);
  }, [due]);
  if (!due) return null;
  const done = async (r: LiveReminder) => {
    qc.setQueryData<LiveReminder[]>(REMINDERS_KEY, (d) => d?.filter((x) => x.id !== r.id));
    await api.removeReminder(r.id).catch(() => undefined);
  };
  return (
    <Modal
      title={due.start > now ? "Starting now" : "On now"}
      onClose={() => void done(due)}
      footer={
        <div className="pf-program-actions" ref={box}>
          <Button
            variant="primary"
            onClick={() => {
              void done(due);
              sessionStorage.setItem(LAST_KEY, due.channel_id);
              navigate(`/live/${encodeURIComponent(due.channel_id)}`);
            }}
          >
            ▶ Watch
          </Button>
          <Button onClick={() => void done(due)}>Close</Button>
        </div>
      }
    >
      <div className="pf-reminder">
        <strong>{due.title}</strong>
        {due.episode && <span> · {due.episode}</span>}
        <div className="muted small">
          {due.channel_name} · {hhmm(due.start)} – {hhmm(due.end)}
        </div>
      </div>
    </Modal>
  );
}

// ------------------------------------------------------------------ recordings

const STATUS: Record<Recording["status"], [string, "info" | "warn" | "bad" | "good"]> = {
  scheduled: ["To be recorded", "info"],
  recording: ["Recording now", "bad"],
  finishing: ["Finishing", "info"],
  done: ["Recorded", "good"],
  failed: ["Not recorded", "warn"],
};

/** The recordings: to come, being made, made (to watch), and those that failed. */
export function RecordingsPage() {
  const qc = useQueryClient();
  const navigate = useNavigate();
  const q = useQuery({
    queryKey: RECORDINGS_KEY,
    queryFn: api.recordings,
    // (Asked again while one is being made: it turns into a recording to watch.)
    refetchInterval: (x) => (x.state.data?.some((r) => r.status === "recording" || r.status === "finishing" || r.status === "scheduled") ? 15_000 : false),
  });
  const [busy, setBusy] = useState<number | null>(null);
  const act = async (id: number, f: () => Promise<unknown>) => {
    setBusy(id);
    try {
      await f();
    } finally {
      setBusy(null);
      refresh(qc);
    }
  };
  if (q.isPending) return <Loading />;
  if (q.isError) return <ErrorState error={q.error} retry={() => void q.refetch()} />;
  const all = q.data;
  const coming = all.filter((r) => r.status === "scheduled" || r.status === "recording" || r.status === "finishing").sort((a, b) => a.start - b.start);
  const made = all.filter((r) => r.status === "done" || r.status === "failed");
  const row = (r: Recording) => (
    <li key={r.id} className="pf-rec">
      <div className="pf-rec-what">
        <strong>{r.title}</strong>
        {r.episode && <span> · {r.episode}</span>}
        <div className="muted small">
          {r.channel_name} · {day(r.start)}, {hhmm(r.start)} – {hhmm(r.end)}
          {r.size ? ` · ${formatBytes(r.size)}` : ""}
        </div>
        {r.error && <div className={r.status === "failed" ? "form-error" : "muted small"}>{r.error}</div>}
      </div>
      <Badge tone={STATUS[r.status][1]}>{STATUS[r.status][0]}</Badge>
      <div className="pf-rec-actions">
        {r.status === "done" && (
          <Button variant="primary" size="sm" onClick={() => navigate(`/play/recording/${r.id}`)}>
            ▶ Play
          </Button>
        )}
        {r.status === "recording" && (
          <Button size="sm" disabled={busy === r.id} onClick={() => void act(r.id, () => api.stopRecording(r.id))}>
            ■ Stop
          </Button>
        )}
        <Button size="sm" variant="danger" disabled={busy === r.id} onClick={() => void act(r.id, () => api.removeRecording(r.id))}>
          {r.status === "scheduled" ? "Don't record" : "Delete"}
        </Button>
      </div>
    </li>
  );
  return (
    <div className="page pf-recordings">
      <PageHeader title="Recordings" />
      {all.length === 0 && <EmptyState title="Nothing recorded yet" hint="In Live TV, move the guide on to later with ▶ and choose a programme to come: Record makes it in the background." />}
      {coming.length > 0 && (
        <section>
          <h3>Coming up</h3>
          <ul className="pf-rec-list">{coming.map(row)}</ul>
        </section>
      )}
      {made.length > 0 && (
        <section>
          <h3>Recorded</h3>
          <ul className="pf-rec-list">{made.map(row)}</ul>
        </section>
      )}
    </div>
  );
}
