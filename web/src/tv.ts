// web/src/tv.ts
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// TV remote navigation: moving the focus with the arrow keys, OK and Back.

/**
 * TVs: the remote, and the TV layout ("10-foot UI").
 *
 * The remote: arrow keys move the focus to the nearest thing in that direction (spatial
 * navigation), OK activates it, Back goes back. Always on in a TV's browser (and Playfish's
 * Android TV app, which says "PlayfishTV"), whatever the layout, so the layout can always be
 * turned back on from the remote; also on wherever the TV layout is.
 *
 * The TV layout: bigger, for across the room. On by itself on TVs; Preferences can turn it on or
 * off (kept in this browser).
 */

import { glide, gliding, reveal } from "./motion";

const KEY = "playfish.tv";

const looksLikeTv = () => /PlayfishTV|Android TV|GoogleTV|AFT[A-Z]|BRAVIA|SMART-TV|SmartTV|Tizen|Web0S|webOS|HbbTV|CrKey/i.test(navigator.userAgent);

export function tvMode(): boolean {
  const saved = localStorage.getItem(KEY);
  return saved === null ? looksLikeTv() : saved === "on";
}

export function setTvMode(on: boolean | null) {
  if (on === null) localStorage.removeItem(KEY);
  else localStorage.setItem(KEY, on ? "on" : "off");
  window.location.reload();
}

/** Running inside Playfish's Android TV app (which offers a few things of its own). */
export const androidTvApp = () => typeof (window as unknown as { PlayfishTV?: unknown }).PlayfishTV !== "undefined";

const FOCUSABLE = 'a[href], button:not([disabled]), input:not([disabled]):not([type="hidden"]), select:not([disabled]), textarea, [tabindex]:not([tabindex="-1"])';

/** A checkbox or radio button inside its label. */
const tickable = (el: Element | null): el is HTMLInputElement => el instanceof HTMLInputElement && (el.type === "checkbox" || el.type === "radio");

/**
 * What the remote sees of something: itself, or for a checkbox or radio button its label. Toggle
 * switches hide the real checkbox (invisible, 1px) under the switch they draw.
 */
function box(el: HTMLElement): HTMLElement {
  return (tickable(el) && el.closest("label")) || el;
}

function visible(el: HTMLElement): boolean {
  if (el.closest("[inert]")) return false;
  if (getComputedStyle(el).display === "none") return false;
  const b = box(el);
  const r = b.getBoundingClientRect();
  if (r.width === 0 || r.height === 0) return false;
  const s = getComputedStyle(b);
  return s.visibility !== "hidden" && s.display !== "none" && Number(s.opacity) > 0.05;
}

/** Open dialogs and menus (each closes on Escape): Playfish's own, and a library's filter and sort lists. */
const MENUS = ".modal-backdrop, .pf-menu, .pf-pop-menu, .lv-menu";

/** The place to look in: an open dialog or menu keeps the focus inside it. */
function scope(): ParentNode {
  return document.querySelector(MENUS.replace(".modal-backdrop", ".modal-backdrop .modal")) ?? document;
}

type Dir = "left" | "right" | "up" | "down";

