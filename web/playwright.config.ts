// web/playwright.config.ts
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Playwright settings for the browser tests of Playfish's web app.

import { defineConfig } from "@playwright/test";

// Browser tests for Playfish's web app (web/playfish). They run against Vite's dev server with the
// API answered by fixtures in the tests themselves, so no Playfish server is needed:
//   npx playwright test
export default defineConfig({
  testDir: "tests",
  fullyParallel: true,
  reporter: "list",
  use: {
    baseURL: "http://localhost:5174",
    // What the Android TV app looks like: its web view's size and the user agent it adds to.
    viewport: { width: 960, height: 540 },
    deviceScaleFactor: 2,
    colorScheme: "dark",
    userAgent: "Mozilla/5.0 (Linux; Android 14; SmartTV) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0 Safari/537.36 PlayfishTV/0.1.0",
  },
  webServer: {
    command: "npm run dev -- --strictPort",
    url: "http://localhost:5174",
    reuseExistingServer: true,
    // The page's build, for the About (a server with another one has a newer Playfish).
    env: { FISH_BUILD: "test-build" },
  },
});
