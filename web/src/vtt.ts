// web/playfish/vtt.ts
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Parses WebVTT subtitle files into timed cues.

/** A subtitle line: from/to in seconds, and its text (lines, tags stripped except i/b/u). */
export interface Cue { start: number; end: number; text: string }

const time = (s: string): number => {
  const parts = s.trim().replace(",", ".").split(":").map(Number);
  return parts.reduce((acc, p) => acc * 60 + p, 0);
};

/**
 * Cues from WebVTT text, `offset` seconds later. A file still being written can end mid-cue:
 * a last block without a blank line after it is left for the next read.
 */
export function parseVtt(text: string, offset = 0): Cue[] {
  const blocks = text.replace(/\r/g, "").split(/\n\n+/);
  if (!text.endsWith("\n\n")) blocks.pop();
  const cues: Cue[] = [];
  for (const block of blocks) {
    const lines = block.split("\n");
    const at = lines.findIndex((l) => l.includes("-->"));
    if (at < 0) continue;
    const [from, rest] = lines[at].split("-->");
    const to = rest.trim().split(/\s+/)[0];
    const body = lines
      .slice(at + 1)
      .join("\n")
      .replace(/<(?!\/?[ibu]>)[^>]*>/g, "")
      .replace(/\{\\[^}]*\}/g, "")
      .trim();
    if (body) cues.push({ start: time(from) + offset, end: time(to) + offset, text: body });
  }
  return cues;
}

/** The cues showing at `t`. */
export function activeCues(cues: Cue[], t: number): Cue[] {
  return cues.filter((c) => c.start <= t && t < c.end);
}
