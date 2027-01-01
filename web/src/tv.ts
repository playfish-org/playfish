// web/src/tv.ts
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// TV remote navigation, set up for Playfish (libfish's remote, with Playfish's own pieces).

import { bridge as appBridge, configureRemote, type TvBridge } from "@libfish/web/lib/remote";
import { motionKey } from "@libfish/web/lib/motion";

// What only Playfish has: the player's menu and the profile menu, cards with a ⋯ menu (holding OK
// opens it), the player, a film's or series' TV page (starts on Play), the TV Home (doesn't scroll).
configureRemote({
  bridge: "PlayfishTV",
  menus: ".pf-menu",
  popover: { wrap: ".pf-pop", list: ".pf-pop-menu" },
  cardMenu: { wrap: ".pf-card-wrap", button: ".pf-card-menu" },
  player: ".pf-player",
  startOnPrimary: ".pf-detail-tv",
  noScroll: ".pf-home-tv",
  // (Live TV's guide goes back to the channel watched last itself.)
  ownFocus: ".pf-live",
});
motionKey("playfish.motion");

export { androidTvApp, startTv, tvMode } from "@libfish/web/lib/remote";

/** Playfish's Android TV app's bridge (window.PlayfishTV): libfish's, and Playfish's own. */
export interface Bridge extends TvBridge {
  /** Continue watching for the TV's home screen (watchNext.ts); not in the app's first version. */
  watchNext?(items: string): void;
}

export const bridge = () => appBridge<Bridge>();