/** The nearest focusable thing in a direction (by distance along it, sideways counting double). */
function nearest(from: HTMLElement, dir: Dir): HTMLElement | null {
  const a = box(from).getBoundingClientRect();
  const ax = a.left + a.width / 2;
  const ay = a.top + a.height / 2;
  let best: HTMLElement | null = null;
  let bestScore = Infinity;
  for (const el of scope().querySelectorAll<HTMLElement>(FOCUSABLE)) {
    // (The logo at the top of the menu is a link Home, but not somewhere to stop: Home is just below.)
    // (Nor a card's ⋯ button: holding OK on the card opens its menu, so the arrows go card to card.)
    if (el === from || el.matches(".sidebar-brand, .pf-card-menu") || !visible(el)) continue;
    // The menu and the page are separate: the arrows stay in the one they're in (Left from the page
    // and Right from the menu cross over, handled by the caller).
    if (inMenu(el) !== inMenu(from)) continue;
    const b = box(el).getBoundingClientRect();
    const bx = b.left + b.width / 2;
    const by = b.top + b.height / 2;
    // Sideways: the gap between the two edges (none when one is straight above, below or beside the
    // other), so a wide thing (a switch's label spans the page) is as near as a narrow one; the
    // distance between centres only breaks ties.
    const gap = (lo1: number, hi1: number, lo2: number, hi2: number) => Math.max(0, Math.max(lo1, lo2) - Math.min(hi1, hi2));
    let along: number, side: number, centres: number;
    if (dir === "left" || dir === "right") {
      along = dir === "left" ? a.left - b.right : b.left - a.right;
      side = gap(a.top, a.bottom, b.top, b.bottom);
      centres = Math.abs(by - ay);
    } else {
      along = dir === "up" ? a.top - b.bottom : b.top - a.bottom;
      side = gap(a.left, a.right, b.left, b.right);
      centres = Math.abs(bx - ax);
    }
    // Has to be in that direction (a little overlap is fine); and Left and Right stay in the row
    // (beside it, not diagonally up or down: from a row's first card, Left opens the menu).
    if (along < -Math.min(a.width, a.height) / 2) continue;
    if ((dir === "left" || dir === "right") && side > 0) continue;
    const score = Math.max(along, 0) + side * 2 + centres * 0.1;
    if (score < bestScore) {
      bestScore = score;
      best = el;
    }
  }
  return best;
}

/** Where to start on a page: its first card, else its main button (Play), else its first link. */
function first(): HTMLElement | null {
  const main = document.querySelector<HTMLElement>(".content") ?? document.body;
  const all = [...main.querySelectorAll<HTMLElement>(FOCUSABLE)].filter(visible);
  // (A film's or series' page on a TV starts on Play, above its episodes.)
  if (main.querySelector(".pf-detail-tv")) return all.find((el) => el.matches(".btn-primary")) ?? all[0] ?? null;
  return all.find((el) => el.matches(".media-card")) ?? all.find((el) => el.matches(".btn-primary")) ?? all[0] ?? [...scope().querySelectorAll<HTMLElement>(FOCUSABLE)].find(visible) ?? null;
}

const ARROWS: Record<string, Dir> = { ArrowLeft: "left", ArrowRight: "right", ArrowUp: "up", ArrowDown: "down" };

/**
 * The menu (the sidebar). In the TV layout it's a strip of icons that opens over the page while it
 * has the focus. Going into it lands on the page's own entry; coming out goes back to where the
 * focus was on the page.
 */
const menu = () => document.querySelector<HTMLElement>(".sidebar");
const inMenu = (el: Element | null) => !!el && !!menu()?.contains(el);
let lastOnPage: HTMLElement | null = null;

function openMenu(): boolean {
  const m = menu();
  const entry = m?.querySelector<HTMLElement>(".nav-link.active") ?? m?.querySelector<HTMLElement>(".nav-link");
  if (!entry || !visible(entry)) return false;
  entry.focus({ preventScroll: true });
  reveal(entry);
  return true;
}

function backToPage(): boolean {
  const to = lastOnPage && lastOnPage.isConnected && visible(lastOnPage) ? lastOnPage : first();
  if (!to || inMenu(to)) return false;
  to.focus({ preventScroll: true });
  reveal(box(to));
  return true;
}

/** The Android TV app's bridge (window.PlayfishTV), when running inside it. */
interface Bridge {
  changeServer(): void;
  keepAwake(on: boolean): void;
  /** Continue watching for the TV's home screen (watchNext.ts); not in the app's first version. */
  watchNext?(items: string): void;
  /** The app's version, and looking for an update now (the app's 0.3.0 on). */
  appVersion?(): string;
  checkForUpdate?(): void;
  /** About → UPDATE: downloads the newest release and hands it to Android's installer (0.4.0 on). */
  installUpdate?(): void;
}
export function bridge(): Bridge | null {
  return (window as unknown as { PlayfishTV?: Bridge }).PlayfishTV ?? null;
}

