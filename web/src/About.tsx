// web/src/About.tsx
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Playfish's About: its version, the Android TV app's, and updating either.

import { useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { AboutDialog, newerWebBuild, PAGE_BUILD, PAGE_VERSION, sawUpdate, statusOf, useLaunchUpdate, type AboutStatus, type UpdateOffer } from "@libfish/web/components/About";
import { PlayfishMark } from "./shared";
import { bridge } from "./tv";

/** Where the Android TV app's releases are (as the app's own Updater.kt looks). */
const REPO = "playfish-org/playfish";
const TAG = "playfish-tv-";

/** "0.3.0" → 300, as the app's build makes its versionCode; null if it isn't one. */
export function versionCode(v: string): number | null {
  const p = v.split(".").map(Number);
  return p.length === 3 && p.every((n) => Number.isInteger(n) && n >= 0) ? p[0] * 10000 + p[1] * 100 + p[2] : null;
}

interface Release {
  version: string;
  notes: string;
}

interface GitHubRelease {
  tag_name: string;
  draft: boolean;
  prerelease: boolean;
  body: string | null;
  assets: { name: string }[];
}

/** The newest Android TV app release (with its APK attached), or null. */
async function newestTvRelease(): Promise<Release | null> {
  const r = await fetch(`https://api.github.com/repos/${REPO}/releases?per_page=30`, { headers: { Accept: "application/vnd.github+json" } });
  if (!r.ok) throw new Error(`GitHub answered ${r.status}`);
  let best: (Release & { code: number }) | null = null;
  for (const rel of (await r.json()) as GitHubRelease[]) {
    if (rel.draft || rel.prerelease || !rel.tag_name.startsWith(TAG) || !rel.assets.some((a) => a.name.endsWith(".apk"))) continue;
    const version = rel.tag_name.slice(TAG.length);
    const code = versionCode(version);
    if (code !== null && (!best || code > best.code)) best = { version, notes: (rel.body ?? "").trim(), code };
  }
  return best && { version: best.version, notes: best.notes };
}

/** Opens the About from anywhere (Preferences, the profile menu): Layout shows it. */
export function openAbout() {
  window.dispatchEvent(new Event("playfish-about"));
}

/** Layout's part: whether the About is open. */
export function useAboutOpen(): [boolean, () => void] {
  const [open, setOpen] = useState(false);
  useEffect(() => {
    const show = () => setOpen(true);
    window.addEventListener("playfish-about", show);
    return () => window.removeEventListener("playfish-about", show);
  }, []);
  return [open, () => setOpen(false)];
}

/**
 * Whether there's an update: the Android TV app's first (a newer release on GitHub: UPDATE has the
 * app download and install it; a new app brings the new page with it anyway), else the web app's
 * (a newer Playfish on the server than this page: UPDATE reloads).
 */
export async function findUpdate(): Promise<UpdateOffer | null> {
  const tv = bridge();
  const appVersion = tv?.appVersion?.();
  if (tv && appVersion) {
    const rel = await newestTvRelease();
    if (rel && (versionCode(rel.version) ?? 0) > (versionCode(appVersion) ?? 0)) {
      return {
        id: `tv:${rel.version}`,
        title: `Playfish for Android TV ${rel.version} is available`,
        detail: rel.notes || undefined,
        // The app looks for itself (only its own repository) and shows its download and Android's
        // installer over Playfish. The app before 0.4.0 has only "check", which offers it again.
        install: () => (tv.installUpdate ? tv.installUpdate() : tv.checkForUpdate?.()),
      };
    }
  }
  return newerWebBuild("Playfish");
}

/** The dialog itself: About (CLOSE), or the start-up question about an update (NO THANKS). */
function Dialog({ status, onUpdate, onClose, closeLabel }: { status: AboutStatus; onUpdate: () => void; onClose: () => void; closeLabel?: string }) {
  const appVersion = bridge()?.appVersion?.() ?? null;
  const [updating, setUpdating] = useState(false);
  return (
    <AboutDialog
      name="Playfish"
      mark={<PlayfishMark size={64} />}
      version={PAGE_VERSION}
      build={PAGE_BUILD}
      lines={appVersion ? [`Android TV app ${appVersion}`] : undefined}
      status={status}
      updating={updating}
      onUpdate={() => {
        setUpdating(true);
        onUpdate();
      }}
      onClose={onClose}
      closeLabel={closeLabel}
    />
  );
}

/** The About dialog: the versions, and an update when there is one (looked for as it opens). */
export default function About({ onClose }: { onClose: () => void }) {
  const q = useQuery({ queryKey: ["update"], queryFn: findUpdate, staleTime: 0, gcTime: 0, retry: false });
  sawUpdate(q.data);
  return (
    <Dialog
      status={statusOf(q)}
      onUpdate={() => {
        q.data?.install();
        onClose();
      }}
      onClose={onClose}
    />
  );
}

/**
 * At start-up (and coming back to the front), in the background: an update found asks once
 * (UPDATE / NO THANKS); declined, that update isn't asked about at start-up again. Not over the
 * player: it waits until the video's done.
 */
export function LaunchUpdate({ paused }: { paused: boolean }) {
  const { offer, decline } = useLaunchUpdate(findUpdate, paused);
  if (!offer) return null;
  return (
    <Dialog
      status={{ state: "available", title: offer.title, detail: offer.detail, action: "Update" }}
      onUpdate={() => {
        decline();
        offer.install();
      }}
      onClose={decline}
      closeLabel="No thanks"
    />
  );
}
