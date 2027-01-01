// web/tests/tv-remote.spec.ts
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Playwright tests of TV remote navigation against a fake Playfish server.

import { expect, test, type Locator, type Page } from "@playwright/test";
import { readFileSync } from "node:fs";

/** Playfish's version, as the page has it (vite.config.ts: Cargo.toml's). */
const VERSION = /^version\s*=\s*"([^"]+)"/m.exec(readFileSync(new URL("../../Cargo.toml", import.meta.url), "utf8"))![1];

/*
 * Playfish with a TV remote: the arrow keys, OK and Back, as the Android TV app sends them.
 *
 * The remote moves the focus by where things are on the screen (tv.ts), so a change to the layout
 * can quietly make something unreachable. These walk the pages with the keys and check that every
 * control can still be reached.
 */

// ---------------------------------------------------------------- a Playfish server, in fixtures

const user = { user_id: 1, username: "tester", role: "admin", account_id: 1, account_name: "tester", account_role: "admin", main: true, color: "#2bb5a6" };
const movie = (id: number, title: string) => ({
  id, tmdb_id: id, imdb_id: null, title, year: 2000 + id, overview: `About ${title}.`, poster_url: null, backdrop_url: null, monitored: true,
  quality_profile_id: 1, root_folder_id: 1, path: `/data/${title}`, status: "downloaded",
  file: { path: `/data/${title}/${title}.mkv`, size: 1, quality: { name: "1080p" }, imported_at: "2026-01-01T00:00:00Z" },
  added_at: `2026-01-${String(id).padStart(2, "0")}T00:00:00Z`, genres: ["Drama"], language: "English", certification: "PG",
});
const series = (id: number, title: string) => ({
  id, tmdb_id: 100 + id, title, year: 2010 + id, overview: `About ${title}.`, poster_url: null, backdrop_url: null, status: "ended", monitored: true,
  quality_profile_id: 1, root_folder_id: 2, path: `/data/${title}`, episode_count: 10, episode_file_count: 10,
  added_at: `2026-02-${String(id).padStart(2, "0")}T00:00:00Z`, size_on_disk: 1, genres: ["Comedy"], language: "English", certification: "TV-14",
});
const library = (id: number, name: string, slug: string, kind: string) => ({
  id, name, slug, kind, icon: kind === "tv" ? "tv" : "movies", position: id, is_default: false, anime: false, quality_profile_id: null, rules: [], built_in: false,
  root_folders: [{ id, path: `/data/${name}`, media_type: kind, library_id: id, free_space: null }],
});

/** A picture: one pixel. */
const PNG = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==", "base64");

interface Server {
  prefs: Record<string, unknown>;
  saved: Record<string, unknown>[];
}

export async function serve(
  page: Page,
  opts: {
    watching?: boolean;
    backdrops?: (id: number) => string | null;
    movies?: number;
    slow?: () => number;
    /** Libraries kept off Home (Admin → Libraries): 1 is Movies, 2 Series. */
    offHome?: number[];
    /** The server's build (/api/about): the page's is "test-build" (playwright.config.ts). */
    build?: string;
    /** The Android TV app's releases on GitHub (none: nothing is asked of GitHub itself). */
    releases?: { tag_name: string; draft?: boolean; prerelease?: boolean; body?: string; assets: { name: string }[] }[];
    /** The library is Blofish's (Discover and Requests come with it). */
    blofish?: boolean;
    /** Who's signed in, if not the admin "tester". */
    who?: Partial<typeof user> & { explore?: boolean; downloads?: boolean };
    /** Answers of Blofish's API through Playfish (keys like "GET /discover/trending"). */
    blofishApi?: Record<string, unknown>;
    /** More answers of Playfish's own API (keys like "GET /movies/1/tmdb"). */
    api?: Record<string, unknown>;
  } = {},
): Promise<Server> {
  const server: Server = {
    prefs: { audio_language: null, subtitle_language: null, subtitle_mode: "forced", subtitle_size: "medium", quality: "original", autoplay_next: true, home: null },
    saved: [],
  };
  // The Android TV app's bridge (Preferences then offers "Change Playfish's address…").
  await page.addInitScript(() => Object.assign(window, { PlayfishTV: { changeServer() {}, keepAwake() {}, watchNext(items: string) { (window as unknown as { watchNextGot: unknown }).watchNextGot = JSON.parse(items); }, appVersion: () => "0.3.0", installUpdate() { (window as unknown as { installed: number }).installed = ((window as unknown as { installed?: number }).installed ?? 0) + 1; }, checkForUpdate() { (window as unknown as { checked: number }).checked = ((window as unknown as { checked?: number }).checked ?? 0) + 1; } } }));
  const answers: Record<string, unknown> = {
    "GET /about": { name: "Playfish", version: VERSION, build: opts.build ?? "test-build" },
    "GET /status": {
      configured: true,
      source: opts.blofish ? "blofish" : "local",
      user: { ...user, explore: user.role === "admin", downloads: user.role === "admin", ...opts.who },
      blofish_url: "http://blofish:7979",
      library_updated_at: null,
      library_error: null,
      needs_profile: false,
    },
    ...Object.fromEntries(Object.entries(opts.blofishApi ?? {}).map(([k, v]) => [k.replace(" /", " /blofish/"), v])),
    "GET /libraries": [library(1, "Movies", "movies", "movie"), library(2, "Series", "series", "tv")].map((l) => (opts.offHome ? { ...l, on_home: !opts.offHome.includes(l.id) } : l)),
    "GET /movies": Array.from({ length: opts.movies ?? 8 }, (_, i) => movie(i + 1, `Movie ${String(i + 1).padStart(3, "0")}`)),
    "GET /series": Array.from({ length: 8 }, (_, i) => ({ ...series(i + 1, `Series ${i + 1}`), backdrop_url: opts.backdrops?.(i + 1) ?? null })),
    "GET /artists": [],
    "GET /progress": opts.watching
      ? [1, 2, 3].map((id) => ({ kind: "movie", item_id: id, position: 600, duration: 6000, watched: false, title: `Movie ${id}`, subtitle: String(2000 + id), poster_url: null, series_id: null, updated_at: "2026-03-01T00:00:00Z" }))
      : [],
    "GET /progress/all": [],
    "GET /next-up": [],
    "GET /ratings": [],
    "GET /watchlist": [],
    "GET /playlists": [],
    "GET /settings/gpu": { mode: "auto", device: null, found: [], tested_at: "2026-01-01T00:00:00Z", devices: [], active: null, active_label: "CPU" },
    "GET /admin/transcoder": { max_conversions: 0, preset: "fast", crf: 21, ahead_minutes: 3, previews: true, markers: true },
    ...opts.api,
  };
  await page.route("https://api.github.com/**", (route) =>
    route.fulfill({ json: (opts.releases ?? []).map((r) => ({ draft: false, prerelease: false, body: "", ...r })), headers: { "access-control-allow-origin": "*" } }),
  );
  // (Only Playfish's API: the dev server's own modules include paths like /src/api/types.ts.)
  await page.route((url) => url.pathname.startsWith("/api/"), async (route) => {
    const req = route.request();
    const path = new URL(req.url()).pathname.replace(/^\/api/, "");
    const key = `${req.method()} ${path}`;
    // (A slow server: everything but who's signed in takes this long to answer.)
    const wait = key === "GET /status" ? 0 : (opts.slow?.() ?? 0);
    if (wait) await new Promise((r) => setTimeout(r, wait));
    if (key === "GET /prefs") return route.fulfill({ json: server.prefs });
    if (key === "PUT /prefs") {
      server.prefs = req.postDataJSON();
      server.saved.push(server.prefs);
      return route.fulfill({ json: server.prefs });
    }
    if (key in answers) return route.fulfill({ json: answers[key] });
    // Pictures (a backdrop named …/missing… isn't there).
    if (key.startsWith("GET /art/")) return path.includes("missing") ? route.fulfill({ status: 404 }) : route.fulfill({ contentType: "image/png", body: PNG });
    const one = /^GET \/movies\/(\d+)$/.exec(key);
    if (one) return route.fulfill({ json: movie(Number(one[1]), `Movie ${one[1].padStart(3, "0")}`) });
    // A series: two seasons of 6 episodes (each with a still), and specials.
    const show = /^GET \/series\/(\d+)$/.exec(key);
    if (show) {
      const id = Number(show[1]);
      const file = { path: "/x.mkv", size: 1, quality: { id: "1080p", name: "1080p", resolution: 1080, source: "web", rank: 1, kind: "video" }, imported_at: "2026-01-01T00:00:00Z" };
      const ep = (season: number, n: number) => ({ id: season * 100 + n, series_id: id, season, episode: n, title: `Chapter ${season}.${n}`, air_date: "2020-01-01", overview: `What happens in ${season}.${n}.`, monitored: true, status: "downloaded", file, still_url: `/api/art/still-${season}-${n}.png` });
      const seasons = [0, 1, 2].map((season) => ({ season, monitored: true, episodes: Array.from({ length: season ? 6 : 2 }, (_, i) => ep(season, i + 1)) }));
      return route.fulfill({ json: { ...series(id, `Series ${id}`), seasons } });
    }
    return route.fulfill({ status: 404, json: { error: `no fixture for ${key}` } });
  });
  return server;
}

// ---------------------------------------------------------------- the remote

/** What has the focus: a short name for it, and whether it's in the menu. */
async function focused(page: Page): Promise<{ name: string; inMenu: boolean; logo: boolean }> {
  return page.evaluate(() => {
    const el = document.activeElement as HTMLElement | null;
    if (!el || el === document.body) return { name: "(nothing)", inMenu: false, logo: false };
    const label = el.closest("label");
    const text = (el.getAttribute("aria-label") ?? (el instanceof HTMLInputElement && label ? label.textContent : el.textContent) ?? "").trim().replace(/\s+/g, " ");
    return { name: `${el.tagName.toLowerCase()}:${text.slice(0, 40)}`, inMenu: !!el.closest(".sidebar"), logo: !!el.closest(".sidebar-brand") };
  });
}

/** Presses a key until the focus stops moving; everything it landed on, in order. */
async function walk(page: Page, key: string, max = 30): Promise<string[]> {
  const seen = [(await focused(page)).name];
  for (let i = 0; i < max; i++) {
    await page.keyboard.press(key);
    const now = await focused(page);
    expect(now.logo, "the logo is never somewhere to stop").toBe(false);
    if (now.name === seen[seen.length - 1]) break;
    seen.push(now.name);
  }
  return seen;
}

/** The page's own controls (not the menu's), as `focused` names them. */
async function controls(page: Page, selector: string): Promise<string[]> {
  return page.evaluate((sel) => {
    return [...document.querySelectorAll<HTMLElement>(`.content ${sel}`)].map((el) => {
      const label = el.closest("label");
      const text = (el.getAttribute("aria-label") ?? (el instanceof HTMLInputElement && label ? label.textContent : el.textContent) ?? "").trim().replace(/\s+/g, " ");
      return `${el.tagName.toLowerCase()}:${text.slice(0, 40)}`;
    });
  }, selector);
}

async function startOnPage(page: Page) {
  // The page puts the focus on its first control by itself.
  await expect.poll(async () => (await focused(page)).name).not.toBe("(nothing)");
  expect((await focused(page)).inMenu).toBe(false);
}

// ---------------------------------------------------------------- the tests

test.describe("Settings pages", () => {
  test("Preferences: Down and Up reach every switch, and never leave the page", async ({ page }) => {
    await serve(page);
    await page.goto("/preferences");
    await page.getByText("This device").waitFor();
    await startOnPage(page);
    const switches = await controls(page, 'input[type="checkbox"]');
    expect(switches.length).toBe(2);

    // The end of the page, one press at a time: the switches, then the app's buttons (side by
    // side: Down lands on one, Left or Right reaches the other).
    const down = await walk(page, "ArrowDown");
    expect(down.slice(-4, -2)).toEqual(switches);
    const buttons = ["button:Change Playfish's address…", "button:About Playfish"];
    expect(buttons).toContain(down[down.length - 2]);
    expect(down[down.length - 1]).toBe("button:Change password…");
    await page.keyboard.press("ArrowUp");
    const onRow = (await focused(page)).name;
    expect(buttons).toContain(onRow);
    await page.keyboard.press(onRow === buttons[0] ? "ArrowRight" : "ArrowLeft");
    expect(buttons.filter((b) => b !== onRow)).toContain((await focused(page)).name);
    // And back up the same way.
    const up = await walk(page, "ArrowUp");
    expect(up.slice(1, 3)).toEqual([switches[1], switches[0]]);
    expect((await focused(page)).inMenu, "Up stops at the top of the page, not in the menu").toBe(false);
  });

  test("Settings: Down reaches both switches and every GPU choice", async ({ page }) => {
    await serve(page);
    await page.goto("/settings");
    await page.getByText("CPU only").waitFor();
    await page.getByText("Make preview thumbnails").waitFor();
    await startOnPage(page);
    await walk(page, "ArrowUp");
    const wanted = [...(await controls(page, 'input[type="checkbox"]')), ...(await controls(page, 'input[type="radio"]'))];
    expect(wanted.length).toBe(6);
    const down = await walk(page, "ArrowDown");
    for (const w of wanted) expect(down, `Down reaches ${w}`).toContain(w);
    // Moving through the choices doesn't choose one (only OK does).
    expect(await page.locator('input[type="radio"]:checked').evaluate((el) => el.closest("label")?.textContent)).toContain("Automatic");
  });
});

test("OK on a switch flips it", async ({ page }) => {
  const server = await serve(page);
  await page.goto("/preferences");
  await page.getByText("Play the next episode").waitFor();
  await startOnPage(page);
  for (let i = 0; i < 20 && !(await focused(page)).name.includes("Play the next episode"); i++) await page.keyboard.press("ArrowDown");
  expect((await focused(page)).name).toContain("Play the next episode");
  await page.keyboard.press("Enter");
  await expect.poll(() => server.saved.at(-1)?.autoplay_next).toBe(false);
});

test("the menu: Left opens it on this page's entry, its ends stop, Right goes back", async ({ page }) => {
  await serve(page);
  await page.goto("/");
  await page.locator(".media-card").first().waitFor();
  await startOnPage(page);
  const card = (await focused(page)).name;

  await page.keyboard.press("ArrowLeft");
  expect(await focused(page)).toMatchObject({ inMenu: true, name: expect.stringContaining("Home") });
  // Up from Home: nothing above it (the logo doesn't count).
  await page.keyboard.press("ArrowUp");
  expect((await focused(page)).name).toContain("Home");
  // Down to the end (the account button), then once more: nothing below it.
  const down = await walk(page, "ArrowDown");
  expect(down.at(-1)).toContain("tester");
  expect((await focused(page)).inMenu).toBe(true);

  await page.keyboard.press("ArrowRight");
  expect(await focused(page)).toMatchObject({ inMenu: false, name: card });
});

