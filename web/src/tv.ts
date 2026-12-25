/**
 * The TV layout ("10-foot UI"): bigger, and driven with a remote. Arrow keys move the focus to
 * the nearest thing in that direction (spatial navigation), OK activates it, Back goes back.
 *
 * On when the browser is a TV's (or Playfish's Android TV app, which says "PlayfishTV"), or when
 * someone turned it on in Preferences (kept in this browser).
 */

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

function visible(el: HTMLElement): boolean {
  if (el.closest("[inert]")) return false;
  const r = el.getBoundingClientRect();
  if (r.width === 0 || r.height === 0) return false;
  const s = getComputedStyle(el);
  return s.visibility !== "hidden" && s.display !== "none" && Number(s.opacity) > 0.05;
}

/** The place to look in: an open dialog or menu keeps the focus inside it. */
function scope(): ParentNode {
  return document.querySelector(".modal-backdrop .modal, .pf-menu, .pf-pop-menu") ?? document;
}

type Dir = "left" | "right" | "up" | "down";

/** The nearest focusable thing in a direction (by distance along it, sideways counting double). */
function nearest(from: HTMLElement, dir: Dir): HTMLElement | null {
  const a = from.getBoundingClientRect();
  const ax = a.left + a.width / 2;
  const ay = a.top + a.height / 2;
  let best: HTMLElement | null = null;
  let bestScore = Infinity;
  for (const el of scope().querySelectorAll<HTMLElement>(FOCUSABLE)) {
    if (el === from || !visible(el)) continue;
    const b = el.getBoundingClientRect();
    const bx = b.left + b.width / 2;
    const by = b.top + b.height / 2;
    let along: number, side: number;
    if (dir === "left") [along, side] = [a.left - b.right, Math.abs(by - ay)];
    else if (dir === "right") [along, side] = [b.left - a.right, Math.abs(by - ay)];
    else if (dir === "up") [along, side] = [a.top - b.bottom, Math.abs(bx - ax)];
    else [along, side] = [b.top - a.bottom, Math.abs(bx - ax)];
    // Has to be in that direction (a little overlap is fine).
    if (along < -Math.min(a.width, a.height) / 2) continue;
    const score = Math.max(along, 0) + side * 2;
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
  return all.find((el) => el.matches(".media-card")) ?? all.find((el) => el.matches(".btn-primary")) ?? all[0] ?? [...scope().querySelectorAll<HTMLElement>(FOCUSABLE)].find(visible) ?? null;
}

const ARROWS: Record<string, Dir> = { ArrowLeft: "left", ArrowRight: "right", ArrowUp: "up", ArrowDown: "down" };

/** The Android TV app's bridge (window.PlayfishTV), when running inside it. */
interface Bridge {
  changeServer(): void;
  keepAwake(on: boolean): void;
}
export function bridge(): Bridge | null {
  return (window as unknown as { PlayfishTV?: Bridge }).PlayfishTV ?? null;
}

/**
 * The remote's Back, for the Android TV app (which calls window.playfishBack()): closes a dialog,
 * leaves the player's controls, or goes back a page. False at Home: the app then closes.
 */
function back(): boolean {
  const modal = document.querySelector(".modal-backdrop");
  if (modal) {
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    return true;
  }
  const active = document.activeElement as HTMLElement | null;
  if (document.querySelector(".pf-player") && active && active !== document.body) {
    active.blur();
    return true;
  }
  if (location.pathname === "/") return false;
  // Back a page; Home when there's nothing to go back to (opened straight on this page).
  if (history.length > 1) history.back();
  else location.assign("/");
  return true;
}

/** Turns the TV layout on for this page: a class on <html>, and the remote's keys. */
export function startTv() {
  document.documentElement.classList.add("tv");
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
        // Typing in a text field: left and right move the cursor there.
        if (active && (active.tagName === "INPUT" || active.tagName === "TEXTAREA") && (dir === "left" || dir === "right")) {
          const input = active as HTMLInputElement;
          if (input.type === "text" || input.type === "password" || input.type === "search" || input.type === "") return;
        }
        const next = active && active !== document.body ? nearest(active, dir) : first();
        if (next) {
          e.preventDefault();
          next.focus({ preventScroll: true });
          // (Instant: Android TV web views drop smooth scrolls started while the focus moves.)
          next.scrollIntoView({ block: "nearest", inline: "nearest" });
        }
        return;
      }
      // Back (the remote's Back is Escape or BrowserBack; Backspace outside text fields).
      const back = e.key === "BrowserBack" || e.key === "GoBack" || (e.key === "Backspace" && !(active && ["INPUT", "TEXTAREA"].includes(active.tagName)));
      if (back && !document.querySelector(".modal-backdrop")) {
        e.preventDefault();
        // In the player, Back first leaves its controls; then it leaves the player.
        if (inPlayer && active && active !== document.body) active.blur();
        else history.back();
      }
    },
    true,
  );
  // Something to start from on every page.
  const focusFirst = () => {
    const a = document.activeElement;
    // (Not in the player: there the remote's keys go to the video until someone presses Down.)
    // (The logo at the top of the sidebar is where Android's web view puts the focus at first.)
    const nothing = !a || a === document.body || (a as HTMLElement).matches(".sidebar-brand");
    if (nothing && !document.querySelector(".pf-player")) first()?.focus({ preventScroll: true });
  };
  new MutationObserver(() => window.requestAnimationFrame(focusFirst)).observe(document.body, { childList: true, subtree: true });
}
