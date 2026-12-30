// web/vite.config.ts
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Vite build and dev-server settings for Playfish's web app.

import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import { readFileSync } from "node:fs";

// The version (Cargo.toml's) and the build (the deploy sets FISH_BUILD), for the About.
const cargo = readFileSync(new URL("../Cargo.toml", import.meta.url), "utf8");
const about = {
  "import.meta.env.FISH_VERSION": JSON.stringify(/^version\s*=\s*"([^"]+)"/m.exec(cargo)?.[1] ?? "0.0.0"),
  "import.meta.env.FISH_BUILD": JSON.stringify(process.env.FISH_BUILD || "dev"),
};

// Playfish's web app (web/playfish). It shares Blofish's styles, components and generated
// library types from web/src. `npm run dev:playfish` proxies /api to a Playfish server.
export default defineConfig({
  root: "src",
  plugins: [react()],
  define: about,
  server: {
    port: 5174,
    // The shared styles and components are in the libfish submodule (../libfish/web).
    fs: { allow: ["..", "../../libfish/web"] },
    // (Only /api/…: a plain "/api" prefix would also catch the app's own module /api.ts.)
    proxy: { "^/api/": { target: process.env.PLAYFISH_API ?? "http://localhost:7980", changeOrigin: true } },
  },
  // @libfish/web is linked from the submodule (file:../libfish/web): kept at its node_modules path
  // so its imports of React and the rest find this app's copies.
  resolve: { preserveSymlinks: true },
  // It's source, not a built package: not pre-bundled, so a module of it is one module whether it's
  // imported by its package name or by a relative path from another of its files (Blofish's pages
  // share their API client, whose address the app sets).
  optimizeDeps: { exclude: ["@libfish/web"] },
  build: { outDir: "../dist", emptyOutDir: true },
});
