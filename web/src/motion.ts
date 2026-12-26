// web/playfish/motion.ts
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// TV motion: rows and pages glide to the focus and the banner crossfades.

/**
 * Motion on a TV: rows and pages glide to the focus instead of jumping, the banner crossfades,
 * posters and pages fade in. Android TV web views drop the browser's own smooth scrolling, so the
 * gliding is done here, a frame at a time.
 *
 * A preference of this device (Preferences → This device → Animations), kept in this browser: on
 * unless the system asks for less motion. Off, everything moves at once (class "motion" on <html>
 * switches the CSS animations).
 */

const KEY = "playfish.motion";

export function motionOn(): boolean {
  const saved = localStorage.getItem(KEY);
  if (saved !== null) return saved === "on";
  return !window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
}

export function setMotion(on: boolean) {
  localStorage.setItem(KEY, on ? "on" : "off");
  document.documentElement.classList.toggle("motion", on);
}

export function startMotion() {
  document.documentElement.classList.toggle("motion", motionOn());
}

type Axis = "x" | "y";
type Target = Element | Window;
const running = new Map<Target, Partial<Record<Axis, number>>>();

const read = (t: Target, axis: Axis) => (t === window ? (axis === "y" ? window.scrollY : window.scrollX) : axis === "y" ? (t as Element).scrollTop : (t as Element).scrollLeft);

function write(t: Target, axis: Axis, v: number) {
  if (t === window) window.scrollTo(axis === "y" ? { top: v } : { left: v });
  else if (axis === "y") (t as Element).scrollTop = v;
  else (t as Element).scrollLeft = v;
}

/** Scrolls `t` along `axis` to `to`: gliding (ease-out, about a quarter of a second), or at once. */
export function glide(t: Target, axis: Axis, to: number, ms = 260, now = false) {
  const frames = running.get(t) ?? {};
  running.set(t, frames);
  if (frames[axis] !== undefined) cancelAnimationFrame(frames[axis]!);
  frames[axis] = undefined;
  const from = read(t, axis);
  if (now || !motionOn() || Math.abs(to - from) < 2) {
    write(t, axis, to);
    return;
  }
  const start = performance.now();
  const step = (time: number) => {
    const k = Math.min(1, (time - start) / ms);
    const eased = 1 - Math.pow(1 - k, 3);
    write(t, axis, from + (to - from) * eased);
    frames[axis] = k < 1 ? requestAnimationFrame(step) : undefined;
  };
  frames[axis] = requestAnimationFrame(step);
}

/** Whether `t` is gliding along `axis` now. */
export function gliding(t: Target, axis: Axis): boolean {
  return running.get(t)?.[axis] !== undefined;
}

const scrolls = (overflow: string) => overflow === "auto" || overflow === "scroll";

/**
 * Brings `el` into view, with room round it (`mx` across, `my` up and down): its rows (anything
 * scrolling it sideways or up and down) and the page, each only as far as needed.
 */
export function reveal(el: Element, opts: { mx?: number; my?: number; now?: boolean } = {}) {
  const { mx = 32, my = 48, now = false } = opts;
  for (let p = el.parentElement; p && p !== document.body && p !== document.documentElement; p = p.parentElement) {
    const s = getComputedStyle(p);
    const r = el.getBoundingClientRect();
    const c = p.getBoundingClientRect();
    if (scrolls(s.overflowX) && p.scrollWidth > p.clientWidth + 1) {
      const d = r.left - mx < c.left ? r.left - mx - c.left : r.right + mx > c.right ? r.right + mx - c.right : 0;
      if (d) glide(p, "x", Math.max(0, Math.min(p.scrollWidth - p.clientWidth, p.scrollLeft + d)), 260, now);
    }
    if (scrolls(s.overflowY) && p.scrollHeight > p.clientHeight + 1) {
      const d = r.top - my < c.top ? r.top - my - c.top : r.bottom + my > c.bottom ? r.bottom + my - c.bottom : 0;
      if (d) glide(p, "y", Math.max(0, Math.min(p.scrollHeight - p.clientHeight, p.scrollTop + d)), 260, now);
    }
  }
  const r = el.getBoundingClientRect();
  const d = r.top - my < 0 ? r.top - my : r.bottom + my > window.innerHeight ? r.bottom + my - window.innerHeight : 0;
  if (d) glide(window, "y", Math.max(0, window.scrollY + d), 260, now);
}
