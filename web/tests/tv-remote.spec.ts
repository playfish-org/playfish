import { expect, test, type Page } from "@playwright/test";

/*
 * Playfish with a TV remote: the arrow keys, OK and Back, as the Android TV app sends them.
 *
 * The remote moves the focus by where things are on the screen (tv.ts), so a change to the layout
 * can quietly make something unreachable. These walk the pages with the keys and check that every
 * control can still be reached, in both layouts.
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

export async function serve(page: Page, opts: { layout?: "on" | "off"; watching?: boolean; backdrops?: (id: number) => string | null } = {}): Promise<Server> {
  const server: Server = {
    prefs: { audio_language: null, subtitle_language: null, subtitle_mode: "forced", subtitle_size: "medium", quality: "original", autoplay_next: true, home: null },
    saved: [],
  };
  if (opts.layout) await page.addInitScript((v) => localStorage.setItem("playfish.tv", v), opts.layout);
  // The Android TV app's bridge (Preferences then offers "Change Playfish's address…").
  await page.addInitScript(() => Object.assign(window, { PlayfishTV: { changeServer() {}, keepAwake() {} } }));
  const answers: Record<string, unknown> = {
    "GET /status": { configured: true, user, blofish_url: "http://blofish:7979", library_updated_at: null, library_error: null, needs_profile: false },
    "GET /libraries": [library(1, "Movies", "movies", "movie"), library(2, "Series", "series", "tv")],
    "GET /movies": Array.from({ length: 8 }, (_, i) => movie(i + 1, `Movie ${i + 1}`)),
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
  };
  // (Only Playfish's API: the dev server's own modules include paths like /src/api/types.ts.)
  await page.route((url) => url.pathname.startsWith("/api/"), async (route) => {
    const req = route.request();
    const path = new URL(req.url()).pathname.replace(/^\/api/, "");
    const key = `${req.method()} ${path}`;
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
    if (one) return route.fulfill({ json: movie(Number(one[1]), `Movie ${one[1]}`) });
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

for (const layout of ["on", "off"] as const) {
  test.describe(`TV layout ${layout}`, () => {
    test("Preferences: Down and Up reach every switch, and never leave the page", async ({ page }) => {
      await serve(page, { layout });
      await page.goto("/preferences");
      await page.getByText("TV layout").waitFor();
      await startOnPage(page);
      const switches = await controls(page, 'input[type="checkbox"]');
      expect(switches.length).toBe(3);

      // The end of the page, one press at a time: the switches, then the app's button.
      const down = await walk(page, "ArrowDown");
      expect(down.slice(-4)).toEqual([...switches, expect.stringContaining("Change Playfish's address")]);
      // And back up the same way.
      const up = await walk(page, "ArrowUp");
      expect(up.slice(1, 4)).toEqual([switches[2], switches[1], switches[0]]);
      expect((await focused(page)).inMenu, "Up stops at the top of the page, not in the menu").toBe(false);
    });

    test("Settings: Down reaches both switches and every GPU choice", async ({ page }) => {
      await serve(page, { layout });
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
}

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

test("Animations (Preferences → This device) turns motion off and on", async ({ page }) => {
  await serve(page);
  await page.goto("/preferences");
  await page.getByText("Animations").waitFor();
  const motion = () => page.evaluate(() => document.documentElement.classList.contains("motion"));
  expect(await motion()).toBe(true);
  await page.getByText("Animations").click();
  expect(await motion()).toBe(false);
  await page.reload();
  await page.getByText("Animations").waitFor();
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
  await serve(page, { layout: "on", backdrops: (id) => (id === 6 ? null : id === 5 ? "/api/art/missing5.png" : `/api/art/s${id}.png`) });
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