test("the menu: Down goes through its entries in order, even pressed while it opens", async ({ page }) => {
  await serve(page);
  await page.goto("/");
  await page.locator(".media-card").first().waitFor();
  await startOnPage(page);
  await page.keyboard.press("ArrowLeft");
  const names: string[] = [];
  for (let i = 0; i < 4; i++) {
    await page.keyboard.press("ArrowDown");
    names.push((await focused(page)).name);
  }
  expect(names).toEqual(["a:Movies", "a:Series", "a:Watchlist", "a:Playlists"]);
});

test("Home: Down to the end of the page and Up to its top stay on the page", async ({ page }) => {
  await serve(page);
  await page.goto("/");
  await page.locator(".media-card").first().waitFor();
  await startOnPage(page);
  for (const key of ["ArrowDown", "ArrowUp"]) {
    await walk(page, key);
    // (Once more at the end: the web view's own navigation must not take over.)
    await page.keyboard.press(key);
    expect((await focused(page)).inMenu, `${key} at the end stays on the page`).toBe(false);
  }
});

test("a library kept off Home: none of its titles on Home, all of them in its own tab", async ({ page }) => {
  await serve(page, { offHome: [2] });
  await page.goto("/");
  await page.locator(".media-card").first().waitFor();
  await expect(page.locator(".media-card", { hasText: "Movie 001" }).first()).toBeVisible();
  await expect(page.locator(".media-card", { hasText: /Series \d/ })).toHaveCount(0);
  await page.goto("/library/series");
  await expect(page.locator(".media-card", { hasText: "Series 1" }).first()).toBeVisible();
});

test("Admin → Libraries: keeping a library to the people chosen, and off Home", async ({ page }) => {
  await serve(page);
  const person = (user_id: number, username: string, role: string) => ({
    user_id, username, role, first_seen: "2026-01-01T00:00:00Z", last_seen: "2026-01-01T00:00:00Z",
    access: { libraries: null, max_level: 4, allow_unrated: false, max_quality: "original" }, blocked: [],
  });
  const saved: unknown[] = [];
  // (Routes added later are asked first.)
  await page.route((url) => url.pathname.startsWith("/api/admin/"), async (route) => {
    const req = route.request();
    const path = new URL(req.url()).pathname;
    if (path === "/api/admin/users") return route.fulfill({ json: [person(1, "tester", "admin"), person(2, "alex", "user"), person(3, "sam", "user")] });
    if (path === "/api/admin/libraries") return route.fulfill({ json: [{ library_id: 1, users: null, on_home: true }, { library_id: 2, users: null, on_home: true }] });
    if (req.method() === "PUT" && path === "/api/admin/libraries/2") {
      saved.push(req.postDataJSON());
      return route.fulfill({ json: req.postDataJSON() });
    }
    return route.fulfill({ status: 404 });
  });
  await page.goto("/admin/libraries");
  const row = page.getByRole("row", { name: /Series/ });
  await expect(row).toContainText("Everyone");
  await row.getByRole("button", { name: "Edit…" }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByText("alex")).toHaveCount(0);
  await dialog.getByText("Only the people chosen").click();
  // Admins aren't offered: they may watch every library.
  await expect(dialog.getByText("tester")).toHaveCount(0);
  await dialog.getByText("sam").click();
  await dialog.getByText("Show its titles on Home").click();
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(dialog).toHaveCount(0);
  expect(saved).toEqual([{ library_id: 2, users: [3], on_home: false }]);
});

/** Types into a text box as on the TV: OK first (the remote lands on it read-only). */
async function typeIn(box: Locator, text: string) {
  await box.focus();
  await box.press("Enter");
  await box.fill(text);
}

test("Admin → Users: adding an account, and editing one", async ({ page }) => {
  await serve(page);
  const person = (user_id: number, username: string, role: string, has_password = true) => ({
    user_id, username, role, first_seen: "2026-01-01T00:00:00Z", last_seen: "2026-01-01T00:00:00Z", has_password,
    access: { libraries: null, max_level: 4, allow_unrated: false, max_quality: "original" }, blocked: [],
  });
  let people = [person(1, "tester", "admin"), person(2, "alex", "user", false)];
  const sent: [string, string, unknown][] = [];
  await page.route((url) => url.pathname.startsWith("/api/admin/users"), async (route) => {
    const req = route.request();
    const path = new URL(req.url()).pathname;
    if (req.method() !== "GET") sent.push([req.method(), path, req.postDataJSON()]);
    if (req.method() === "POST") people = [...people, person(3, "sam", "user")];
    return route.fulfill({ json: people });
  });
  await page.goto("/admin/users");
  // Someone from before Playfish had accounts: their old password, until they sign in.
  await expect(page.getByRole("row", { name: /alex/ })).toContainText("Old password");
  await page.getByRole("button", { name: "Add user" }).click();
  const dialog = page.getByRole("dialog");
  await typeIn(dialog.getByLabel("Username"), "sam");
  await typeIn(dialog.getByLabel(/^Password/), "secret1");
  await dialog.getByRole("button", { name: "Add" }).click();
  await expect(dialog).toHaveCount(0);
  await expect(page.getByRole("row", { name: /sam/ })).toBeVisible();
  // Your own account: no Delete, and the role stays.
  await page.getByRole("row", { name: /tester/ }).getByRole("button", { name: "Edit…" }).click();
  await expect(dialog.getByRole("button", { name: "Delete…" })).toHaveCount(0);
  await expect(dialog.getByRole("radio", { name: /User/ })).toBeDisabled();
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await page.getByRole("row", { name: /alex/ }).getByRole("button", { name: "Edit…" }).click();
  await dialog.getByRole("radio", { name: /Admin/ }).check();
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(dialog).toHaveCount(0);
  expect(sent).toEqual([
    ["POST", "/api/admin/users", { username: "sam", password: "secret1", role: "user" }],
    ["PUT", "/api/admin/users/2", { role: "admin" }],
  ]);
});

test("first setup: finding and downloading too, with Playfish's own admin account", async ({ page }) => {
  await serve(page);
  await page.route("**/api/status", (route) =>
    route.fulfill({
      json: {
        configured: false, source: null, has_accounts: false, tmdb_key_given: false, downloads_built_in: false, downloads_tmdb_key_given: false, user: null,
        blofish_url: "", library_updated_at: null, library_error: null, needs_profile: false,
      },
    }),
  );
  let body: unknown;
  await page.route("**/api/setup", (route) => ((body = route.request().postDataJSON()), route.fulfill({ status: 400, json: { error: "stop here" } })));
  await page.goto("/");
  await page.getByText("Find and download titles too").click();
  await page.getByRole("button", { name: "Continue" }).click();
  await expect(page.getByRole("heading", { name: "Your media folders" })).toBeVisible();
  // No Blofish to connect to: Playfish sets it up itself.
  await expect(page.getByText("Blofish's address")).toHaveCount(0);
  await typeIn(page.getByLabel("Movies"), "/data/movies");
  await typeIn(page.getByLabel("Series"), "/data/tv");
  // Downloading has no TMDB key here: setup asks for one (not optional).
  await expect(page.getByText("TMDB API key", { exact: true })).toBeVisible();
  await typeIn(page.getByLabel("TMDB API key"), "tmdbkey");
  await typeIn(page.getByLabel("Your username"), "michael");
  await typeIn(page.getByLabel(/^A password/), "secret1");
  const setUp = page.getByRole("button", { name: "Set up" });
  await typeIn(page.getByLabel("The password again"), "secret2");
  await expect(page.getByText("The two passwords aren't the same.")).toBeVisible();
  await expect(setUp).toBeDisabled();
  await typeIn(page.getByLabel("The password again"), "secret1");
  await setUp.click();
  await expect(page.getByText("stop here")).toBeVisible();
  expect(body).toEqual({
    source: "builtin",
    libraries: [
      { name: "Movies", kind: "movie", folders: ["/data/movies"] },
      { name: "Series", kind: "tv", folders: ["/data/tv"] },
    ],
    tmdb_api_key: "tmdbkey",
    username: "michael",
    password: "secret1",
  });
});

test("first setup, just playing: Playfish's own media folders", async ({ page }) => {
  await serve(page);
  await page.route("**/api/status", (route) =>
    route.fulfill({ json: { configured: false, source: null, has_accounts: false, tmdb_key_given: false, user: null, blofish_url: "http://blofish:7979", library_updated_at: null, library_error: null, needs_profile: false } }),
  );
  const tree: Record<string, string[]> = { "/": ["data", "etc"], "/data": ["movies", "music"], "/data/music": [] };
  await page.route((url) => url.pathname === "/api/folders", (route) => {
    const path = new URL(route.request().url()).searchParams.get("path") || "/";
    const parent = path === "/" ? null : path.slice(0, path.lastIndexOf("/")) || "/";
    return route.fulfill({ json: { path, parent, folders: tree[path] ?? [] } });
  });
  let body: unknown;
  await page.route("**/api/setup", (route) => ((body = route.request().postDataJSON()), route.fulfill({ status: 400, json: { error: "stop here" } })));
  await page.goto("/");
  // My media folders is the first choice.
  await page.getByRole("button", { name: "Continue" }).click();
  await expect(page.getByRole("heading", { name: "Your media folders" })).toBeVisible();
  await typeIn(page.getByLabel("Movies"), "/data/movies");
  // Music: chosen by going through the server's folders.
  const music = page.locator(".field", { has: page.getByLabel("Music") });
  await music.getByRole("button", { name: "Browse…" }).click();
  await music.getByRole("button", { name: "data/" }).click();
  await music.getByRole("button", { name: "music/" }).click();
  await expect(music.getByText("No folders in here.")).toBeVisible();
  await music.getByRole("button", { name: "Use this folder" }).click();
  await expect(page.getByLabel("Music")).toHaveValue("/data/music");
  await expect(page.getByLabel("TMDB API key (optional)")).toBeVisible();
  await typeIn(page.getByLabel("Your username"), "michael");
  await typeIn(page.getByLabel(/^A password/), "secret1");
  await typeIn(page.getByLabel("The password again"), "secret1");
  await page.getByRole("button", { name: "Set up" }).click();
  await expect(page.getByText("stop here")).toBeVisible();
  expect(body).toEqual({
    source: "local",
    libraries: [
      { name: "Movies", kind: "movie", folders: ["/data/movies"] },
      { name: "Music", kind: "music", folders: ["/data/music"] },
    ],
    username: "michael",
    password: "secret1",
  });
});

test("Admin → Libraries: Playfish's own libraries, their folders and scans", async ({ page }) => {
  await serve(page);
  let libs = [{ id: 1, name: "Movies", kind: "movie", folders: ["/data/movies"] }];
  const sent: [string, string, unknown][] = [];
  await page.route((url) => url.pathname.startsWith("/api/admin/source") || url.pathname.startsWith("/api/admin/media-libraries") || url.pathname === "/api/admin/scan", async (route) => {
    const req = route.request();
    const path = new URL(req.url()).pathname;
    if (req.method() !== "GET") sent.push([req.method(), path, req.postData() ? req.postDataJSON() : null]);
    if (path === "/api/admin/source")
      return route.fulfill({
        json: { kind: "local", blofish_url: null, tmdb: { key_set: false, key_given: false, region: "US" }, scanning: false, last_scan: { at: new Date().toISOString(), report: { added: 3, updated: 0, removed: 0, matched: 0, problems: [] } } },
      });
    if (path === "/api/admin/scan") return route.fulfill({ status: 202 });
    if (req.method() === "POST") libs = [...libs, { id: 2, ...req.postDataJSON() }];
    return route.fulfill({ json: libs });
  });
  await page.goto("/admin/libraries");
  await expect(page.getByText("/data/movies")).toBeVisible();
  await expect(page.getByText(/3 added, 0 updated, 0 removed/)).toBeVisible();
  await expect(page.getByText(/Without a TMDB key/)).toBeVisible();
  await page.getByRole("button", { name: "Add library" }).click();
  const dialog = page.getByRole("dialog");
  await typeIn(dialog.getByLabel("Name"), "Kids");
  await dialog.getByText("Series", { exact: true }).click();
  await typeIn(dialog.getByLabel("Folder", { exact: true }), "/data/kids");
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(dialog).toHaveCount(0);
  await expect(page.getByText("/data/kids")).toBeVisible();
  await page.getByRole("button", { name: "Scan now" }).click();
  await expect.poll(() => sent.length).toBe(2);
  expect(sent).toEqual([
    ["POST", "/api/admin/media-libraries", { name: "Kids", kind: "tv", folders: ["/data/kids"] }],
    ["POST", "/api/admin/scan", null],
  ]);
});

test("a text box: Left at the start of it moves on, not out to somewhere odd", async ({ page }) => {
  await serve(page);
  await page.goto("/library/movies");
  const search = page.locator(".content input").first();
  await search.waitFor();
  await search.focus();
  // Landing on it doesn't make it a place to type (no keyboard on the TV); OK does.
  expect(await search.evaluate((el: HTMLInputElement) => el.readOnly)).toBe(true);
  await page.keyboard.press("Enter");
  expect(await search.evaluate((el: HTMLInputElement) => el.readOnly)).toBe(false);
  await page.keyboard.type("ab");
  await expect(search).toHaveValue("ab");
  await page.keyboard.press("ArrowLeft");
  await page.keyboard.press("ArrowLeft");
  expect((await focused(page)).name, "Left moves the cursor while there's text before it").toMatch(/^input/);
  await page.keyboard.press("ArrowLeft");
  expect(await focused(page)).toMatchObject({ logo: false });
});

test("Continue watching: Right goes card to card (not via each card's ⋯)", async ({ page }) => {
  await serve(page, { watching: true });
  await page.goto("/");
  await page.locator(".pf-wide").first().waitFor();
  await startOnPage(page);
  const seen = await walk(page, "ArrowRight", 3);
  expect(seen.slice(0, 3).map((n) => n.replace(/^a:/, "").slice(0, 7))).toEqual(["Movie 1", "Movie 2", "Movie 3"]);
});

