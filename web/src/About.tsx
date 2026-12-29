// web/src/About.tsx
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Playfish's About: its version, the Android TV app's, and updating either.

import { useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { AboutDialog, newerTvApp, newerWebBuild, PAGE_BUILD, PAGE_VERSION, sawUpdate, statusOf, useLaunchUpdate, type AboutStatus, type UpdateOffer } from "@libfish/web/components/About";
import { PlayfishMark } from "./shared";
import { bridge } from "./tv";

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
/** (`fresh`: GitHub is asked now, as About does, not at most every half hour.) */
export async function findUpdate(fresh = false): Promise<UpdateOffer | null> {
  return (await newerTvApp({ tv: bridge(), repo: "playfish-org/playfish", tag: "playfish-tv-", name: "Playfish", fresh })) ?? newerWebBuild("Playfish");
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
  const q = useQuery({ queryKey: ["update"], queryFn: () => findUpdate(true), staleTime: 0, gcTime: 0, retry: false });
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
