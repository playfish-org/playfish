// web/src/Profiles.tsx
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Profile picking, PIN entry and switching between profiles.

import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Button, ErrorState, Loading, Modal, PageHeader, Toggle } from "@libfish/web/components/ui";
import { errorMessage } from "@libfish/web/lib/format";
import { api, QUALITIES, type Access, type Profile } from "./api";
import { LEVELS, PlayfishMark, playable } from "./shared";
import { forget } from "./keep";

export function Avatar({ name, color, size = 40 }: { name: string; color: string; size?: number }) {
  return (
    <span className="pf-avatar" style={{ background: color, width: size, height: size, fontSize: size * 0.42 }} aria-hidden>
      {name.slice(0, 1).toUpperCase()}
    </span>
  );
}

/** Switches profile and starts afresh as it (everything on screen belongs to the old one). */
async function becomeProfile(id: number, pin: string) {
  await api.switchProfile(id, pin);
  window.location.assign("/");
}

/** A 4-digit PIN pad. */
function PinPad({ profile, onCancel }: { profile: Profile; onCancel: () => void }) {
  const [pin, setPin] = useState("");
  const [error, setError] = useState<string | null>(null);
  const press = async (d: string) => {
    const next = (pin + d).slice(0, 4);
    setPin(next);
    setError(null);
    if (next.length === 4) {
      try {
        await becomeProfile(profile.id, next);
      } catch (e) {
        setError(errorMessage(e));
        setPin("");
      }
    }
  };
  return (
    <div className="pf-pin">
      <Avatar name={profile.name} color={profile.color} size={64} />
      <h2>Enter {profile.name}'s PIN</h2>
      <div className="pf-pin-dots" aria-label={`${pin.length} of 4 digits`}>
        {[0, 1, 2, 3].map((i) => (
          <span key={i} className={i < pin.length ? "on" : ""} />
        ))}
      </div>
      {error && <div className="form-error">{error}</div>}
      <div className="pf-pin-keys">
        {["1", "2", "3", "4", "5", "6", "7", "8", "9"].map((d) => (
          <button key={d} onClick={() => void press(d)}>
            {d}
          </button>
        ))}
        <button onClick={onCancel}>Back</button>
        <button onClick={() => void press("0")}>0</button>
        <button onClick={() => setPin(pin.slice(0, -1))} aria-label="Delete">
          ⌫
        </button>
      </div>
    </div>
  );
}

/** "Who's watching?" */
export function ProfilePicker() {
  const q = useQuery({ queryKey: ["profiles"], queryFn: api.profiles });
  const [locked, setLocked] = useState<Profile | null>(null);
  const [error, setError] = useState<string | null>(null);
  if (q.isPending) return <Loading />;
  if (q.isError) return <ErrorState error={q.error} retry={() => void q.refetch()} />;
  return (
    <div className="pf-picker">
      <PlayfishMark size={44} />
      {locked ? (
        <PinPad profile={locked} onCancel={() => setLocked(null)} />
      ) : (
        <>
          <h1>Who's watching?</h1>
          <div className="pf-picker-grid">
            {q.data.map((p) => (
              <button
                key={p.id}
                className="pf-picker-one"
                onClick={async () => {
                  if (p.has_pin) return setLocked(p);
                  try {
                    await becomeProfile(p.id, "");
                  } catch (e) {
                    setError(errorMessage(e));
                  }
                }}
              >
                <Avatar name={p.name} color={p.color} size={96} />
                <span>
                  {p.name} {p.has_pin && "🔒"}
                </span>
              </button>
            ))}
          </div>
          {error && <div className="form-error">{error}</div>}
          <button
            className="btn"
            onClick={async () => {
              await api.logout();
              await forget();
              window.location.assign("/");
            }}
          >
            Sign out
          </button>
        </>
      )}
    </div>
  );
}

const NO_LIMITS: Access = { libraries: null, max_level: 4, allow_unrated: false, max_quality: "original" };
const KIDS: Access = { libraries: null, max_level: 2, allow_unrated: false, max_quality: "original" };

/** The account's profiles: add, edit, delete (the main profile only). */
export function ProfilesPage() {
  const qc = useQueryClient();
  const q = useQuery({ queryKey: ["profiles"], queryFn: api.profiles });
  const [editing, setEditing] = useState<Profile | "new" | null>(null);
  if (q.isPending) return <Loading />;
  if (q.isError) return <ErrorState error={q.error} retry={() => void q.refetch()} />;
  return (
    <div className="page">
      <PageHeader
        title="Profiles"
        subtitle="Everyone watching on this account, each with their own history, lists and preferences"
        actions={
          <Button variant="primary" onClick={() => setEditing("new")}>
            ＋ Add a profile
          </Button>
        }
      />
      <div className="pf-profiles">
        {q.data.map((p) => (
          <button key={p.id} className="panel pf-profile" onClick={() => setEditing(p)}>
            <Avatar name={p.name} color={p.color} size={56} />
            <span className="pf-profile-main">
              <strong>
                {p.name} {p.has_pin && "🔒"}
              </strong>
              <span className="muted small">
                {p.main ? "Main profile (manages the others)" : LEVELS.find(([l]) => l === p.access.max_level)?.[1] ?? ""}
                {!p.main && p.access.libraries && ` · ${p.access.libraries.length} librar${p.access.libraries.length === 1 ? "y" : "ies"}`}
              </span>
            </span>
          </button>
        ))}
      </div>
      {editing && (
        <ProfileDialog
          profile={editing === "new" ? null : editing}
          onClose={() => setEditing(null)}
          onSaved={(list) => {
            qc.setQueryData(["profiles"], list);
            setEditing(null);
          }}
        />
      )}
    </div>
  );
}

