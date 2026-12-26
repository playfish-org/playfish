// web/playfish/caps.ts
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Detects which video and audio formats this browser can decode.

import type { Caps } from "./api";

/** What this browser can decode (in MP4 or WebM, through Media Source or natively). */
export function browserCaps(): Caps {
  const ms = typeof MediaSource !== "undefined" ? MediaSource : null;
  const probe = document.createElement("video");
  const can = (type: string) => !!ms?.isTypeSupported(type) || probe.canPlayType(type) === "probably";
  return {
    h264: can('video/mp4; codecs="avc1.640028"'),
    hevc: can('video/mp4; codecs="hvc1.2.4.L153.B0"') || can('video/mp4; codecs="hev1.2.4.L153.B0"'),
    vp9: can('video/webm; codecs="vp9"'),
    av1: can('video/mp4; codecs="av01.0.08M.08"'),
    ac3: can('audio/mp4; codecs="ac-3"'),
    eac3: can('audio/mp4; codecs="ec-3"'),
    flac: can('audio/mp4; codecs="flac"'),
    opus: can('audio/mp4; codecs="opus"'),
  };
}

/** Whether the browser plays HLS itself (Safari); others use hls.js. */
export const nativeHls = () => document.createElement("video").canPlayType("application/vnd.apple.mpegurl") !== "";