test("OK on a card: a press opens it, holding it opens the card's menu", async ({ page }) => {
  await serve(page, { watching: true });
  await page.goto("/");
  await page.locator(".pf-wide").first().waitFor();
  await startOnPage(page);
  await page.keyboard.down("Enter");
  await page.waitForTimeout(800);
  await page.keyboard.up("Enter");
  await expect(page.locator(".pf-pop-menu")).toBeVisible();
  expect((await focused(page)).name).toContain("Remove from Continue watching");
  expect(new URL(page.url()).pathname).toBe("/");
  // Back closes it, and the focus is back on the card.
  expect(await page.evaluate(() => (window as unknown as { playfishBack: () => boolean }).playfishBack())).toBe(true);
  await expect(page.locator(".pf-pop-menu")).toHaveCount(0);
  await expect.poll(async () => (await focused(page)).name).toMatch(/^a:Movie 1/);
  // A short press plays it.
  await page.keyboard.press("ArrowLeft").catch(() => {});
  await page.locator(".pf-wide").first().focus();
  await page.keyboard.press("Enter");
  await expect.poll(() => new URL(page.url()).pathname).toBe("/play/movie/1");
});

test("holding OK on a card without a menu opens it once (the repeats don't press Play)", async ({ page }) => {
  await serve(page);
  await page.goto("/");
  await page.locator(".media-card").first().waitFor();
  await startOnPage(page);
  await page.keyboard.down("Enter");
  for (let i = 0; i < 5; i++) await page.keyboard.down("Enter"); // the remote's repeats
  await page.keyboard.up("Enter");
  await expect.poll(() => new URL(page.url()).pathname).toBe("/movie/8");
  await page.waitForTimeout(300);
  expect(new URL(page.url()).pathname).toBe("/movie/8");
});

test("choosing in the menu goes to that page and leaves the menu", async ({ page }) => {
  await serve(page);
  await page.goto("/");
  await page.locator(".media-card").first().waitFor();
  await startOnPage(page);
  await page.keyboard.press("ArrowLeft");
  await page.keyboard.press("ArrowDown"); // Movies
  expect((await focused(page)).name).toBe("a:Movies");
  await page.keyboard.press("Enter");
  await expect.poll(() => new URL(page.url()).pathname).toBe("/library/movies");
  await expect.poll(async () => (await focused(page)).inMenu).toBe(false);
  // Choosing the page already open: back where the focus was on it.
  const there = (await focused(page)).name;
  await page.keyboard.press("ArrowLeft");
  expect((await focused(page)).inMenu).toBe(true);
  await page.keyboard.press("Enter");
  await expect.poll(async () => (await focused(page)).name).toBe(there);
});

test("a library's sort list: OK opens it on its first choice, Back closes it and stays on the page", async ({ page }) => {
  await serve(page);
  await page.goto("/library/series");
  const sort = page.locator(".lv-trigger").nth(1);
  await sort.waitFor();
  await sort.focus();
  await page.keyboard.press("Enter");
  await expect(page.locator(".lv-menu")).toBeVisible();
  await expect.poll(() => page.evaluate(() => !!document.activeElement?.closest(".lv-menu"))).toBe(true);
  expect(await page.evaluate(() => (window as unknown as { playfishBack: () => boolean }).playfishBack())).toBe(true);
  await expect(page.locator(".lv-menu")).toHaveCount(0);
  expect(new URL(page.url()).pathname).toBe("/library/series");
  await expect.poll(() => page.evaluate(() => document.activeElement?.classList.contains("lv-trigger"))).toBe(true);
});

