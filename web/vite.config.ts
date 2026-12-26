// web/vite.playfish.config.ts
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Vite build and dev-server settings for Playfish's web app.

import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// Playfish's web app (web/playfish). It shares Blofish's styles, components and generated
// library types from web/src. `npm run dev:playfish` proxies /api to a Playfish server.
export default defineConfig({
  root: "playfish",
  plugins: [react()],
  server: {
    port: 5174,
    // The shared styles and components are in ../src.
    fs: { allow: [".."] },
    // (Only /api/…: a plain "/api" prefix would also catch the app's own module /api.ts.)
    proxy: { "^/api/": { target: process.env.PLAYFISH_API ?? "http://localhost:7980", changeOrigin: true } },
  },
  build: { outDir: "../dist-playfish", emptyOutDir: true },
});
