// web/playwright.config.ts
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Playwright settings for the browser tests of Blofish's web app (on its sample data).

import { defineConfig } from "@playwright/test";

// Blofish's own page (first setup, sign-in, the way to Playfish), against the dev server's sample
// data (npm run dev:mock), so no Blofish server is needed:  npm test
export default defineConfig({
  testDir: "tests",
  fullyParallel: false,
  workers: 1,
  reporter: "list",
  use: {
    baseURL: "http://localhost:5176",
    viewport: { width: 1280, height: 800 },
    colorScheme: "dark",
  },
  webServer: {
    command: "npm run dev:mock -- --port 5176 --strictPort",
    url: "http://localhost:5176",
    reuseExistingServer: true,
    // The page's build, shown under the page.
    env: { FISH_BUILD: "test-build" },
  },
});