test("Back from a film's page: the focus is back on its card", async ({ page }) => {
  await serve(page);
  await page.goto("/");
  await page.locator(".media-card").first().waitFor();
  await startOnPage(page);
  await page.keyboard.press("ArrowRight");
  await page.keyboard.press("ArrowRight");
  const card = (await focused(page)).name;
  await page.keyboard.press("Enter");
  await expect.poll(() => new URL(page.url()).pathname).toMatch(/^\/movie\//);
  await page.getByText("About Movie").first().waitFor();
  await page.evaluate(() => (window as unknown as { playfishBack: () => boolean }).playfishBack());
  await expect.poll(() => new URL(page.url()).pathname).toBe("/");
  await expect.poll(async () => (await focused(page)).name).toBe(card);
});

test("a card's menu (hold OK) is whole on the screen", async ({ page }) => {
  await serve(page, { watching: true });
  await page.goto("/");
  await page.locator(".pf-wide").first().waitFor();
  await startOnPage(page);
  await page.keyboard.down("Enter");
  await page.waitForTimeout(600);
  await page.keyboard.up("Enter");
  const menu = page.locator(".pf-pop-menu");
  await expect(menu).toBeVisible();
  await page.waitForTimeout(300);
  const box = (await menu.boundingBox())!;
  const view = page.viewportSize()!;
  expect(box.y).toBeGreaterThanOrEqual(0);
  expect(box.y + box.height).toBeLessThanOrEqual(view.height);
  // Every choice can be seen: none cut off by the row, nor under the banner. (The banner lets
  // clicks through, which would hide it from elementFromPoint: here it counts.)
  await page.addStyleTag({ content: ".pf-banner { pointer-events: auto !important; }" });
  for (const item of await menu.locator(":scope > *").all()) {
    await expect(item).toBeInViewport({ ratio: 1 });
    const b = (await item.boundingBox())!;
    const top = await page.evaluate(([x, y]) => document.elementFromPoint(x, y)?.closest(".pf-pop-menu") !== null, [b.x + b.width / 2, b.y + b.height / 2]);
    expect(top, "nothing covers the choice").toBe(true);
  }
});

test("Animations (Preferences → This device): off at first, turned on and off, and remembered", async ({ page }) => {
  await serve(page);
  await page.goto("/preferences");
  await page.getByText("Animations").waitFor();
  const motion = () => page.evaluate(() => document.documentElement.classList.contains("motion"));
  expect(await motion()).toBe(false);
  await page.getByText("Animations").click();
  expect(await motion()).toBe(true);
  await page.reload();
  await page.getByText("Animations").waitFor();
  expect(await motion()).toBe(true);
  await page.getByText("Animations").click();
  expect(await motion()).toBe(false);
});

test("Back at Home opens the menu; Back in the menu leaves", async ({ page }) => {
  await serve(page);
  await page.goto("/");
  await page.locator(".media-card").first().waitFor();
  await startOnPage(page);
  const back = () => page.evaluate(() => (window as unknown as { playfishBack: () => boolean }).playfishBack());
  expect(await back()).toBe(true);
  expect(await focused(page)).toMatchObject({ inMenu: true, name: expect.stringContaining("Home") });
  expect(await back()).toBe(false);
});

test("Home's banner always shows the focused card's backdrop, or none (never the last card's)", async ({ page }) => {
  // Series 8 is added last (first in the row); 7 has a backdrop, 6 none, 5 one that isn't there.
  await serve(page, { backdrops: (id) => (id === 6 ? null : id === 5 ? "/api/art/missing5.png" : `/api/art/s${id}.png`) });
  await page.goto("/");
  await startOnPage(page);
  const shown = () =>
    page.evaluate(() => {
      const title = document.querySelector(".pf-banner h1")?.textContent ?? "";
      const art = [...document.querySelectorAll<HTMLImageElement>(".pf-banner-art")].filter((i) => getComputedStyle(i).display !== "none" && i.classList.contains("in"));
      return { title, art: art.map((i) => new URL(i.src).pathname) };
    });
  const row = page.locator(".content .media-card[data-feature^='recent:s']");
  await row.first().focus();
  const expectBanner = async (title: string, art: string[]) => expect.poll(shown).toEqual({ title, art });
  await expectBanner("Series 8", ["/api/art/s8.png"]);
  await page.keyboard.press("ArrowRight");
  await expectBanner("Series 7", ["/api/art/s7.png"]);
  await page.keyboard.press("ArrowRight");
  await expectBanner("Series 6", []);
  await page.keyboard.press("ArrowLeft");
  await expectBanner("Series 7", ["/api/art/s7.png"]);
  await page.keyboard.press("ArrowLeft");
  await expectBanner("Series 8", ["/api/art/s8.png"]);
  // Back and forth between two cards whose backdrops it has just shown.
  await page.keyboard.press("ArrowRight");
  await expectBanner("Series 7", ["/api/art/s7.png"]);
  await page.keyboard.press("ArrowLeft");
  await expectBanner("Series 8", ["/api/art/s8.png"]);
  await page.keyboard.press("ArrowRight");
  await expectBanner("Series 7", ["/api/art/s7.png"]);
  await page.keyboard.press("ArrowRight");
  await page.keyboard.press("ArrowRight");
  await expectBanner("Series 5", []);
});

test("a long library: Down goes all the way to its last film, building only the cards near the screen", async ({ page }) => {
  await serve(page, { movies: 300 });
  await page.goto("/library/movies");
  await page.locator(".poster-grid .media-card").first().waitFor();
  await page.locator(".poster-grid .media-card").first().focus();
  const built = () => page.locator(".poster-grid .media-card").count();
  expect(await built()).toBeLessThan(120);
  let last = "";
  for (let i = 0; i < 120; i++) {
    await page.keyboard.press("ArrowDown");
    const now = (await focused(page)).name;
    if (now === last) break;
    last = now;
  }
  // (Sorted by title: the last row's first film, the bottom of the page.)
  expect(await page.evaluate(() => (document.activeElement as HTMLElement).closest(".poster-grid") !== null)).toBe(true);
  const href = await page.evaluate(() => document.activeElement?.getAttribute("href"));
  const lastRow = await page.evaluate(() => {
    const cards = [...document.querySelectorAll<HTMLElement>(".poster-grid .media-card")];
    // (Where each is laid out: the focused card is drawn a little larger, which moves its box.)
    const bottom = Math.max(...cards.map((c) => c.offsetTop));
    return cards.filter((c) => Math.abs(c.offsetTop - bottom) < 2).map((c) => c.getAttribute("href"));
  });
  expect(lastRow).toContain(href);
  expect(lastRow).toContain("/movie/300");
  // (Pressed faster than the page glides, it builds the rows in between until it catches up.)
  await expect.poll(built).toBeLessThan(120);
  // And Up all the way back to the first row.
  for (let i = 0; i < 120; i++) {
    await page.keyboard.press("ArrowUp");
    if (await page.evaluate(() => document.activeElement?.getAttribute("href") === "/movie/1")) break;
    if (!(await page.evaluate(() => !!document.activeElement?.closest(".poster-grid")))) break;
  }
  expect(await page.evaluate(() => document.activeElement?.getAttribute("href"))).toMatch(/^\/movie\/\d$/);
});

test("a long library: Back from a film far down it is back on that film's card", async ({ page }) => {
  await serve(page, { movies: 300 });
  await page.goto("/library/movies");
  await page.locator(".poster-grid .media-card").first().waitFor();
  await page.locator(".poster-grid .media-card").first().focus();
  for (let i = 0; i < 25; i++) await page.keyboard.press("ArrowDown");
  await page.keyboard.press("ArrowRight");
  const href = await page.evaluate(() => document.activeElement?.getAttribute("href"));
  expect(Number(href?.split("/").pop())).toBeGreaterThan(100);
  await page.keyboard.press("Enter");
  await expect.poll(() => new URL(page.url()).pathname).toBe(href);
  await page.evaluate(() => (window as unknown as { playfishBack: () => boolean }).playfishBack());
  await expect.poll(() => new URL(page.url()).pathname).toBe("/library/movies");
  await expect.poll(() => page.evaluate(() => document.activeElement?.getAttribute("href"))).toBe(href);
  // On the screen, not just focused somewhere off it.
  const r = await page.evaluate(() => (document.activeElement as HTMLElement).getBoundingClientRect().toJSON());
  expect(r.top).toBeGreaterThanOrEqual(0);
  expect(r.bottom).toBeLessThanOrEqual(540);
});

test("Home appears at once on the next start, from what it showed last time, while the server answers", async ({ page }) => {
  let slow = 0;
  await serve(page, { slow: () => slow });
  await page.goto("/");
  await page.locator(".pf-home .media-card").first().waitFor();
  await page.waitForTimeout(3500); // (kept a few seconds after it's fetched)
  slow = 4000;
  await page.reload();
  await page.locator(".pf-home .media-card").first().waitFor({ timeout: 2500 });
  await expect(page.locator(".pf-banner h1")).toHaveText("Movie 008");
});

test("forgetting (as signing out does) clears what was kept on this device", async ({ page }) => {
  await serve(page);
  await page.goto("/");
  await page.locator(".pf-home .media-card").first().waitFor();
  await page.waitForTimeout(3500);
  const kept = () => page.evaluate(() => new Promise<number>((res) => {
    const r = indexedDB.open("playfish", 1);
    r.onsuccess = () => { const c = r.result.transaction("kept").objectStore("kept").count(); c.onsuccess = () => res(c.result); };
  }));
  expect(await kept()).toBe(1);
  await page.route("**/api/auth/logout", (r) => r.fulfill({ status: 204 }));
  await page.evaluate(async () => (await import("/keep.ts")).forget());
  expect(await kept()).toBe(0);
});

test("a series' page on a TV: starts on Play, Down to the episodes, OK on a season shows its episodes", async ({ page }) => {
  await serve(page);
  await page.goto("/series/3");
  await page.locator(".pf-detail-tv .btn-primary").waitFor();
  await expect.poll(async () => (await focused(page)).name).toMatch(/Play S01E01/);
  // Down: past the buttons to the season tabs, then the episodes.
  for (let i = 0; i < 4 && !(await page.evaluate(() => document.activeElement?.classList.contains("pf-season-tab"))); i++) await page.keyboard.press("ArrowDown");
  expect(await page.evaluate(() => document.activeElement?.classList.contains("pf-season-tab"))).toBe(true);
  await page.keyboard.press("ArrowDown");
  expect(await page.evaluate(() => document.activeElement?.closest(".pf-tv-seasons .shelf") !== null)).toBe(true);
  await expect(page.locator(".pf-ep-about")).toContainText("Chapter 1.1");
  await page.keyboard.press("ArrowRight");
  await expect(page.locator(".pf-ep-about")).toContainText("Chapter 1.2");
  // Right goes along the episodes to the last, and stops.
  const along = await walk(page, "ArrowRight");
  expect(along[along.length - 1]).toContain("S01E06");
  // Up to the tabs, onto Season 2, OK: its episodes.
  await page.keyboard.press("ArrowUp");
  await page.locator(".pf-season-tab", { hasText: "Season 2" }).focus();
  await page.keyboard.press("Enter");
  await expect(page.locator(".pf-tv-seasons .shelf-head h2")).toContainText("Season 2");
  await expect(page.locator(".pf-tv-seasons .media-card").first()).toContainText("S02E01");
  await expect(page.locator(".pf-tv-seasons .media-card img").first()).toHaveAttribute("src", /still-2-1/);
});

test("an episode on a series' page: holding OK opens its menu, a press plays it", async ({ page }) => {
  await serve(page);
  await page.goto("/series/3");
  await page.locator(".pf-tv-seasons .media-card").first().waitFor();
  await page.locator(".pf-tv-seasons .media-card").first().focus();
  await page.keyboard.down("Enter");
  await page.waitForTimeout(600);
  await page.keyboard.up("Enter");
  await expect(page.locator(".pf-pop-menu")).toContainText("Mark watched");
  await page.keyboard.press("Escape");
  await expect(page.locator(".pf-pop-menu")).toHaveCount(0);
  await page.locator(".pf-tv-seasons .media-card").first().focus();
  await page.keyboard.press("Enter");
  await expect.poll(() => new URL(page.url()).pathname).toBe("/play/episode/101");
});

test("Home hands Continue watching to the TV app, for the TV's home screen", async ({ page }) => {
  await serve(page, { watching: true });
  await page.goto("/");
  await page.locator(".pf-wide").first().waitFor();
  const got = await page.waitForFunction(() => (window as unknown as { watchNextGot?: unknown[] }).watchNextGot).then((h) => h.jsonValue());
  expect(got).toHaveLength(3);
  expect(got[0]).toMatchObject({ id: "movie:1", kind: "movie", title: "Movie 1", path: "/play/movie/1", position: 600, duration: 6000, next: false });
});

test("searching (as voice search opens it): films and series by title, accents or not", async ({ page }) => {
  await serve(page);
  await page.goto("/search?q=movie%20003");
  await expect(page.locator(".poster-grid .media-card")).toHaveCount(1);
  await expect(page.locator(".poster-grid .media-card")).toHaveAttribute("href", "/movie/3");
  await page.goto("/search?q=S%C3%A9ries%202");
  await expect(page.locator(".poster-grid .media-card")).toHaveAttribute("href", "/series/2");
  await page.goto("/search?q=nothing-like-this");
  await expect(page.getByText("Nothing called")).toBeVisible();
});

test("About from Preferences with the remote: the versions, up to date, and Back closes it", async ({ page }) => {
  await serve(page);
  await page.goto("/preferences");
  const open = page.getByRole("button", { name: "About Playfish" });
  await open.focus();
  await page.keyboard.press("Enter");
  const about = page.getByRole("dialog", { name: "Playfish" });
  await expect(about).toBeVisible();
  await expect(about.getByText(`Version ${VERSION}`)).toBeVisible();
  await expect(about.getByText("Android TV app 0.3.0")).toBeVisible();
  await expect(about.getByRole("status")).toHaveText(/Up to date/);
  await expect(about.getByRole("button", { name: "Update" })).toHaveCount(0);
  await expect(about.getByRole("button", { name: "Close" })).toBeFocused();
  // The arrows stay inside it.
  for (const key of ["ArrowUp", "ArrowLeft", "ArrowDown", "ArrowRight"]) {
    await page.keyboard.press(key);
    expect(await page.evaluate(() => !!document.activeElement?.closest(".about"))).toBe(true);
  }
  await page.keyboard.press("Escape");
  await expect(about).toHaveCount(0);
  await expect(open).toBeFocused();
});

test("About in the TV app with a newer app on GitHub: UPDATE has the app install it", async ({ page }) => {
  // (Declined at start-up before: About still offers it.)
  await page.addInitScript(() => localStorage.setItem("fish.update.skipped", JSON.stringify(["tv:0.4.0"])));
  await serve(page, {
    releases: [
      { tag_name: "playfish-tv-0.3.0", assets: [{ name: "playfish-tv-0.3.0.apk" }] },
      { tag_name: "playfish-tv-0.5.0", body: "Not ready.", prerelease: true, assets: [{ name: "playfish-tv-0.5.0.apk" }] },
      { tag_name: "playfish-tv-0.4.0", body: "A new About screen.", assets: [{ name: "playfish-tv-0.4.0.apk" }] },
      { tag_name: "playfish-tv-0.4.1", body: "No APK yet.", assets: [] },
    ],
  });
  await page.goto("/preferences");
  await page.getByRole("button", { name: "About Playfish" }).click();
  const about = page.getByRole("dialog", { name: "Playfish" });
  await expect(about.getByRole("status")).toContainText("Playfish for Android TV 0.4.0 is available");
  await expect(about.getByRole("status")).toContainText("A new About screen.");
  const update = about.getByRole("button", { name: "Update" });
  await expect(update).toBeFocused();
  await page.keyboard.press("Enter");
  await expect.poll(() => page.evaluate(() => (window as unknown as { installed?: number }).installed)).toBe(1);
  await expect(about).toHaveCount(0);
});

test("the profile menu on a TV: OK on your name opens it in front of the menu, not cut off", async ({ page }) => {
  // (A TV whose system asks for light colours: the TV layout stays dark, its text light.)
  await page.emulateMedia({ colorScheme: "light" });
  await serve(page);
  await page.goto("/watchlist");
  const me = page.locator(".sidebar .pf-whoami");
  await me.focus();
  await page.keyboard.press("Enter");
  const about = page.getByRole("button", { name: "About Playfish" });
  await expect(about).toBeVisible();
  // What's on screen in the middle of each of its choices is that choice (nothing covers or clips it).
  // (Once the menu has slid open.) What's on screen at both ends of each of its choices is that
  // choice: nothing covers it, and the menu's edges don't cut it off.
  for (const item of await page.locator(".sidebar .pf-pop-menu > :is(button, a)").all()) {
    const shown = () =>
      item.evaluate((el) => {
        const r = el.getBoundingClientRect();
        return [r.left + 4, r.right - 4].every((x) => {
          const at = document.elementFromPoint(x, r.top + r.height / 2);
          return !!at && (at === el || el.contains(at));
        });
      });
    await expect.poll(shown, { message: (await item.textContent()) ?? "" }).toBe(true);
  }
  await expect(page.getByRole("button", { name: "Sign out" })).toHaveCSS("color", "rgb(226, 233, 238)");
  await expect(page.locator(".sidebar .pf-whoami strong, .sidebar .pf-whoami > span:last-child > :first-child").first()).not.toHaveCSS("color", "rgb(29, 40, 48)");
});

test("About from the profile menu, with a newer Playfish on the server: UPDATE reloads", async ({ page }) => {
  // (Declined at start-up before: About still offers it.)
  await page.addInitScript(() => localStorage.setItem("fish.update.skipped", JSON.stringify(["web:a-newer-build"])));
  await serve(page, { build: "a-newer-build" });
  await page.goto("/watchlist");
  await page.locator(".pf-whoami").first().click();
  await page.getByRole("button", { name: "About Playfish" }).click();
  const about = page.getByRole("dialog", { name: "Playfish" });
  await expect(about.getByRole("status")).toContainText("A newer build of Playfish is ready");
  await page.evaluate(() => ((window as unknown as { beforeReload: boolean }).beforeReload = true));
  await about.getByRole("button", { name: "Update" }).click();
  await expect.poll(() => page.evaluate(() => (window as unknown as { beforeReload?: boolean }).beforeReload ?? false)).toBe(false);
  await expect(page).toHaveURL(/\/watchlist$/);
});

test("At start-up, a newer TV app asks once; No thanks isn't asked again at start-up, About still offers it", async ({ page }) => {
  await serve(page, { releases: [{ tag_name: "playfish-tv-0.4.0", body: "A new About screen.", assets: [{ name: "playfish-tv-0.4.0.apk" }] }] });
  await page.goto("/");
  // Home loads as usual; the question comes once the look (in the background) has found it.
  await expect(page.locator(".pf-home-tv")).toBeVisible();
  const ask = page.getByRole("dialog", { name: "Playfish" });
  await expect(ask.getByRole("status")).toContainText("Playfish for Android TV 0.4.0 is available");
  await expect(ask.getByRole("button", { name: "Update" })).toBeFocused();
  await page.keyboard.press("ArrowRight");
  await expect(ask.getByRole("button", { name: "No thanks" })).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(ask).toHaveCount(0);
  expect(await page.evaluate(() => localStorage.getItem("fish.update.skipped"))).toBe('["tv:0.4.0"]');
  // Started again: not asked.
  await page.reload();
  await expect(page.locator(".pf-home-tv")).toBeVisible();
  await page.waitForTimeout(2500);
  await expect(page.locator(".about")).toHaveCount(0);
  // About still offers it.
  await page.evaluate(() => window.dispatchEvent(new Event("playfish-about")));
  await expect(page.getByRole("dialog", { name: "Playfish" }).getByRole("button", { name: "Update" })).toBeVisible();
});

test("At start-up, a newer TV app: Update has the app install it, and isn't asked again", async ({ page }) => {
  await serve(page, { releases: [{ tag_name: "playfish-tv-0.4.0", assets: [{ name: "playfish-tv-0.4.0.apk" }] }] });
  await page.goto("/preferences");
  const ask = page.getByRole("dialog", { name: "Playfish" });
  await expect(ask.getByRole("button", { name: "Update" })).toBeFocused();
  await page.keyboard.press("Enter");
  await expect.poll(() => page.evaluate(() => (window as unknown as { installed?: number }).installed)).toBe(1);
  await expect(ask).toHaveCount(0);
});

test("At start-up, a newer Playfish on the server asks too; Back declines it", async ({ page }) => {
  await serve(page, { build: "a-newer-build" });
  await page.goto("/watchlist");
  const ask = page.getByRole("dialog", { name: "Playfish" });
  await expect(ask.getByRole("status")).toContainText("A newer build of Playfish is ready");
  await page.keyboard.press("Escape");
  await expect(ask).toHaveCount(0);
  expect(await page.evaluate(() => localStorage.getItem("fish.update.skipped"))).toBe('["web:a-newer-build"]');
});

test("left on, it finds a deploy: when it's back on the screen, and every ten minutes", async ({ page }) => {
  await page.clock.install();
  await serve(page);
  let looks = 0;
  let build = "test-build";
  await page.route("**/api/about", (route) => (looks++, route.fulfill({ json: { name: "Playfish", version: VERSION, build } })));
  await page.goto("/watchlist");
  // The look at start-up: nothing newer.
  await page.clock.runFor(2000);
  await expect.poll(() => looks).toBe(1);
  const ask = page.getByRole("dialog", { name: "Playfish" });
  // Deployed; the app goes away and comes back a minute later: it asks.
  build = "deployed-later";
  await page.clock.runFor(61_000);
  await page.evaluate(() => document.dispatchEvent(new Event("visibilitychange")));
  await expect(ask.getByRole("status")).toContainText("A newer build of Playfish is ready");
  await ask.getByRole("button", { name: "No thanks" }).click();
  await expect(ask).toHaveCount(0);
  // Back again at once: not asked again (once a minute at most), and that build was declined.
  await page.evaluate(() => document.dispatchEvent(new Event("visibilitychange")));
  expect(looks).toBe(2);
  // Another deploy, and the app just stays on the screen: within ten minutes it asks.
  build = "deployed-again";
  await page.clock.runFor(10 * 60_000);
  await expect(ask.getByRole("status")).toContainText("A newer build of Playfish is ready");
});

test("At start-up with nothing newer: no question", async ({ page }) => {
  await serve(page, { releases: [{ tag_name: "playfish-tv-0.3.0", assets: [{ name: "playfish-tv-0.3.0.apk" }] }] });
  await page.goto("/");
  await expect(page.locator(".pf-home-tv")).toBeVisible();
  await page.waitForTimeout(2500);
  await expect(page.locator(".about")).toHaveCount(0);
});

// ---------------------------------------------------------------- Explore and Downloads (Blofish's)

const discovered = (id: number, title: string, more: Record<string, unknown> = {}) => ({
  media_type: "movie", tmdb_id: 500 + id, title, year: 2020 + id, overview: `About ${title}.`, poster_url: null, backdrop_url: null,
  vote_average: 7, library_id: null, available: false, monitored: false, request: null, ...more,
});
const blofishMe = { id: 7, username: "tester", role: "admin", created_at: "2026-01-01T00:00:00Z" };
const request = (id: number, title: string, status: string, more: Record<string, unknown> = {}) => ({
  id, user: { id: 7, username: "tester" }, media_type: "movie", tmdb_id: 500 + id, title, year: 2020 + id, poster_url: null, seasons: null, status,
  created_at: "2026-03-01T00:00:00Z", updated_at: "2026-03-01T00:00:00Z", library_id: null, mbid: null, albums: null,
  movie_id: null, series_id: null, artist_id: null, downloads: [], ...more,
});

test("Discover and Requests: in the menu with a Blofish, as each person's switches say", async ({ page }) => {
  // (On a TV the menu is a strip of icons until it opens: its entries by their links.)
  const menu = async () => {
    await page.locator(".sidebar a[href='/watchlist']").waitFor({ state: "attached" });
    return page.locator(".sidebar .nav-link").evaluateAll((els) => els.map((e) => e.textContent?.trim() ?? ""));
  };
  // An admin: both, always.
  await serve(page, { blofish: true });
  await page.goto("/");
  expect(await menu()).toEqual(expect.arrayContaining(["Discover", "Requests"]));

  // Playfish's own library: neither.
  await page.unrouteAll();
  await serve(page, {});
  await page.goto("/");
  expect(await menu()).not.toContain("Discover");
  expect(await menu()).not.toContain("Requests");

  // A user with only Requests on: Requests, and Discover's pages aren't there.
  await page.unrouteAll();
  const anna = { user_id: 2, username: "anna", role: "user" as const, account_id: 2, account_name: "anna", account_role: "user" as const, explore: false, downloads: true };
  await serve(page, { blofish: true, who: anna, blofishApi: { "GET /me": { ...blofishMe, id: 8, username: "anna", role: "user" }, "GET /requests/downloads": [] } });
  await page.goto("/");
  expect(await menu()).toContain("Requests");
  expect(await menu()).not.toContain("Discover");
  // (Discover's address takes them to their Requests.)
  await page.goto("/blofish/discover");
  await expect(page).toHaveURL(/\/blofish\/downloads$/);
});

test("Discover with the remote: Discover's titles, OK opens one, Play on one Playfish has", async ({ page }) => {
  await serve(page, {
    blofish: true,
    blofishApi: {
      "GET /me": blofishMe,
      "GET /discover/trending": { results: [discovered(1, "Arrival Day", { library_id: 3, available: true }), discovered(2, "Blue Harbour"), discovered(3, "Cold Light")], page: 1, total_pages: 1 },
      "GET /discover/movie/501": {
        ...discovered(1, "Arrival Day", { library_id: 3, available: true }),
        genres: ["Drama"], runtime: 110, seasons: [], tagline: null, status: "Released", certification: "PG", vote_count: 10, imdb_id: null, original_language: "English",
        production_countries: [], studios: [], networks: [], budget: null, revenue: null, release_dates: [], first_air_date: null, last_air_date: null,
        number_of_seasons: null, number_of_episodes: null, crew: [], cast: [], keywords: [], recommendations: [], similar: [], watch_providers: [], watch_link: null,
        tmdb_url: "https://www.themoviedb.org/movie/501", library: { id: 1, name: "Movies", current: true },
      },
    },
  });
  await page.goto("/");
  await expect(page.locator(".sidebar a[href='/blofish/discover']")).toHaveCount(1);
  await page.goto("/blofish/discover");
  await page.locator(".media-card-title", { hasText: "Blue Harbour" }).waitFor();
  // The remote reaches the titles.
  await page.locator(".media-card").first().focus();
  await page.keyboard.press("ArrowRight");
  expect((await focused(page)).name).toContain("Blue Harbour");
  await page.keyboard.press("ArrowLeft");
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/\/blofish\/discover\/movie\/501$/);
  // In Playfish's library: Play opens Playfish's own page for it; an admin also gets Blofish's.
  const play = page.getByRole("link", { name: "Play", exact: true });
  await expect(play).toHaveAttribute("href", "/movie/3");
  await expect(page.getByRole("link", { name: "Open in library" })).toHaveAttribute("href", "/blofish/movies/3");
});

