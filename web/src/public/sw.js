// web/playfish/public/sw.js
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Service worker: makes Playfish installable and shows an offline page.

// Playfish's service worker: makes Playfish installable as an app and shows a page of its own
// when the server can't be reached. It caches nothing else: the library, pictures and video
// always come from the server (and video needs its own range requests, which this never touches).
const CACHE = "playfish-shell-v1";
const SHELL = ["/offline.html", "/favicon.svg", "/icon-192.png"];

self.addEventListener("install", (e) => {
  e.waitUntil(caches.open(CACHE).then((c) => c.addAll(SHELL)).then(() => self.skipWaiting()));
});

self.addEventListener("activate", (e) => {
  e.waitUntil(
    caches
      .keys()
      .then((keys) => Promise.all(keys.filter((k) => k !== CACHE).map((k) => caches.delete(k))))
      .then(() => self.clients.claim()),
  );
});

self.addEventListener("fetch", (e) => {
  // Only page loads: everything else goes straight to the network as if this weren't here.
  if (e.request.mode !== "navigate") return;
  e.respondWith(fetch(e.request).catch(() => caches.match("/offline.html")));
});
