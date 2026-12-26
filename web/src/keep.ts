// web/playfish/keep.ts
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Keeps the library and lists on this device so Home appears at once on start.

import type { QueryClient } from "@tanstack/react-query";

/**
 * The library and someone's lists, kept on this device between visits, so Home appears at once
 * when Playfish starts (from what it showed last time) and is brought up to date as it opens.
 *
 * Kept for each profile (each sees only what they may watch), in the browser's own database
 * (IndexedDB: the film list alone is most of a megabyte). Signing out clears it.
 */
const KEPT = new Set(["movies", "series", "artists", "libraries", "prefs", "progress", "watchlist", "ratings", "playlists"]);
const DB = "playfish";
const STORE = "kept";
/** Older than this, it's not shown (the library may have changed a lot). */
const MAX_AGE = 14 * 86400_000;

interface Kept {
  at: number;
  queries: { key: unknown[]; data: unknown; updatedAt: number }[];
}

function open(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const req = indexedDB.open(DB, 1);
    req.onupgradeneeded = () => req.result.createObjectStore(STORE);
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error);
  });
}

function run<T>(mode: IDBTransactionMode, f: (s: IDBObjectStore) => IDBRequest<T>): Promise<T> {
  return open().then(
    (db) =>
      new Promise<T>((resolve, reject) => {
        const req = f(db.transaction(STORE, mode).objectStore(STORE));
        req.onsuccess = () => resolve(req.result);
        req.onerror = () => reject(req.error);
      }),
  );
}

let saving = 0;
let unsubscribe: (() => void) | null = null;

/**
 * Puts back what was kept for `user` (as already out of date, so it's fetched afresh as pages
 * open), then keeps what's fetched from now on. Gives up waiting after `wait` ms.
 */
export async function bringBack(qc: QueryClient, user: number, wait = 600): Promise<void> {
  unsubscribe?.();
  const id = `u${user}`;
  const got = await Promise.race([run<Kept | undefined>("readonly", (s) => s.get(id)).catch(() => undefined), new Promise<undefined>((r) => setTimeout(r, wait))]);
  if (got && Date.now() - got.at < MAX_AGE) {
    for (const q of got.queries) if (qc.getQueryData(q.key) === undefined) qc.setQueryData(q.key, q.data, { updatedAt: q.updatedAt });
  }
  // From now on: a little after something new is fetched, keep the lot.
  unsubscribe = qc.getQueryCache().subscribe((e) => {
    if (e.type !== "updated" || e.action.type !== "success" || !KEPT.has(String(e.query.queryKey[0]))) return;
    window.clearTimeout(saving);
    saving = window.setTimeout(() => {
      const queries = qc
        .getQueryCache()
        .findAll({ predicate: (q) => KEPT.has(String(q.queryKey[0])) && q.state.status === "success" })
        .map((q) => ({ key: q.queryKey as unknown[], data: q.state.data, updatedAt: q.state.dataUpdatedAt }));
      void run("readwrite", (s) => s.put({ at: Date.now(), queries } satisfies Kept, id)).catch(() => undefined);
    }, 3000);
  });
}

/** Forgets everything kept on this device (signing out). */
export async function forget(): Promise<void> {
  unsubscribe?.();
  unsubscribe = null;
  window.clearTimeout(saving);
  await run("readwrite", (s) => s.clear()).catch(() => undefined);
}