/** What TMDB says about a film (GET /movies/{id}/tmdb): Discover's page for it. */
const tmdbDetail = (more: Record<string, unknown> = {}) => ({
  ...discovered(1, "Movie 001", { library_id: 1, available: true }),
  genres: ["Drama"], runtime: 110, seasons: [], tagline: null, status: "Released", certification: "PG", vote_count: 10, imdb_id: "tt1", original_language: "English",
  production_countries: [], studios: ["North Studio"], networks: [], budget: null, revenue: null, release_dates: [], first_air_date: null, last_air_date: null,
  number_of_seasons: null, number_of_episodes: null, keywords: [], watch_providers: [], watch_link: "https://example.com/watch",
  tmdb_url: "https://www.themoviedb.org/movie/501", library: null,
  crew: [{ job: "Director", names: ["Ada Lane"] }, { job: "Screenplay", names: ["Ben Ford", "Cy Moor"] }],
  cast: [{ name: "Dee Park", character: "Herself", profile_url: null }],
  recommendations: [discovered(2, "In The Library", { library_id: 4, available: true }), discovered(3, "Not Here Yet")],
  similar: [discovered(4, "Also Similar")],
  ...more,
});

test("a film's page: TMDB's crew, facts and cast; recommendations open Playfish's page, or Discover's for those who have it", async ({ page }) => {
  await serve(page, { blofish: true, api: { "GET /movies/1/tmdb": tmdbDetail() } });
  await page.goto("/movie/1");
  await page.locator(".pf-detail-tv .btn-primary").waitFor();
  await expect(page.locator(".pf-tmdb .dd-crew")).toContainText("Screenplay");
  await expect(page.locator(".pf-tmdb .dd-facts")).toContainText("North Studio");
  await expect(page.locator(".pf-tmdb .cast-card")).toContainText("Dee Park");
  // On a TV, nothing that leaves Playfish.
  await expect(page.locator(".pf-tmdb .dd-links")).toBeHidden();
  const rec = page.locator(".shelf", { has: page.getByRole("heading", { name: "Recommendations" }) }).locator(".media-card");
  await expect(rec).toHaveCount(2);
  await expect(rec.nth(0)).toHaveAttribute("href", "/movie/4");
  await expect(rec.nth(1)).toHaveAttribute("href", "/blofish/discover/movie/503");
  // The remote: Down from Play reaches the recommendations, then the similar titles.
  await expect.poll(async () => (await focused(page)).name).toMatch(/Play/);
  const down = await walk(page, "ArrowDown");
  expect(down.findIndex((n) => n.includes("In The Library"))).toBeGreaterThan(0);
  expect(down[down.length - 1]).toContain("Also Similar");
});

/** An audiobook from Blofish (GET /audiobooks): in the library with root folder 3. */
const audiobook = (id: number, title: string, author: [string, string], series: [string, string] | null = null) => ({
  id, author_id: author[0].length, key: `B${id}`, title, subtitle: "", series: series?.[0] ?? null, series_position: series?.[1] ?? null, release_date: "2020-01-01", year: 2020,
  cover_url: null, overview: `About ${title}.`, narrators: ["Nia Reed"], runtime_min: 120, monitored: true, status: "downloaded", file_path: `/data/Audiobooks/${title}`,
  file_size: 1, file_count: 2, quality: null, author_name: author[0], author_sort_name: author[1], root_folder_id: 3,
});
const books = [
  audiobook(1, "Zebra Tales", ["Ann Ames", "Ames, Ann"]),
  audiobook(2, "Alpha Start", ["Zed Zulu", "Zulu, Zed"], ["Saga", "2"]),
  audiobook(3, "Middle Way", ["Zed Zulu", "Zulu, Zed"], ["Saga", "1"]),
  audiobook(4, "Beta", ["Ann Ames", "Ames, Ann"], ["Other", "10"]),
];
const withAudiobooks = [library(1, "Movies", "movies", "movie"), library(2, "Series", "series", "tv"), library(3, "Audiobooks", "audiobooks", "audiobook")];

/** A WAV of silence, `seconds` long (8 kHz, 16-bit mono). */
function silence(seconds: number): Buffer {
  const data = 8000 * 2 * seconds;
  const b = Buffer.alloc(44 + data);
  b.write("RIFF", 0); b.writeUInt32LE(36 + data, 4); b.write("WAVEfmt ", 8); b.writeUInt32LE(16, 16); b.writeUInt16LE(1, 20); b.writeUInt16LE(1, 22);
  b.writeUInt32LE(8000, 24); b.writeUInt32LE(16000, 28); b.writeUInt16LE(2, 32); b.writeUInt16LE(16, 34); b.write("data", 36); b.writeUInt32LE(data, 40);
  return b;
}

test("Audiobooks: by author (each one's series in order), by title or by series; how much is left of each", async ({ page }) => {
  await serve(page, {
    api: {
      "GET /libraries": withAudiobooks, "GET /audiobooks": books,
      "GET /progress/all": [{ kind: "audiobook", item_id: 2, position: 3600, duration: 7200, watched: false, title: "Alpha Start", subtitle: "Zed Zulu", poster_url: null, series_id: null, updated_at: "2026-03-01T00:00:00Z" }],
    },
  });
  await page.goto("/library/audiobooks");
  const titles = page.locator(".media-card .media-card-title");
  await expect(titles).toHaveText(["Beta", "Zebra Tales", "Middle Way", "Alpha Start"]);
  await expect(page.locator(".media-card", { hasText: "Alpha Start" })).toContainText("1 h 0 min left");
  await expect(page.locator(".media-card", { hasText: "Middle Way" })).toContainText("Saga #1");
  const sortBy = async (label: string) => {
    await page.getByRole("button", { name: /^By / }).click();
    await page.locator(".lv-item", { hasText: label }).first().click();
  };
  await sortBy("Title");
  await expect(titles).toHaveText(["Alpha Start", "Beta", "Middle Way", "Zebra Tales"]);
  await sortBy("Series");
  await expect(titles).toHaveText(["Beta", "Middle Way", "Alpha Start", "Zebra Tales"]);
  // The menu: Audiobooks is Playfish's own page now.
  await expect(page.locator(".pf-libs a.nav-link", { hasText: "Audiobooks" })).toHaveAttribute("href", "/library/audiobooks");
});

test("Audiobooks: Group series shows each series as one card (remembered), which opens its books in order", async ({ page }) => {
  await serve(page, {
    api: {
      "GET /libraries": withAudiobooks, "GET /audiobooks": books,
      "GET /progress/all": [{ kind: "audiobook", item_id: 2, position: 3600, duration: 7200, watched: false, title: "Alpha Start", subtitle: "Zed Zulu", poster_url: null, series_id: null, updated_at: "2026-03-01T00:00:00Z" }],
    },
  });
  await page.goto("/library/audiobooks");
  const titles = page.locator(".poster-grid .media-card .media-card-title");
  const group = page.getByRole("checkbox", { name: "Group series" });
  await expect(group).not.toBeChecked();
  await group.check();
  // (A series of one book stays a book.)
  await expect(titles).toHaveText(["Beta", "Zebra Tales", "Saga"]);
  const saga = page.locator(".media-card", { hasText: "Saga" });
  await expect(saga).toContainText("Zed Zulu");
  await expect(saga).toContainText("2 books");
  await expect(saga.locator(".pf-count")).toHaveText("2");
  await page.reload();
  await expect(group).toBeChecked();
  await expect(titles).toHaveText(["Beta", "Zebra Tales", "Saga"]);
  await page.getByRole("button", { name: /^By / }).click();
  await page.locator(".lv-item", { hasText: "Title" }).first().click();
  await expect(titles).toHaveText(["Beta", "Saga", "Zebra Tales"]);
  await saga.click();
  await expect(page).toHaveURL(/\/audiobooks\/series\/Saga$/);
  await expect(titles).toHaveText(["Middle Way", "Alpha Start"]);
  await expect(page.getByRole("link", { name: "Continue: Alpha Start" })).toHaveAttribute("href", "/audiobook/2");
  await page.goBack();
  await group.uncheck();
  await expect(titles).toHaveCount(4);
});

test("an audiobook: Resume plays on from where they left off (in the right file), and the place is saved", async ({ page }) => {
  const detail = { ...books[1], parts: [{ title: "Part 1", duration: 10 }, { title: "Part 2", duration: 10 }], chapters: [{ title: "Part 1", start: 0 }, { title: "Part 2", start: 10 }], duration: 20 };
  await serve(page, {
    api: {
      "GET /libraries": withAudiobooks, "GET /audiobooks": books, "GET /audiobooks/2": detail,
      "GET /progress/audiobook/2": { kind: "audiobook", item_id: 2, position: 14, duration: 20, watched: false, title: "Alpha Start", subtitle: "Zed Zulu", poster_url: null, series_id: null, updated_at: "2026-03-01T00:00:00Z" },
    },
  });
  const saved: { position: number; paused: boolean }[] = [];
  await page.route((url) => url.pathname.startsWith("/api/stream/audiobook/") || url.pathname === "/api/progress/audiobook/2", (route) => {
    const req = route.request();
    if (req.method() === "PUT") {
      saved.push(req.postDataJSON());
      return route.fulfill({ json: { stopped: null } });
    }
    if (!req.url().includes("/stream/")) return route.fallback();
    return route.fulfill({ contentType: "audio/wav", body: silence(10) });
  });
  await page.goto("/audiobook/2");
  await expect(page.locator(".pf-book-where")).toContainText("Part 2");
  await page.getByRole("button", { name: /Resume/ }).click();
  // The second file, 4 seconds into it.
  const player = page.locator(".pf-book-bar audio");
  await expect(player).toHaveAttribute("src", "/api/stream/audiobook/2/1");
  await expect.poll(() => player.evaluate((a: HTMLAudioElement) => a.currentTime)).toBeGreaterThanOrEqual(4);
  await expect(page.locator(".pf-chapters li.playing")).toContainText("Part 2");
  await page.getByRole("button", { name: "Pause" }).click();
  await expect.poll(() => saved.at(-1)?.paused).toBe(true);
  expect(saved.at(-1)!.position).toBeGreaterThanOrEqual(14);
  // Back 30 seconds goes to the start of the book: the first file.
  await page.getByRole("button", { name: "Back 30 seconds" }).click();
  await expect(player).toHaveAttribute("src", "/api/stream/audiobook/2/0");
});

test("the menu leaves out libraries that have no folder yet", async ({ page }) => {
  const none = (l: ReturnType<typeof library>) => ({ ...l, root_folders: [] });
  await serve(page, {
    blofish: true,
    api: {
      "GET /libraries": [
        library(1, "Movies", "movies", "movie"), library(2, "Series", "series", "tv"), none(library(3, "Music", "music", "music")),
        { ...none(library(4, "Books", "books", "book")), is_default: true }, library(5, "Audiobooks", "audiobooks", "audiobook"),
      ],
    },
  });
  await page.goto("/");
  await expect(page.locator(".pf-libs a.nav-link")).toHaveText(["Movies", "Series", "Audiobooks"]);
});

test("a film's trailer plays above the rest of the page", async ({ page }) => {
  await serve(page, { blofish: true, api: { "GET /movies/1/tmdb": tmdbDetail(), "GET /trailer/movie/1": { local: "/trailer.mp4", youtube: null, name: null } } });
  await page.goto("/movie/1");
  await page.locator(".pf-tmdb .dd-crew").waitFor();
  await page.getByRole("button", { name: /Trailer/ }).click();
  const video = page.locator(".modal video.pf-trailer");
  await video.waitFor();
  // What's on screen at the middle of the trailer and at its bottom corners is the trailer's dialog, not the page below it.
  const box = (await video.boundingBox())!;
  // (All of it on the screen, its controls too.)
  expect(box.y + box.height).toBeLessThanOrEqual(page.viewportSize()!.height);
  for (const [x, y] of [[0.5, 0.5], [0.05, 0.95], [0.95, 0.95]]) {
    const inside = await page.evaluate(([px, py]) => !!document.elementFromPoint(px, py)?.closest(".modal"), [box.x + box.width * x, box.y + box.height * y]);
    expect(inside, `at ${x}, ${y}`).toBe(true);
  }
});

test("a film's page for someone without Discover: only the suggestions in the library", async ({ page }) => {
  await serve(page, { blofish: true, who: { role: "user", explore: false, downloads: false }, api: { "GET /movies/1/tmdb": tmdbDetail() } });
  await page.goto("/movie/1");
  await expect(page.locator(".pf-tmdb .dd-crew")).toContainText("Ada Lane");
  await expect(page.locator(".pf-tmdb .media-card")).toHaveCount(1);
  await expect(page.locator(".pf-tmdb .media-card")).toHaveAttribute("href", "/movie/4");
  await expect(page.getByRole("heading", { name: "Similar titles" })).toHaveCount(0);
});