/**
 * The remote's Back, for the Android TV app (which calls window.playfishBack()): closes a dialog
 * or menu, leaves the player's controls, or goes back a page. False at Home: the app then closes.
 */
/**
 * Closes the open dialog or menu (on Escape), and gives the focus back to what opened it: the
 * button, or for a card's menu the card (not its ⋯ button, which the arrows skip).
 */
function closeMenu() {
  const active = document.activeElement;
  const owner =
    active?.closest(".pf-card-wrap")?.querySelector<HTMLElement>(".media-card") ??
    active?.closest(".lv-dropdown, .pf-pop")?.querySelector<HTMLElement>(":scope > button") ??
    null;
  document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  if (owner) window.requestAnimationFrame(() => owner.focus({ preventScroll: true }));
}

/** After OK on a menu's button: if that opened it, the focus goes to its first choice. */
function intoMenu(button: HTMLElement) {
  // (Once the page has drawn the menu.)
  window.requestAnimationFrame(() => {
    if (button.getAttribute("aria-expanded") !== "true") return;
    const list = button.parentElement?.querySelector<HTMLElement>(":scope > .lv-menu, :scope > .pf-pop-menu");
    const choice = list && [...list.querySelectorAll<HTMLElement>(FOCUSABLE)].find(visible);
    choice?.focus({ preventScroll: true });
  });
}

function back(): boolean {
  // An open dialog or menu closes first (they close on Escape).
  if (document.querySelector(MENUS)) {
    closeMenu();
    return true;
  }
  const active = document.activeElement as HTMLElement | null;
  if (document.querySelector(".pf-player") && active && active !== document.body) {
    active.blur();
    return true;
  }
  // At Home: Back opens the menu (and the page goes back to its top); Back in the menu closes the app.
  if (location.pathname === "/") {
    if (inMenu(document.activeElement)) return false;
    glide(window, "y", 0);
    return openMenu();
  }
  // Back a page; Home when there's nothing to go back to (opened straight on this page).
  if (history.length > 1) history.back();
  else location.assign("/");
  return true;
}

/**
 * Back to a page: the focus goes back to what had it there, and the page to where it was scrolled
 * (kept for each page in the history, as you move about it).
 */
interface Spot {
  id: string;
  y: number;
}
const spots = new Map<string, Spot>();
let restoring: { key: string; until: number } | null = null;
/** Which page in the history this is (React Router keeps a key for each). */
const pageKey = () => ((history.state as { key?: string } | null)?.key ?? "") + location.pathname;

/** How to find `el` again once the page is drawn afresh: what it shows, else where it is. */
function describe(el: HTMLElement): string {
  if (el.dataset.feature) return `f:${el.dataset.feature}`;
  const all = [...document.querySelectorAll<HTMLElement>(`.content ${FOCUSABLE.split(", ").join(", .content ")}`)];
  const href = el.getAttribute("href");
  if (href) return `h:${href}:${all.filter((x) => x.getAttribute("href") === href).indexOf(el)}`;
  return `i:${all.indexOf(el)}`;
}

function find(id: string): HTMLElement | null {
  const all = [...document.querySelectorAll<HTMLElement>(`.content ${FOCUSABLE.split(", ").join(", .content ")}`)];
  const [kind, ...rest] = id.split(":");
  if (kind === "f") return document.querySelector<HTMLElement>(`.content [data-feature="${CSS.escape(rest.join(":"))}"]`);
  if (kind === "h") {
    const n = Number(rest.pop());
    const href = rest.join(":");
    return all.filter((x) => x.getAttribute("href") === href)[n] ?? null;
  }
  return all[Number(rest[0])] ?? null;
}

