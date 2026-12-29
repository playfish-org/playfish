// web/src/PreferencesPage.tsx
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Preferences: languages, playback options and settings for this device.

import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Button, ErrorState, Loading, Modal, PageHeader, Toggle } from "@libfish/web/components/ui";
import { errorMessage } from "@libfish/web/lib/format";
import { api, QUALITIES, type Prefs, type SubtitleMode } from "./api";
import { androidTvApp, bridge, setTvMode, tvMode } from "./tv";
import { openAbout } from "./About";
import { motionOn, setMotion } from "./motion";

/** Languages to choose from (ISO 639-2 codes, as Playfish reads them from files). */
const LANGUAGES: [string, string][] = [
  ["eng", "English"], ["spa", "Spanish"], ["fre", "French"], ["ger", "German"], ["ita", "Italian"], ["por", "Portuguese"],
  ["dut", "Dutch"], ["swe", "Swedish"], ["nor", "Norwegian"], ["dan", "Danish"], ["fin", "Finnish"], ["ice", "Icelandic"],
  ["pol", "Polish"], ["cze", "Czech"], ["hun", "Hungarian"], ["rum", "Romanian"], ["gre", "Greek"], ["tur", "Turkish"],
  ["rus", "Russian"], ["ukr", "Ukrainian"], ["ara", "Arabic"], ["heb", "Hebrew"], ["hin", "Hindi"], ["tha", "Thai"],
  ["vie", "Vietnamese"], ["ind", "Indonesian"], ["chi", "Chinese"], ["jpn", "Japanese"], ["kor", "Korean"],
];

const MODES: [SubtitleMode, string][] = [
  ["off", "Off"],
  ["forced", "Only forced subtitles (lines in another language)"],
  ["foreign", "When the sound is in another language"],
  ["always", "Always"],
];

export default function PreferencesPage() {
  const qc = useQueryClient();
  const q = useQuery({ queryKey: ["prefs"], queryFn: api.prefs });
  const [error, setError] = useState<string | null>(null);
  const [changing, setChanging] = useState(false);
  const [motion, setMotionState] = useState(motionOn);
  const [saved, setSaved] = useState(false);
  if (q.isPending) return <Loading />;
  if (q.isError) return <ErrorState error={q.error} retry={() => void q.refetch()} />;
  const p = q.data;
  const set = async (change: Partial<Prefs>) => {
    setError(null);
    setSaved(false);
    try {
      qc.setQueryData(["prefs"], await api.setPrefs({ ...p, ...change }));
      setSaved(true);
    } catch (e) {
      setError(errorMessage(e));
    }
  };
  const lang = (value: string | null, onChange: (v: string | null) => void, none: string) => (
    <select value={value ?? ""} onChange={(e) => onChange(e.target.value || null)}>
      <option value="">{none}</option>
      {LANGUAGES.map(([code, name]) => (
        <option key={code} value={code}>
          {name}
        </option>
      ))}
    </select>
  );
  return (
    <div className="page">
      <PageHeader title="Preferences" subtitle={saved ? "Saved" : "How Playfish plays things for you"} />
      <section className="panel">
        <h3>Sound and subtitles</h3>
        <div className="form-grid">
          <label className="field">
            <span className="field-label">Sound language</span>
            {lang(p.audio_language, (v) => void set({ audio_language: v }), "The file's own choice")}
            <small className="muted">The sound track to pick when a file has several.</small>
          </label>
          <label className="field">
            <span className="field-label">Subtitle language</span>
            {lang(p.subtitle_language, (v) => void set({ subtitle_language: v }), "The same as the sound")}
          </label>
          <label className="field">
            <span className="field-label">Show subtitles</span>
            <select value={p.subtitle_mode} onChange={(e) => void set({ subtitle_mode: e.target.value as SubtitleMode })}>
              {MODES.map(([m, label]) => (
                <option key={m} value={m}>
                  {label}
                </option>
              ))}
            </select>
          </label>
          <label className="field">
            <span className="field-label">Subtitle size</span>
            <select value={p.subtitle_size} onChange={(e) => void set({ subtitle_size: e.target.value as Prefs["subtitle_size"] })}>
              <option value="small">Small</option>
              <option value="medium">Medium</option>
              <option value="large">Large</option>
            </select>
          </label>
        </div>
        <p className="muted small">You can always pick another sound track or subtitles in the player (the ⚙ button).</p>
      </section>
      <section className="panel">
        <h3>Playing</h3>
        <div className="form-grid">
          <label className="field">
            <span className="field-label">Quality</span>
            <select value={p.quality} onChange={(e) => void set({ quality: e.target.value as Prefs["quality"] })}>
              {QUALITIES.map(([v, label]) => (
                <option key={v} value={v}>
                  {label}
                </option>
              ))}
            </select>
            <small className="muted">Original plays files as they are when your browser can. Lower ones convert to save bandwidth, for watching away from home.</small>
          </label>
        </div>
        <Toggle checked={p.autoplay_next} onChange={(v) => void set({ autoplay_next: v })} label="Play the next episode by itself (after a 10-second countdown)" />
      </section>
      <section className="panel">
        <h3>This device</h3>
        <Toggle checked={tvMode()} onChange={(on) => setTvMode(on)} label="TV layout: bigger, for watching from across the room" />
        <Toggle checked={motion} onChange={(on) => (setMotion(on), setMotionState(on))} label="Animations: things glide and fade as you move around (turn off if the TV feels slow)" />
        <div className="pf-device-buttons">
          {androidTvApp() && (
            <button className="btn" onClick={() => bridge()?.changeServer()}>
              Change Playfish's address…
            </button>
          )}
          <button className="btn" onClick={openAbout}>
            About Playfish
          </button>
        </div>
      </section>
      <section className="panel">
        <h3>Your account</h3>
        <div className="pf-device-buttons">
          <button className="btn" onClick={() => setChanging(true)}>
            Change password…
          </button>
        </div>
      </section>
      {changing && <PasswordDialog onClose={() => setChanging(false)} />}
      {error && <div className="form-error">{error}</div>}
    </div>
  );
}

/** Changes the account's own password (it's signed out everywhere else). */
function PasswordDialog({ onClose }: { onClose: () => void }) {
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");
  const [again, setAgain] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      await api.changePassword(current, next);
      onClose();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Modal
      title="Change password"
      onClose={onClose}
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" loading={busy} disabled={!current || !next || next !== again} onClick={() => void save()}>
            Change
          </Button>
        </>
      }
    >
      <label className="field">
        <span className="field-label">Your password now</span>
        <input type="password" autoComplete="current-password" value={current} onChange={(e) => setCurrent(e.target.value)} />
      </label>
      <label className="field">
        <span className="field-label">New password (6 characters or more)</span>
        <input type="password" autoComplete="new-password" value={next} onChange={(e) => setNext(e.target.value)} />
      </label>
      <label className="field">
        <span className="field-label">The new password again</span>
        <input type="password" autoComplete="new-password" value={again} onChange={(e) => setAgain(e.target.value)} />
        {again !== "" && again !== next && <small className="form-error">The two passwords aren't the same.</small>}
      </label>
      <p className="muted small">Your other devices are signed out, and sign in again with the new one.</p>
      {error && <div className="form-error">{error}</div>}
    </Modal>
  );
}