test("a series' page: TMDB's crew, facts, cast and suggestions below its episodes; the remote gets there", async ({ page }) => {
  await serve(page, { blofish: true, api: { "GET /series/3/tmdb": tmdbDetail({ media_type: "tv", title: "Series 3", crew: [{ job: "Creator", names: ["Eve Hart"] }] }) } });
  await page.goto("/series/3");
  await page.locator(".pf-tv-seasons .media-card").first().waitFor();
  await expect(page.locator(".pf-tmdb .dd-crew")).toContainText("Eve Hart");
  await expect(page.locator(".pf-tmdb .cast-card")).toContainText("Dee Park");
  // Down from the episodes reaches the recommendations.
  await page.locator(".pf-tv-seasons .media-card").first().focus();
  const down = await walk(page, "ArrowDown");
  expect(down.some((n) => n.includes("In The Library"))).toBe(true);
});

test("Requests: each request's progress while it downloads, Play once it's ready", async ({ page }) => {
  await serve(page, {
    blofish: true,
    blofishApi: {
      "GET /me": blofishMe,
      "GET /requests/downloads": [
        request(1, "Arrival Day", "approved", {
          movie_id: 3,
          downloads: [{ media_title: "Arrival Day (2021)", status: "downloading", progress: 0.45, download_rate: 3_200_000, eta: 600, size: 1, quality: "1080p", error: null }],
        }),
        request(2, "Blue Harbour", "available", { movie_id: 4 }),
        request(3, "Cold Light", "pending"),
      ],
    },
  });
  await page.goto("/blofish/downloads");
  await page.locator(".pf-download").first().waitFor();
  await expect(page.getByText(/Downloading · 45\.0% · 3\.1 MB\/s · 10m 0s left/)).toBeVisible();
  await expect(page.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "45");
  await expect(page.getByText("Waiting for approval")).toBeVisible();
  await expect(page.getByText("Ready to play")).toBeVisible();
  await expect(page.getByRole("link", { name: "Play", exact: true })).toHaveAttribute("href", "/movie/4");
  // A title that's ready opens Playfish's own page for it; one on its way, Explore's.
  await expect(page.getByRole("link", { name: "Blue Harbour (2022)" })).toHaveAttribute("href", "/movie/4");
  await expect(page.getByRole("link", { name: "Arrival Day (2021)" })).toHaveAttribute("href", "/blofish/discover/movie/501");
  // The remote: Down goes from title to title; Right on a ready one reaches Play.
  await page.locator(".pf-download-title").first().focus();
  expect(await walk(page, "ArrowDown")).toEqual(["a:Arrival Day (2021)", "a:Blue Harbour (2022)", "a:Cold Light (2023)"]);
  await page.keyboard.press("ArrowUp");
  await page.keyboard.press("ArrowRight");
  expect((await focused(page)).name).toBe("a:Play");
});

test("downloading's admin pages: in the menu for admins, under Downloads (no Blofish in sight)", async ({ page }) => {
  const entries = ["Approvals", "Wanted", "Activity", "Indexers", "Download settings", "Services"];
  const menu = async () => {
    await page.locator(".sidebar a[href='/watchlist']").waitFor({ state: "attached" });
    return page.locator(".sidebar .nav-link").evaluateAll((els) => els.map((e) => e.textContent?.trim() ?? ""));
  };
  await serve(page, { blofish: true, blofishApi: { "GET /me": blofishMe, "GET /requests": [request(1, "Arrival Day", "pending")] } });
  await page.goto("/");
  expect(await menu()).toEqual(expect.arrayContaining(entries));
  await expect(page.locator(".sidebar .nav-title", { hasText: "Downloads" })).toHaveCount(1);
  await expect(page.locator(".sidebar")).not.toContainText("Blofish");
  // Approvals: Blofish's Requests page, with Approve on what's waiting.
  await page.goto("/blofish/requests");
  await expect(page.getByRole("button", { name: "Approve" })).toBeVisible();
  await expect(page.locator(".sidebar a.nav-link.active")).toHaveText("Approvals");

  // Not for users, nor without a Blofish.
  await page.unrouteAll();
  const anna = { user_id: 2, username: "anna", role: "user" as const, account_id: 2, account_name: "anna", account_role: "user" as const, explore: true, downloads: true };
  await serve(page, { blofish: true, who: anna });
  await page.goto("/");
  for (const e of entries) expect(await menu()).not.toContain(e);
  await page.unrouteAll();
  await serve(page, {});
  await page.goto("/");
  for (const e of entries) expect(await menu()).not.toContain(e);
});

test("Admin → Users: a library kept to some people is off for others, and switching it on makes them one", async ({ page }) => {
  await serve(page);
  const person = (user_id: number, username: string, role: string, blocked: number[]) => ({
    user_id, username, role, first_seen: "2026-01-01T00:00:00Z", last_seen: "2026-01-01T00:00:00Z", has_password: true, explore: false, downloads: false,
    access: { libraries: null, max_level: 4, allow_unrated: false, max_quality: "original" }, blocked,
  });
  const libraries: unknown[] = [];
  const access: unknown[] = [];
  // Series (2) is kept to sam: alex doesn't have it.
  await page.route((url) => url.pathname.startsWith("/api/admin/"), async (route) => {
    const req = route.request();
    const path = new URL(req.url()).pathname;
    if (path === "/api/admin/users") return route.fulfill({ json: [person(1, "tester", "admin", []), person(2, "alex", "user", [2]), person(3, "sam", "user", [])] });
    if (path === "/api/admin/libraries") return route.fulfill({ json: [{ library_id: 1, users: null, on_home: true }, { library_id: 2, users: [3], on_home: true }] });
    if (req.method() === "PUT" && path === "/api/admin/libraries/2") return (libraries.push(req.postDataJSON()), route.fulfill({ json: req.postDataJSON() }));
    if (req.method() === "PUT" && path === "/api/admin/users/2/access") return (access.push(req.postDataJSON()), route.fulfill({ json: req.postDataJSON() }));
    return route.fulfill({ status: 404 });
  });
  await page.goto("/admin/users");
  await page.getByRole("row", { name: /alex/ }).getByRole("button", { name: "Limits…" }).click();
  const dialog = page.getByRole("dialog");
  const series = dialog.getByRole("switch", { name: "Series" });
  // Off by default, and it can be switched on.
  await expect(series).not.toBeChecked();
  await expect(series).toBeEnabled();
  await expect(dialog.getByRole("switch", { name: "Movies" })).toBeChecked();
  await expect(dialog).toContainText("Series is kept to the people chosen");
  await dialog.getByText("Series", { exact: true }).click();
  await expect(series).toBeChecked();
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(dialog).toHaveCount(0);
  // alex is one of Series' people now, with sam; nothing else changed.
  expect(libraries).toEqual([{ library_id: 2, users: [3, 2], on_home: true }]);
  expect(access).toEqual([{ libraries: null, max_level: 4, allow_unrated: false, max_quality: "original" }]);
});

test("a library for admins who download: its buttons above the titles, Manage on a title, books in the menu", async ({ page }) => {
  const audiobooks = { ...library(9, "Audiobooks", "audiobooks", "audiobook"), icon: "headphones" };
  const ebooks = { ...library(10, "Books", "books", "book"), icon: "book" };
  await serve(page, { blofish: true, blofishApi: { "GET /system/status": { tasks: [] }, "GET /library/duplicates": [] } });
  await page.route((url) => url.pathname === "/api/libraries", (route) =>
    route.fulfill({ json: [library(1, "Movies", "movies", "movie"), library(2, "Series", "series", "tv"), audiobooks, ebooks] }),
  );
  await page.goto("/library/movies");
  const header = page.locator(".page-header");
  await expect(header.getByRole("button", { name: "Scan folders" })).toBeVisible();
  await expect(header.getByRole("button", { name: "Rename files" })).toBeVisible();
  await expect(header.getByRole("link", { name: "Add movie" })).toHaveAttribute("href", "/blofish/library/movies/add");
  // Books (Playfish doesn't read them): in the menu, to Blofish's page for them; audiobooks are Playfish's own.
  await expect(page.locator(".sidebar a[href='/blofish/library/books']")).toHaveCount(1);
  await expect(page.locator(".sidebar a[href='/library/audiobooks']")).toHaveCount(1);
  // A title: its page in Blofish.
  await page.goto("/movie/3");
  await expect(page.getByRole("link", { name: "Manage", exact: true })).toHaveAttribute("href", "/blofish/movies/3");

  // Not for users.
  await page.unrouteAll();
  const anna = { user_id: 2, username: "anna", role: "user" as const, account_id: 2, account_name: "anna", account_role: "user" as const, explore: true, downloads: true };
  await serve(page, { blofish: true, who: anna });
  await page.route((url) => url.pathname === "/api/libraries", (route) =>
    route.fulfill({ json: [library(1, "Movies", "movies", "movie"), library(2, "Series", "series", "tv"), audiobooks, ebooks] }),
  );
  await page.goto("/library/movies");
  await page.locator(".media-card").first().waitFor();
  await expect(page.getByRole("button", { name: "Scan folders" })).toHaveCount(0);
  await expect(page.locator(".sidebar a[href='/blofish/library/books']")).toHaveCount(0);
  await expect(page.locator(".sidebar a[href='/library/audiobooks']")).toHaveCount(1);
  await page.goto("/movie/3");
  await page.getByRole("link", { name: /Play/ }).first().waitFor();
  await expect(page.getByRole("link", { name: "Manage", exact: true })).toHaveCount(0);
});

test("Services: each of Blofish's helpers with how it's doing, and its controls", async ({ page }) => {
  const posted: string[] = [];
  await serve(page, {
    blofish: true,
    blofishApi: {
      "GET /me": blofishMe,
      "GET /system/status": { version: "0.3.0", torrent: { ok: true, message: "" }, plex: null, tmdb: { ok: true, message: "" }, tasks: [], hunter: { searches_last_hour: 0, last_run: null } },
      "GET /settings": {},
      "GET /system/image-cache": { files: 0, bytes: 0 },
      "GET /services": {
        version: "0.3.0",
        started_at: "2026-12-30T01:00:00Z",
        torrent: {
          result: { ok: true, message: "playfish-torrent 0.3.0 — 4 torrents" },
          stats: { torrents: 4, downloading: 1, seeding: 2, download_rate: 3_200_000, upload_rate: 100_000, downloaded_total: 0, uploaded_total: 0 },
          paused: 1,
          download_folder: "/data/torrents",
          free_space: 2_000_000_000_000,
        },
        shares: { available: true, error: null, shares: [{ name: "media", mounted: true, source: "nas:/media", error: null, total_bytes: 8e12, free_bytes: 2e12 }, { name: "backup", mounted: false, source: "nas:/backup", error: "no route to host", total_bytes: null, free_bytes: null }] },
        flaresolverr: { ok: false, message: "didn't answer within 8 seconds" },
        plex: { ok: true, message: "Connected to Plex 1.41" },
        tmdb: { ok: true, message: "OK" },
      },
    },
  });
  await page.route((url) => url.pathname.startsWith("/api/blofish/services/") || url.pathname === "/api/blofish/storage/check", async (route) => {
    posted.push(new URL(route.request().url()).pathname.replace("/api/blofish", ""));
    if (route.request().url().endsWith("/storage/check")) return route.fulfill({ json: { available: true, error: null, shares_dir: "/shares", shares: [] } });
    return route.fulfill({ json: { count: 1 } });
  });
  await page.goto("/blofish/system");
  const card = (name: string) => page.getByRole("region", { name });
  await expect(page.getByRole("heading", { name: "Services" })).toBeVisible();
  await expect(card("Torrent client")).toContainText("4 torrents: 1 downloading, 2 seeding, 1 paused");
  await expect(card("Torrent client")).toContainText("free in /data/torrents");
  await expect(card("Network shares")).toContainText("Not all mounted");
  await expect(card("Network shares")).toContainText("backup · not mounted: no route to host");
  await expect(card("FlareSolverr")).toContainText("didn't answer within 8 seconds");
  // The controls.
  await card("Torrent client").getByRole("button", { name: "Pause all" }).click();
  await card("Torrent client").getByRole("button", { name: "Resume all" }).click();
  await card("Network shares").getByRole("button", { name: "Check and remount" }).click();
  await card("Plex").getByRole("button", { name: "Refresh libraries" }).click();
  await expect.poll(() => posted).toEqual(["/services/torrents/pause-all", "/services/torrents/resume-all", "/storage/check", "/services/plex/refresh"]);
});

// ---------------------------------------------------------------- the player

/** Playing Movie 1 converted (each POST /playback makes a stream there): the starts asked for. */
async function converted(page: Page, playlist: (route: import("@playwright/test").Route) => Promise<void> | void) {
  const starts: number[] = [];
  await page.route((url) => url.pathname === "/api/playback/movie/1", (route) => {
    const start = Number(route.request().postDataJSON().start ?? 0);
    starts.push(start);
    const session = `s${starts.length}`;
    return route.fulfill({
      json: { mode: "hls", url: `/api/hls/${session}/index.m3u8`, session, start, duration: 6000, summary: "Converting video MPEG-4 → H.264", video: "convert", audio: "convert" },
    });
  });
  await page.route((url) => url.pathname.startsWith("/api/hls/"), (route) => (route.request().method() === "DELETE" ? route.fulfill({ status: 204 }) : playlist(route)));
  return starts;
}

test("holding → past what's converted asks for one new stream where the presses stop, not one a press", async ({ page }) => {
  await serve(page);
  // (The stream never comes: nothing is converted yet, so every jump is past it.)
  const starts = await converted(page, () => new Promise(() => {}));
  await page.goto("/play/movie/1");
  await page.locator(".pf-video").waitFor();
  // (The development build starts the player twice: count what comes after.)
  await page.waitForTimeout(500);
  const before = starts.length;
  for (let i = 0; i < 10; i++) {
    await page.keyboard.press("ArrowRight");
    await page.waitForTimeout(100);
  }
  await page.waitForTimeout(1500);
  expect(starts.slice(before)).toEqual([starts[0] + 100]);
});