/** On the way back to a page: once what had the focus is there again, focus it. */
function restore(): boolean {
  if (!restoring) return false;
  if (performance.now() > restoring.until || restoring.key !== pageKey()) {
    restoring = null;
    return false;
  }
  const spot = spots.get(restoring.key);
  const el = spot && find(spot.id);
  if (!spot || !el || !visible(el)) {
    // (Not drawn yet: tried again as the page changes. A long library builds only the cards near
    // where it's scrolled, so it's scrolled back first, once it's long enough.)
    if (spot && document.documentElement.scrollHeight - window.innerHeight >= spot.y - 1 && Math.abs(window.scrollY - spot.y) > 1) window.scrollTo({ top: spot.y });
    return true;
  }
  restoring = null;
  window.scrollTo({ top: spot.y });
  el.focus({ preventScroll: true });
  reveal(box(el), { now: true });
  return true;
}

/** The page's first thing to stop on (its first card, else its main button, else anything). */
function pageFirst(): HTMLElement | null {
  const main = document.querySelector<HTMLElement>(".content");
  if (!main) return null;
  const all = [...main.querySelectorAll<HTMLElement>(FOCUSABLE)].filter((el) => visible(el) && !el.matches(".pf-card-menu"));
  // (A film's or series' page on a TV starts on Play, above its episodes.)
  if (main.querySelector(".pf-detail-tv")) return all.find((el) => el.matches(".btn-primary")) ?? all[0] ?? null;
  return all.find((el) => el.matches(".media-card")) ?? all.find((el) => el.matches(".btn-primary")) ?? all[0] ?? null;
}

/**
 * Choosing something in the menu: the focus moves onto the page it opens (which closes the menu)
 * once that page is there; choosing the page already open just goes back to it.
 */
let leavingMenu = false;
function leaveMenu() {
  if (!leavingMenu || !inMenu(document.activeElement)) {
    leavingMenu = false;
    return;
  }
  const to = pageFirst();
  if (!to) return; // (still loading: tried again as the page changes)
  leavingMenu = false;
  to.focus({ preventScroll: true });
  reveal(box(to));
}

/**
 * Text boxes: landing on one with the remote doesn't bring up the on-screen keyboard (the web view
 * shows it for any focused text box); OK does.
 */
const typeable = (el: Element | null): el is HTMLInputElement | HTMLTextAreaElement =>
  el instanceof HTMLTextAreaElement || (el instanceof HTMLInputElement && ["text", "password", "search", "email", "url", "number", ""].includes(el.type));

/**
 * OK is acted on when it's let go, on what had the focus when it was pressed (and still has). The
 * web view would otherwise act on the press and again on the release: holding OK on a card opened
 * the film's page, and letting go pressed its Play button. Holding OK on a card with a ⋯ menu
 * opens that menu instead, as on Google TV.
 */
let press: { el: HTMLElement; timer: number; long: boolean } | null = null;
// (Android's own long press is 400 ms.)
const HOLD_MS = 400;

/** What OK presses (dropdowns and text boxes keep their own OK: it opens the list, or submits). */
const pressable = (el: HTMLElement | null): el is HTMLElement =>
  !!el && el !== document.body && !(el as HTMLButtonElement).disabled && (tickable(el) || el.matches('a[href], button, [role="button"], [tabindex]:not([tabindex="-1"]):not(input, select, textarea)'));

function cardMenu(card: HTMLElement): HTMLElement | null {
  return card.closest(".pf-card-wrap")?.querySelector<HTMLElement>(".pf-card-menu") ?? null;
}

function openCardMenu(card: HTMLElement) {
  const button = cardMenu(card);
  if (!button) return;
  if (button.getAttribute("aria-expanded") !== "true") button.click();
  window.requestAnimationFrame(() => button.closest(".pf-pop")?.querySelector<HTMLElement>(".pf-pop-menu > *")?.focus());
}

/** Sets this page up: the TV layout (class "tv" on <html>) and the remote (class "remote"). */
export function startTv() {
  const layout = tvMode();
  if (layout) document.documentElement.classList.add("tv");
  if (layout || looksLikeTv()) startRemote();
}