const COLORS = ["#3cc8c0", "#e5a00d", "#e5534b", "#8a63d2", "#3d8bfd", "#4caf50", "#ff7eb6"];

function ProfileDialog({ profile, onClose, onSaved }: { profile: Profile | null; onClose: () => void; onSaved: (p: Profile[]) => void }) {
  const libs = useQuery({ queryKey: ["libraries"], queryFn: api.libraries });
  const [name, setName] = useState(profile?.name ?? "");
  const [color, setColor] = useState(profile?.color ?? COLORS[1]);
  const [pin, setPin] = useState("");
  const [removePin, setRemovePin] = useState(false);
  const [a, setA] = useState<Access>(profile?.access ?? KIDS);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const main = !!profile?.main;
  const all = (libs.data ?? []).filter((l) => playable(l.kind));
  const chosen = new Set(a.libraries ?? all.map((l) => l.id));
  const toggleLib = (id: number, on: boolean) => {
    const next = new Set(chosen);
    if (on) next.add(id);
    else next.delete(id);
    setA({ ...a, libraries: all.every((l) => next.has(l.id)) ? null : [...next] });
  };
  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      if (!profile) {
        let list = await api.createProfile(name, a);
        const made = list.filter((p) => p.name === name.trim()).pop();
        if (made && (pin || color !== made.color)) list = await api.updateProfile(made.id, { color, pin: pin || undefined });
        onSaved(list);
      } else {
        onSaved(await api.updateProfile(profile.id, { name, color, pin: removePin ? "" : pin || undefined, access: main ? undefined : a }));
      }
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Modal
      title={profile ? `Edit ${profile.name}` : "Add a profile"}
      onClose={onClose}
      footer={
        <>
          {profile && !main && (
            <Button
              onClick={async () => {
                if (!window.confirm(`Delete ${profile.name}? Their history, watchlist, playlists and preferences go with it.`)) return;
                onSaved(await api.deleteProfile(profile.id));
              }}
            >
              Delete
            </Button>
          )}
          <span style={{ flex: 1 }} />
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" loading={busy} disabled={!name.trim() || (pin !== "" && !/^\d{4}$/.test(pin))} onClick={() => void save()}>
            {profile ? "Save" : "Add"}
          </Button>
        </>
      }
    >
      <label className="field">
        <span className="field-label">Name</span>
        <input autoFocus value={name} maxLength={40} onChange={(e) => setName(e.target.value)} />
      </label>
      <div className="pf-colors">
        {COLORS.map((c) => (
          <button key={c} className={c === color ? "on" : ""} style={{ background: c }} onClick={() => setColor(c)} aria-label={`Colour ${c}`} />
        ))}
      </div>
      <label className="field">
        <span className="field-label">{profile?.has_pin ? "New PIN" : "PIN"}</span>
        <input value={pin} inputMode="numeric" maxLength={4} placeholder={profile?.has_pin ? "Keep the PIN it has" : "No PIN"} onChange={(e) => setPin(e.target.value.replace(/\D/g, ""))} />
        <small className="muted">4 digits, asked for when someone switches to this profile.</small>
      </label>
      {profile?.has_pin && <Toggle checked={removePin} onChange={setRemovePin} label="Remove the PIN" />}
      {main ? (
        <p className="muted small">The main profile manages the others. Its limits are the account's, set by an admin on the Users page.</p>
      ) : (
        <>
          <h4 className="pf-subhead">Age limit</h4>
          <div className="pf-modes">
            {LEVELS.map(([lvl, label, hint]) => (
              <label key={lvl} className={a.max_level === lvl ? "pf-mode on" : "pf-mode"}>
                <input type="radio" name="plevel" checked={a.max_level === lvl} onChange={() => setA({ ...a, max_level: lvl })} />
                <span>
                  <strong>{label}</strong>
                  <span className="muted small">{hint}</span>
                </span>
              </label>
            ))}
          </div>
          {a.max_level < 4 && <Toggle checked={a.allow_unrated} onChange={(v) => setA({ ...a, allow_unrated: v })} label="Also show titles without an age rating" />}
          <h4 className="pf-subhead">Libraries</h4>
          <div className="pf-checks">
            {all.map((l) => (
              <Toggle key={l.id} checked={chosen.has(l.id)} onChange={(on) => toggleLib(l.id, on)} label={l.name} />
            ))}
          </div>
          <label className="field">
            <span className="field-label">Best quality</span>
            <select value={a.max_quality} onChange={(e) => setA({ ...a, max_quality: e.target.value as Access["max_quality"] })}>
              {QUALITIES.map(([v, label]) => (
                <option key={v} value={v}>
                  {label}
                </option>
              ))}
            </select>
          </label>
          {!profile && (
            <button className="btn btn-sm" onClick={() => setA(a.max_level === 4 ? KIDS : NO_LIMITS)}>
              {a.max_level === 4 ? "Make it a kids' profile" : "No limits"}
            </button>
          )}
        </>
      )}
      {error && <div className="form-error">{error}</div>}
    </Modal>
  );
}