test("a stream that's gone (stopped while the TV slept) starts again where it was, once; then it says so", async ({ page }) => {
  test.setTimeout(60_000);
  await serve(page);
  // (Gone after a second: the start has settled by then.)
  const starts = await converted(page, async (route) => {
    await new Promise((r) => setTimeout(r, 1000));
    await route.fulfill({ status: 404, body: "gone" });
  });
  await page.goto("/play/movie/1");
  await page.locator(".pf-video").waitFor();
  // (The development build starts the player twice: count what comes after.)
  await page.waitForTimeout(500);
  const before = starts.length;
  await expect.poll(() => starts.length, { timeout: 30_000 }).toBe(before + 1);
  expect(starts[before]).toBe(starts[0]);
  await expect(page.getByText(/Playback failed \(manifestLoadError\)/)).toBeVisible({ timeout: 30_000 });
  expect(starts).toHaveLength(before + 1);
});

test("a decode error (the TV's decoder giving up after jumps): plays on where it was, twice; then converts it; then says so", async ({ page }) => {
  await serve(page);
  // The browser's decode errors, made up: the video says error 3 when told to.
  await page.addInitScript(() => {
    Object.defineProperty(HTMLMediaElement.prototype, "error", { get: () => (window as unknown as { fakeError?: unknown }).fakeError ?? null });
  });
  const asked: { start: number; converting: boolean }[] = [];
  let loads = 0;
  await page.route((url) => url.pathname === "/api/playback/movie/1", (route) => {
    const body = route.request().postDataJSON();
    const converting = body.caps?.h264 === false;
    asked.push({ start: Number(body.start ?? 0), converting });
    return route.fulfill({
      json: converting
        ? { mode: "hls", url: "/api/hls/c1/index.m3u8", session: "c1", start: Number(body.start ?? 0), duration: 6000, summary: "Converting", video: "convert", audio: "convert" }
        : { mode: "direct", url: "/api/stream/movie/1", session: null, start: 0, duration: 6000, summary: "", video: "copy", audio: "copy" },
    });
  });
  // (The file and the stream never come: nothing plays, nothing fails by itself.)
  await page.route((url) => url.pathname === "/api/stream/movie/1", () => void loads++);
  await page.route((url) => url.pathname.startsWith("/api/hls/"), (route) => (route.request().method() === "DELETE" ? route.fulfill({ status: 204 }) : new Promise(() => {})));
  await page.goto("/play/movie/1");
  await page.locator(".pf-video").waitFor();
  await page.waitForTimeout(500);
  const fail = () =>
    page.evaluate(() => {
      (window as unknown as { fakeError: unknown }).fakeError = { code: 3, message: "PIPELINE_ERROR_DECODE: video decode error!" };
      document.querySelector("video")!.dispatchEvent(new Event("error"));
      (window as unknown as { fakeError: unknown }).fakeError = null;
    });
  // Twice: the file again, no message.
  for (let n = 1; n <= 2; n++) {
    const before = loads;
    await fail();
    await expect.poll(() => loads).toBeGreaterThan(before);
    await expect(page.getByText("This won't play")).toHaveCount(0);
    await page.waitForTimeout(1600);
  }
  // A third time: converted from where it was.
  const askedBefore = asked.length;
  await fail();
  await expect.poll(() => asked.slice(askedBefore).some((a) => a.converting)).toBe(true);
  await expect(page.getByText("This won't play")).toHaveCount(0);
  // And when the conversion fails too: it says so.
  await page.waitForTimeout(1600);
  await fail();
  await expect(page.getByText("This won't play")).toBeVisible();
  await expect(page.getByText("error 3")).toBeVisible();
});

/** Live TV: 30 channels, each with an hour-long programme from an hour back (channel 2: a film that began half an hour ago, 3 hours long). */
function liveTv() {
  const now = Math.floor(Date.now() / 1000);
  const origin = Math.floor(now / 1800) * 1800;
  const channels = Array.from({ length: 30 }, (_, i) => ({
    id: `pluto-${i + 1}`, source: "pluto", number: i + 1, name: `Channel ${i + 1}`, logo: null, category: i % 2 ? "News" : "Movies", summary: `About channel ${i + 1}.`,
  }));
  const guide = Object.fromEntries(
    channels.map((c, i) => {
      const hourly = (from: number, n: number) => Array.from({ length: n }, (_, k) => ({ start: from + k * 3600, end: from + (k + 1) * 3600, title: `Show ${i + 1}.${k}`, episode: null, summary: "", rating: null }));
      // (Channel 5: half-hour programmes, the next one starting at the next half hour.)
      const halves = Array.from({ length: 28 }, (_, k) => ({ start: origin + (k - 2) * 1800, end: origin + (k - 1) * 1800, title: `Half 5.${k - 2}`, episode: null, summary: "", rating: null }));
      // (Channel 6: programmes at odd times, 25, 45 and 100 minutes past the half hour now.)
      const odd = [[-1200, 1500], [1500, 2700], [2700, 6000], [6000, 9900]].map(([a, b], k) => ({ start: origin + a, end: origin + b, title: `Odd 6.${k}`, episode: null, summary: "", rating: null }));
      const programs =
        i === 1 ? [{ start: origin - 1800, end: origin + 9000, title: "Long Film", episode: null, summary: "A long one.", rating: "PG" }, ...hourly(origin + 9000, 12)] : i === 4 ? halves : i === 5 ? odd : hourly(origin - 3600, 15);
      return [c.id, programs];
    }),
  );
  return { channels, guide };
}

test("Live TV with the remote: starts on a channel, Up and Down go channel to channel, Right and Left move along the day, OK watches, Down changes channel, Back returns to it", async ({ page }) => {
  const { channels, guide } = liveTv();
  const status = {
    configured: true, source: "local", blofish_url: "", library_updated_at: null, library_error: null, needs_profile: false, live_tv: true,
    user: { ...user, explore: true, downloads: true },
  };
  await serve(page, { api: { "GET /status": status, "GET /livetv/channels": { channels, favourites: [] }, "GET /livetv/guide": guide } });
  await page.goto("/live");
  await expect(page.locator(".nav-link", { hasText: "Live TV" })).toHaveCount(1);
  // The first channel has the focus; the details say what's on it now.
  const row = () => page.evaluate(() => document.activeElement?.closest(".pf-guide-row")?.getAttribute("data-ch"));
  await expect.poll(row).toBe("pluto-1");
  expect(await page.evaluate(() => document.activeElement?.classList.contains("pf-chan"))).toBe(true);
  await expect(page.locator(".pf-live-details h2")).toHaveText("Show 1.1");
  // Right and Left go programme to programme on the channel (the focus stays on the channel), Now comes back on.
  await page.keyboard.press("ArrowRight");
  await expect(page.getByRole("button", { name: "Now", exact: true })).toBeEnabled();
  await expect(page.locator(".pf-live-details h2")).toHaveText("Show 1.2");
  expect(await row()).toBe("pluto-1");
  await page.keyboard.press("ArrowLeft");
  await expect(page.getByRole("button", { name: "Now", exact: true })).toBeDisabled();
  await expect(page.locator(".pf-live-details h2")).toHaveText("Show 1.1");
  expect(await page.evaluate(() => document.activeElement?.classList.contains("pf-chan"))).toBe(true);
  // Down and Up go channel to channel (a long film on channel 2 makes no difference).
  await page.keyboard.press("ArrowDown");
  await expect.poll(row).toBe("pluto-2");
  await expect(page.locator(".pf-live-details h2")).toHaveText("Long Film");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("ArrowDown");
  await expect.poll(row).toBe("pluto-4");
  await page.keyboard.press("ArrowUp");
  await page.keyboard.press("ArrowUp");
  await expect.poll(row).toBe("pluto-2");
  await page.keyboard.press("Enter");
  await page.waitForURL(/\/live\/pluto-2$/);
  await expect(page.locator(".pf-live-info")).toContainText("Long Film");
  // (An empty picture until the first frame: not Android's grey play button on white.)
  await expect(page.locator("video.pf-video")).toHaveAttribute("poster", /^data:image\//);
  // Down in the player: the next channel (in place of this one: Back goes to the guide).
  await page.keyboard.press("ArrowDown");
  await page.waitForURL(/\/live\/pluto-3$/);
  await expect(page.locator(".pf-live-info")).toContainText("Show 3.1");
  expect(await page.evaluate(() => (window as unknown as { playfishBack: () => boolean }).playfishBack())).toBe(true);
  await page.waitForURL(/\/live$/);
  await expect.poll(async () => page.evaluate(() => document.activeElement?.closest(".pf-guide-row")?.getAttribute("data-ch"))).toBe("pluto-3");
});

test("holding Down with animations on, on a slow TV: the page follows the focus down, never back to the top", async ({ page }) => {
  await serve(page, { movies: 300 });
  await page.addInitScript(() => localStorage.setItem("playfish.motion", "on"));
  await page.goto("/library/movies");
  await page.locator(".poster-grid .media-card").first().waitFor();
  await page.locator(".poster-grid .media-card").first().focus();
  // (A TV is slow: a glide is still going when the remote's next repeat starts another.)
  const cdp = await page.context().newCDPSession(page);
  await cdp.send("Emulation.setCPUThrottlingRate", { rate: 8 });
  // The remote's repeats, as fast as a held button sends them (not waiting for each to be handled).
  const back = await page.evaluate(
    () =>
      new Promise<number>((done) => {
        let worst = 0;
        let high = 0;
        const watch = () => {
          high = Math.max(high, window.scrollY);
          worst = Math.max(worst, high - window.scrollY);
        };
        window.addEventListener("scroll", watch);
        let n = 0;
        const t = setInterval(() => {
          (document.activeElement ?? document.body).dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true, cancelable: true, repeat: n > 0 }));
          if (++n > 60) {
            clearInterval(t);
            setTimeout(() => done(worst), 600);
          }
        }, 30);
      }),
  );
  // (A few pixels back as one glide hands over to the next is fine; the old bug threw it back 77 px and more, often to the top.)
  expect(back, "how far the page went back up at worst (px)").toBeLessThan(40);
  // The focused card is on the screen (once the last glide has ended).
  const height = page.viewportSize()!.height;
  await expect.poll(() => page.evaluate((h) => { const r = document.activeElement!.getBoundingClientRect(); return r.top >= 0 && r.bottom <= h; }, height)).toBe(true);
});

test("Live TV: moved to the categories before the guide is in, the focus stays there; Back from a channel changed while watching is on that channel", async ({ page }) => {
  const { channels, guide } = liveTv();
  const status = {
    configured: true, source: "local", blofish_url: "", library_updated_at: null, library_error: null, needs_profile: false, live_tv: true,
    user: { ...user, explore: true, downloads: true },
  };
  await serve(page, { api: { "GET /status": status, "GET /livetv/channels": { channels, favourites: [] } } });
  // (A slow guide: it comes in after the remote has been used.)
  await page.route((url) => url.pathname === "/api/livetv/guide", async (route) => {
    await new Promise((r) => setTimeout(r, 1500));
    await route.fulfill({ json: guide });
  });
  await page.goto("/live");
  await expect.poll(async () => page.evaluate(() => document.activeElement?.closest(".pf-guide-row")?.getAttribute("data-ch"))).toBe("pluto-1");
  await page.keyboard.press("ArrowUp");
  await page.keyboard.press("ArrowRight");
  const chip = (await focused(page)).name;
  expect(await page.evaluate(() => document.activeElement?.getAttribute("role"))).toBe("tab");
  await expect(page.locator(".pf-prog", { hasText: "Show 1.1" })).toBeVisible();
  await page.waitForTimeout(300);
  expect((await focused(page)).name).toBe(chip);
  await page.getByRole("tab", { name: "All channels" }).focus();
  // Back to the guide: All channels, down to channel 4's programme on now, OK, then two channels on.
  await page.keyboard.press("Enter");
  for (let i = 0; i < 4; i++) await page.keyboard.press("ArrowDown");
  await expect.poll(async () => page.evaluate(() => document.activeElement?.closest(".pf-guide-row")?.getAttribute("data-ch"))).toBe("pluto-4");
  await page.keyboard.press("Enter");
  await page.waitForURL(/\/live\/pluto-4$/);
  await expect(page.locator(".pf-live-info")).toContainText("Channel 4");
  // (Each channel's page is up before the next press: pressed while it's still coming, a key has
  // nothing to go to yet.)
  await page.keyboard.press("ArrowDown");
  await page.waitForURL(/\/live\/pluto-5$/);
  await expect(page.locator(".pf-live-info")).toContainText("Channel 5");
  await page.keyboard.press("ArrowDown");
  await page.waitForURL(/\/live\/pluto-6$/);
  await expect(page.locator(".pf-live-info")).toContainText("Channel 6");
  expect(await page.evaluate(() => (window as unknown as { playfishBack: () => boolean }).playfishBack())).toBe(true);
  await page.waitForURL(/\/live$/);
  await expect.poll(async () => page.evaluate(() => document.activeElement?.closest(".pf-guide-row")?.getAttribute("data-ch"))).toBe("pluto-6");
  // (And it stays there once the guide is in.)
  await page.waitForTimeout(1800);
  expect(await page.evaluate(() => document.activeElement?.closest(".pf-guide-row")?.getAttribute("data-ch"))).toBe("pluto-6");
  expect(await page.evaluate(() => document.activeElement?.classList.contains("pf-chan"))).toBe(true);
});

test("Live TV: back on a channel below the first screen, its row is scrolled to and keeps the focus (it isn't taken away once the guide is measured)", async ({ page }) => {
  const { channels, guide } = liveTv();
  const status = {
    configured: true, source: "local", blofish_url: "", library_updated_at: null, library_error: null, needs_profile: false, live_tv: true,
    user: { ...user, explore: true, downloads: true },
  };
  await serve(page, { api: { "GET /status": status, "GET /livetv/channels": { channels, favourites: [] }, "GET /livetv/guide": guide } });
  await page.addInitScript(() => sessionStorage.setItem("playfish.live.last", "pluto-12"));
  await page.goto("/live");
  const where = () =>
    page.evaluate(() => {
      const el = document.activeElement as HTMLElement | null;
      const row = el?.closest(".pf-guide-row");
      const body = document.querySelector(".pf-guide-body")?.getBoundingClientRect();
      const r = row?.getBoundingClientRect();
      return { ch: row?.getAttribute("data-ch") ?? null, chan: !!el?.classList.contains("pf-chan"), seen: !!r && !!body && r.top >= body.top - 1 && r.bottom <= body.bottom + 1 };
    });
  await expect.poll(where).toEqual({ ch: "pluto-12", chan: true, seen: true });
  await page.waitForTimeout(1000);
  expect(await where()).toEqual({ ch: "pluto-12", chan: true, seen: true });
  // And Down goes on from there.
  await page.keyboard.press("ArrowDown");
  await expect.poll(async () => (await where()).ch).toBe("pluto-13");
});