/** The remote's keys, and a focus that can be seen from across the room. */
function startRemote() {
  document.documentElement.classList.add("remote");
  (window as unknown as { playfishBack: () => boolean }).playfishBack = back;
  document.addEventListener(
    "keydown",
    (e) => {
      const dir = ARROWS[e.key];
      const active = document.activeElement as HTMLElement | null;
      // The player handles its own keys while nothing in it has the focus.
      const inPlayer = !!document.querySelector(".pf-player");
      if (inPlayer && (!active || active === document.body || active.tagName === "VIDEO")) return;
      if (dir) {
        // Typing in a text field: left and right move the cursor there, until it's at the start (or
        // the end); then they move the focus like anywhere else.
        if (active && (active.tagName === "INPUT" || active.tagName === "TEXTAREA") && active.dataset.remote !== "locked" && (dir === "left" || dir === "right")) {
          const input = active as HTMLInputElement;
          if (["text", "password", "search", "email", "url", ""].includes(input.type) || active.tagName === "TEXTAREA") {
            const atEdge = dir === "left" ? input.selectionStart === 0 && input.selectionEnd === 0 : input.selectionEnd === input.value.length;
            if (!atEdge) return;
          }
        }
        // Into the menu: its entry for this page. Out of it: back where the focus was.
        if (dir === "right" && inMenu(active) && !document.querySelector(".pf-pop-menu")) {
          if (backToPage()) e.preventDefault();
          return;
        }
        // In the menu, Up and Down go through its entries in order (it's a list, and while it opens
        // its entries are still moving, so where they are on the screen can't be trusted).
        if ((dir === "up" || dir === "down") && active && inMenu(active)) {
          e.preventDefault();
          const entries = [...menu()!.querySelectorAll<HTMLElement>(FOCUSABLE)].filter((el) => !el.matches(".sidebar-brand") && getComputedStyle(el).display !== "none");
          const to = entries[entries.indexOf(active) + (dir === "down" ? 1 : -1)];
          if (to) {
            to.focus({ preventScroll: true });
            reveal(to);
          }
          return;
        }
        const next = active && active !== document.body ? nearest(active, dir) : first();
        // Left with nothing further left on the page: into the menu (not from a dialog or menu,
        // which keeps the focus until it's closed).
        const open = !!document.querySelector(MENUS);
        if (dir === "left" && !next && !open && !inMenu(active) && openMenu()) {
          e.preventDefault();
          return;
        }
        // Nowhere to go: the key stops here. Left to the web view, its own navigation would move the
        // focus somewhere this doesn't know about (into the menu, onto the logo), and a form control
        // would change (a radio button selects the next choice, a dropdown opens its list). On the
        // page, Up and Down scroll a little instead, so a long page can still be read.
        if (!next) {
          e.preventDefault();
          if (!open && !inMenu(active) && (dir === "up" || dir === "down") && !document.querySelector(".pf-home-tv") && !gliding(window, "y")) glide(window, "y", Math.max(0, window.scrollY + (dir === "down" ? 1 : -1) * window.innerHeight * 0.4));
        }
        if (next) {
          e.preventDefault();
          next.focus({ preventScroll: true });
          // (Gliding here: Android TV web views drop the browser's own smooth scrolling.)
          reveal(box(next));
        }
        return;
      }
      // OK on a text box the remote landed on: now it's for typing (and the keyboard comes up).
      if (e.key === "Enter" && typeable(active) && active.dataset.remote === "locked") {
        e.preventDefault();
        delete active.dataset.remote;
        active.readOnly = false;
        active.blur();
        active.dataset.remote = "typing";
        active.focus();
        return;
      }
      // OK: noted now, acted on when it's let go (the keyup below). Held, it repeats: ignored.
      if (e.key === "Enter" && pressable(active)) {
        e.preventDefault();
        if (!e.repeat && !press) {
          const el = active;
          // A press you can see: it sinks a little until OK is let go.
          box(el).classList.add("pf-press");
          const held = el.matches(".media-card") && cardMenu(el);
          press = {
            el,
            long: false,
            timer: held
              ? window.setTimeout(() => {
                  if (press) press.long = true;
                  openCardMenu(el);
                }, HOLD_MS)
              : 0,
          };
        }
        return;
      }
      // Back (the remote's Back is Escape or BrowserBack; Backspace outside text fields).
      const back = e.key === "BrowserBack" || e.key === "GoBack" || (e.key === "Backspace" && !(active && ["INPUT", "TEXTAREA"].includes(active.tagName)));
      if (back && !document.querySelector(".modal-backdrop")) {
        e.preventDefault();
        // An open menu closes first. In the player, Back then leaves its controls; then the player.
        if (document.querySelector(MENUS)) closeMenu();
        else if (inPlayer && active && active !== document.body) active.blur();
        else history.back();
      }
    },
    true,
  );
  document.addEventListener(
    "keyup",
    (e) => {
      if (e.key !== "Enter" || !press) return;
      const { el, timer, long } = press;
      press = null;
      box(el).classList.remove("pf-press");
      window.clearTimeout(timer);
      e.preventDefault();
      // (A checkbox or radio button ticks too: browsers only do that for Space.)
      if (!long && document.activeElement === el) {
        el.click();
        if (el.hasAttribute("aria-expanded")) intoMenu(el);
      }
    },
    true,
  );
  // Where the focus is on each page, for coming back to it; and coming back.
  document.addEventListener("focusin", (e) => {
    const el = e.target as HTMLElement;
    if (restoring || inMenu(el) || !el.closest(".content")) return;
    spots.set(pageKey(), { id: describe(el), y: window.scrollY });
  });
  window.addEventListener(
    "scroll",
    () => {
      const spot = spots.get(pageKey());
      if (spot && !restoring) spot.y = window.scrollY;
    },
    { passive: true },
  );
  window.addEventListener("popstate", () => {
    if (spots.has(pageKey())) restoring = { key: pageKey(), until: performance.now() + 4000 };
  });
  // Something to start from on every page.
  const focusFirst = () => {
    const a = document.activeElement;
    // (Not in the player: there the remote's keys go to the video until someone presses Down.)
    // (The logo at the top of the sidebar is where Android's web view puts the focus at first.)
    if (restore()) return;
    const nothing = !a || a === document.body || (a as HTMLElement).matches(".sidebar-brand");
    if (nothing && !document.querySelector(".pf-player")) first()?.focus({ preventScroll: true });
  };
  new MutationObserver(() =>
    window.requestAnimationFrame(() => {
      leaveMenu();
      focusFirst();
    }),
  ).observe(document.body, { childList: true, subtree: true });
  // Where the focus was on the page, for coming back out of the menu.
  document.addEventListener("focusin", (e) => {
    const el = e.target as HTMLElement;
    if (!inMenu(el) && el !== document.body) lastOnPage = el;
  });
  // A text box the remote lands on is read-only until OK (so no keyboard); leaving it undoes that.
  document.addEventListener(
    "focusin",
    (e) => {
      const el = e.target as Element;
      if (typeable(el) && !el.readOnly && el.dataset.remote !== "typing") {
        el.dataset.remote = "locked";
        el.readOnly = true;
      }
    },
    true,
  );
  document.addEventListener(
    "focusout",
    (e) => {
      const el = e.target as Element;
      if (typeable(el) && el.dataset.remote) {
        if (el.dataset.remote === "locked") el.readOnly = false;
        delete el.dataset.remote;
      }
    },
    true,
  );
  // Choosing in the menu (see leaveMenu).
  document.addEventListener(
    "click",
    (e) => {
      const link = (e.target as Element).closest?.<HTMLAnchorElement>(".sidebar a[href]");
      if (!link || !inMenu(document.activeElement)) return;
      if (new URL(link.href).pathname === location.pathname) {
        window.requestAnimationFrame(() => backToPage());
        return;
      }
      leavingMenu = true;
      window.requestAnimationFrame(() => window.requestAnimationFrame(leaveMenu));
    },
    true,
  );
}
