// web/vite.config.ts
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Vite build and dev-server settings for the Blofish web app.

import { defineConfig, type Plugin } from "vite";
import react from "@vitejs/plugin-react";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { readFileSync } from "node:fs";

// The version (Cargo.toml's) and the build (the deploy sets FISH_BUILD), for the About.
const cargo = readFileSync(new URL("../Cargo.toml", import.meta.url), "utf8");
const about = {
  "import.meta.env.FISH_VERSION": JSON.stringify(/^version\s*=\s*"([^"]+)"/m.exec(cargo)?.[1] ?? "0.0.0"),
  "import.meta.env.FISH_BUILD": JSON.stringify(process.env.FISH_BUILD || "dev"),
};

// `npm run dev:mock` (vite --mode mock) serves a fake backend from mock/api.mjs
// instead of proxying to the Rust server.
function mockApi(): Plugin {
  return {
    name: "blofish-mock-api",
    async configureServer(server) {
      const modPath = pathToFileURL(resolve(server.config.root, "mock/api.mjs")).href;
      const mod = (await import(/* @vite-ignore */ modPath)) as {
        handle: (req: unknown, res: unknown, next: () => void) => void;
      };
      server.middlewares.use((req, res, next) => mod.handle(req, res, next));
    },
  };
}

export default defineConfig(({ mode }) => ({
  plugins: [react(), ...(mode === "mock" ? [mockApi()] : [])],
  define: about,
  // @libfish/web is linked from the submodule (file:../libfish/web): kept at its node_modules path
  // so its imports of React and the rest find this app's copies.
  resolve: { preserveSymlinks: true },
  // It's source, not a built package: not pre-bundled, so a module of it is one module whether it's
  // imported by its package name or by a relative path from another of its files (Blofish's pages
  // share their API client, whose address the app sets).
  optimizeDeps: { exclude: ["@libfish/web"] },
  server: {
    port: 5173,
    fs: { allow: [".", "../libfish/web"] },
    proxy:
      mode === "mock"
        ? undefined
        : { "/api": { target: process.env.BLOFISH_API ?? "http://localhost:7979", changeOrigin: true } },
  },
  build: { outDir: "dist", emptyOutDir: true },
}));