/** Live TV's server, with reminders and recordings kept as they're made (and what was asked, in `calls`). */
async function liveServer(page: Page, opts: { reminders?: Record<string, unknown>[]; recordings?: Record<string, unknown>[] } = {}) {
  const { channels, guide } = liveTv();
  const status = {
    configured: true, source: "local", blofish_url: "", library_updated_at: null, library_error: null, needs_profile: false, live_tv: true,
    user: { ...user, explore: true, downloads: true },
  };
  await serve(page, { api: { "GET /status": status, "GET /livetv/channels": { channels, favourites: [] }, "GET /livetv/guide": guide } });
  const kept = { reminders: [...(opts.reminders ?? [])], recordings: [...(opts.recordings ?? [])], calls: [] as string[] };
  await page.route((url) => /^\/api\/livetv\/(reminders|recordings)/.test(url.pathname), async (route) => {
    const req = route.request();
    const path = new URL(req.url()).pathname.replace(/^\/api\/livetv\//, "");
    const [what, id] = path.split("/") as ["reminders" | "recordings", string | undefined];
    kept.calls.push(`${req.method()} ${path}`);
    const list = kept[what];
    if (req.method() === "GET") return route.fulfill({ json: id ? list.find((x) => String(x.id) === id) : list });
    if (req.method() === "POST") {
      const b = req.postDataJSON();
      const made = { id: list.length + 1, channel_name: "Channel", status: "scheduled", size: null, error: null, ...b };
      list.push(made);
      return route.fulfill({ json: made });
    }
    if (req.method() === "DELETE") {
      kept[what] = list.filter((x) => String(x.id) !== id);
      return route.fulfill({ status: 204 });
    }
    return route.fulfill({ status: 404 });
  });
  return kept;
}

test("Live TV: OK on a programme to come opens its screen; Remind me and Record; the guide marks it", async ({ page }) => {
  const kept = await liveServer(page);
  await page.goto("/live");
  const row = () => page.evaluate(() => document.activeElement?.closest(".pf-guide-row")?.getAttribute("data-ch"));
  await expect.poll(row).toBe("pluto-1");
  // At now, OK watches the channel; on to the next programme, OK opens its screen.
  await expect(page.locator(".pf-live-details h2")).toHaveText("Show 1.1");
  await page.keyboard.press("ArrowRight");
  await expect(page.locator(".pf-live-details h2")).toHaveText("Show 1.2");
  await page.keyboard.press("Enter");
  const dialog = page.locator(".modal");
  await expect(dialog).toContainText("Show 1.2");
  await expect.poll(async () => (await focused(page)).name).toMatch(/Remind me/);
  await page.keyboard.press("Enter");
  await expect.poll(() => kept.calls).toContain("POST reminders");
  await expect(dialog.getByRole("button", { name: /Don't remind me/ })).toBeVisible();
  await expect(dialog).toContainText("You'll be reminded");
  // Record: the button beside it.
  await dialog.getByRole("button", { name: /Record/ }).focus();
  await page.keyboard.press("Enter");
  await expect.poll(() => kept.calls).toContain("POST recordings");
  await expect(dialog).toContainText("It will be recorded");
  expect(kept.recordings[0]).toMatchObject({ channel_id: "pluto-1", title: "Show 1.2" });
  // Closed (Back): the guide again, the programme marked, the focus on its channel.
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
  await expect(page.locator('[data-ch="pluto-1"] .pf-prog', { hasText: "Show 1.2" }).locator(".pf-mark")).toHaveCount(1);
  await expect.poll(row).toBe("pluto-1");
});

test("Live TV: a reminder pops up when its programme starts, anywhere; Watch goes to the channel and the reminder is done", async ({ page }) => {
  const now = Math.floor(Date.now() / 1000);
  const kept = await liveServer(page, { reminders: [{ id: 5, channel_id: "pluto-3", channel_name: "Channel 3", start: now - 5, end: now + 1800, title: "Show 3.1", episode: null }] });
  await page.goto("/");
  const dialog = page.locator(".modal");
  await expect(dialog).toContainText("Show 3.1");
  await expect.poll(async () => (await focused(page)).name).toMatch(/Watch/);
  // (The channel's stream is asked for: the player starts even when the channels weren't in yet.)
  const stream = page.waitForRequest((r) => r.url().includes("/api/livetv/play/pluto-3"));
  await page.keyboard.press("Enter");
  await page.waitForURL(/\/live\/pluto-3$/);
  await stream;
  await expect.poll(() => kept.calls).toContain("DELETE reminders/5");
  await expect(dialog).toHaveCount(0);
});

test("Recordings: to come and made; Play on a made one plays it in the player", async ({ page }) => {
  const now = Math.floor(Date.now() / 1000);
  const rec = (id: number, status: string, title: string, start: number) => ({ id, channel_id: "pluto-2", channel_name: "Channel 2", start, end: start + 3600, title, episode: null, summary: "", status, size: status === "done" ? 1_500_000_000 : null, error: null });
  await liveServer(page, { recordings: [rec(7, "done", "Long Film", now - 86_400), rec(8, "scheduled", "Show 2.4", now + 7200)] });
  await page.goto("/live/recordings");
  await expect(page.locator(".pf-rec").first()).toContainText("Show 2.4");
  await expect(page.locator(".pf-rec", { hasText: "Long Film" })).toContainText("Recorded");
  await page.locator(".pf-rec", { hasText: "Long Film" }).getByRole("button", { name: /Play/ }).click();
  await page.waitForURL(/\/play\/recording\/7$/);
});

test("Recordings: one being made into its file shows as finishing, with nothing to stop", async ({ page }) => {
  const now = Math.floor(Date.now() / 1000);
  const rec = { id: 9, channel_id: "pluto-2", channel_name: "Channel 2", start: now - 1900, end: now - 100, title: "Just Ended", episode: null, summary: "", status: "finishing", size: null, error: null };
  await liveServer(page, { recordings: [rec] });
  await page.goto("/live/recordings");
  const row = page.locator(".pf-rec", { hasText: "Just Ended" });
  await expect(row).toContainText("Finishing");
  await expect(row.getByRole("button", { name: /Stop/ })).toHaveCount(0);
  await expect(row.getByRole("button", { name: /Play/ })).toHaveCount(0);
});

test("Live TV: one press of Right reaches the programme at the next half hour (not the hour after)", async ({ page }) => {
  await liveServer(page);
  await page.goto("/live");
  const row = () => page.evaluate(() => document.activeElement?.closest(".pf-guide-row")?.getAttribute("data-ch"));
  await expect.poll(row).toBe("pluto-1");
  for (let i = 0; i < 4; i++) await page.keyboard.press("ArrowDown");
  await expect.poll(row).toBe("pluto-5");
  await expect(page.locator(".pf-live-details h2")).toHaveText("Half 5.0");
  await page.keyboard.press("ArrowRight");
  await expect(page.locator(".pf-live-details h2")).toHaveText("Half 5.1");
  await page.keyboard.press("Enter");
  await expect(page.locator(".modal")).toContainText("Half 5.1");
});

test("Live TV: Right and Left go programme to programme on a channel, whenever they start; Down keeps to the time", async ({ page }) => {
  await liveServer(page);
  await page.goto("/live");
  const row = () => page.evaluate(() => document.activeElement?.closest(".pf-guide-row")?.getAttribute("data-ch"));
  await expect.poll(row).toBe("pluto-1");
  for (let i = 0; i < 5; i++) await page.keyboard.press("ArrowDown");
  await expect.poll(row).toBe("pluto-6");
  const shown = page.locator(".pf-live-details h2");
  // (What's on now, then each programme after it, at their own times.)
  await expect(shown).toHaveText(/^Odd 6\./);
  const onNow = await shown.textContent();
  await page.keyboard.press("ArrowRight");
  const second = await shown.textContent();
  expect(second).not.toBe(onNow);
  await page.keyboard.press("ArrowRight");
  const third = await shown.textContent();
  expect(third).not.toBe(second);
  // Down keeps to the time: what's on channel 7 then.
  await page.keyboard.press("ArrowDown");
  await expect.poll(row).toBe("pluto-7");
  await page.keyboard.press("ArrowUp");
  await expect(shown).toHaveText(third!);
  // Left: back one programme, then to now (Now off again), then the channel's star.
  await page.keyboard.press("ArrowLeft");
  await expect(shown).toHaveText(second!);
  await page.keyboard.press("ArrowLeft");
  await expect(shown).toHaveText(onNow!);
  await expect(page.getByRole("button", { name: "Now", exact: true })).toBeDisabled();
  await page.keyboard.press("ArrowLeft");
  await expect.poll(async () => page.evaluate(() => document.activeElement?.classList.contains("pf-fav"))).toBe(true);
});

test("Live TV: going down the channels scrolls only the guide's rows; the page and its heading stay put", async ({ page }) => {
  await liveServer(page);
  await page.goto("/live");
  await expect.poll(async () => page.evaluate(() => document.activeElement?.closest(".pf-guide-row")?.getAttribute("data-ch"))).toBe("pluto-1");
  for (let i = 0; i < 25; i++) {
    await page.keyboard.press("ArrowDown");
    const s = await page.evaluate(() => {
      return { y: window.scrollY, h1: document.querySelector(".pf-live-head h1")!.getBoundingClientRect().top };
    });
    expect(s.y, `page scrolled after ${i + 1} presses`).toBe(0);
    expect(s.h1).toBeGreaterThanOrEqual(0);
    await expect.poll(async () => page.evaluate(() => { const b = document.querySelector(".pf-guide-body")!.getBoundingClientRect(); const r = document.activeElement!.closest(".pf-guide-row")!.getBoundingClientRect(); return r.top >= b.top - 1 && r.bottom <= b.bottom + 1; })).toBe(true);
  }
  expect(await page.evaluate(() => document.activeElement?.closest(".pf-guide-row")?.getAttribute("data-ch"))).toBe("pluto-26");
});

test("Live TV with a thousand channels: only the rows near the screen are ever built (not all of them for a moment)", async ({ page }) => {
  const { channels, guide } = liveTv();
  const many = Array.from({ length: 1000 }, (_, i) => ({ ...channels[i % channels.length], id: `pluto-x${i}`, name: `Channel X${i}`, number: 100 + i }));
  const status = {
    configured: true, source: "local", blofish_url: "", library_updated_at: null, library_error: null, needs_profile: false, live_tv: true,
    user: { ...user, explore: true, downloads: true },
  };
  await serve(page, { api: { "GET /status": status, "GET /livetv/channels": { channels: many, favourites: [] }, "GET /livetv/guide": guide } });
  // The most rows there have ever been at once, watched from the start.
  await page.addInitScript(() => {
    const w = window as unknown as { mostRows: number };
    w.mostRows = 0;
    new MutationObserver(() => (w.mostRows = Math.max(w.mostRows, document.querySelectorAll(".pf-guide-row").length))).observe(document, { childList: true, subtree: true });
  });
  await page.goto("/live");
  await expect.poll(async () => page.evaluate(() => document.activeElement?.classList.contains("pf-chan"))).toBe(true);
  expect(await page.evaluate(() => (window as unknown as { mostRows: number }).mostRows)).toBeLessThan(40);
});

test("Live TV: the services' toggles hide and show their channels, remembered on this device", async ({ page }) => {
  const { channels, guide } = liveTv();
  const mixed = channels.slice(0, 9).map((c, i) => ({ ...c, source: (["pluto", "plex", "tubi"] as const)[i % 3], id: `${["pluto", "plex", "tubi"][i % 3]}-${i + 1}`, name: `Ch ${i + 1}` }));
  const status = {
    configured: true, source: "local", blofish_url: "", library_updated_at: null, library_error: null, needs_profile: false, live_tv: true,
    user: { ...user, explore: true, downloads: true },
  };
  await serve(page, { api: { "GET /status": status, "GET /livetv/channels": { channels: mixed, favourites: [] }, "GET /livetv/guide": guide } });
  // (The services' icons, through the image cache: a picture.)
  await page.route((url) => url.pathname === "/api/img", (route) => route.fulfill({ contentType: "image/png", body: PNG }));
  await page.goto("/live");
  await expect(page.locator(".pf-svc img")).toHaveCount(3);
  const rows = () => page.locator(".pf-guide-row").evaluateAll((r) => r.map((x) => x.getAttribute("data-ch")!.split("-")[0]));
  await expect.poll(async () => [...new Set(await rows())].sort()).toEqual(["plex", "pluto", "tubi"]);
  // (Icons alone: named for screen readers and in their tooltips, no text on them.)
  await expect(page.locator(".pf-svc")).toHaveText(["", "", ""]);
  expect(await page.locator(".pf-svc").evaluateAll((b) => b.map((x) => x.getAttribute("aria-label")))).toEqual(["Pluto TV", "Plex", "Tubi"]);
  // Each switch is its icon: the focus's box is round the icon itself.
  const boxes = await page.locator(".pf-svc").evaluateAll((b) => b.map((x) => { const a = x.getBoundingClientRect(); const i = x.firstElementChild!.getBoundingClientRect(); return [a.left - i.left, a.top - i.top, a.width - i.width, a.height - i.height].every((d) => Math.abs(d) < 1); }));
  expect(boxes).toEqual([true, true, true]);
  // They stay put while the categories beside them scroll.
  const where = () => page.locator(".pf-svc").first().evaluate((x) => x.getBoundingClientRect().left);
  const before = await where();
  await page.locator(".pf-live-chips").evaluate((c) => (c.scrollLeft = c.scrollWidth));
  expect(await where()).toBe(before);
  // (No arrows beside Now: the guide moves along the day with the remote.)
  await expect(page.getByRole("button", { name: "◀" })).toHaveCount(0);
  await expect(page.getByRole("button", { name: "▶" })).toHaveCount(0);
  await page.getByRole("button", { name: "Tubi", exact: true }).click();
  await expect.poll(async () => [...new Set(await rows())].sort()).toEqual(["plex", "pluto"]);
  await expect(page.getByRole("button", { name: "Tubi", exact: true })).toHaveAttribute("aria-pressed", "false");
  await page.reload();
  await expect.poll(async () => [...new Set(await rows())].sort()).toEqual(["plex", "pluto"]);
  await page.getByRole("button", { name: "Tubi", exact: true }).click();
  await expect.poll(async () => [...new Set(await rows())].sort()).toEqual(["plex", "pluto", "tubi"]);
});
