import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Badge, Button, EmptyState, ErrorState, Loading, Modal, PageHeader, Poster, Toggle } from "../src/components/ui";
import { errorMessage, formatRelative } from "../src/lib/format";
import { api, QUALITIES, type Access, type Person, type Transcoder } from "./api";
import { playable } from "./shared";
import { clock } from "./shared";

export const LEVELS: [Access["max_level"], string, string][] = [
  [4, "Everything", "No age limit"],
  [3, "Teens", "Up to PG-13 / TV-14 (ages up to 15)"],
  [2, "Older kids", "Up to PG / TV-PG (ages up to 11)"],
  [1, "Little kids", "G, TV-Y and TV-G only (ages up to 6)"],
];

const qualityLabel = (q: string) => QUALITIES.find(([v]) => v === q)?.[1] ?? q;

export function UsersPage() {
  const q = useQuery({ queryKey: ["people"], queryFn: api.people });
  const libs = useQuery({ queryKey: ["libraries"], queryFn: api.libraries });
  const [editing, setEditing] = useState<Person | null>(null);
  if (q.isPending) return <Loading />;
  if (q.isError) return <ErrorState error={q.error} retry={() => void q.refetch()} />;
  const libName = (id: number) => libs.data?.find((l) => l.id === id)?.name ?? `#${id}`;
  return (
    <div className="page">
      <PageHeader title="Users" subtitle="Everyone who has signed in to Playfish with their Blofish account" />
      <section className="panel">
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th>User</th>
                <th>Libraries</th>
                <th>Age limit</th>
                <th className="hide-sm">Quality</th>
                <th className="hide-sm">Last seen</th>
                <th className="col-actions" aria-label="Actions" />
              </tr>
            </thead>
            <tbody>
              {q.data.map((p) => {
                const a = p.access;
                const admin = p.role === "admin";
                return (
                  <tr key={p.user_id}>
                    <td>
                      <span className="user-cell">
                        <span className="avatar sm">{p.username.slice(0, 1).toUpperCase()}</span>
                        <strong>{p.username}</strong>
                        {admin && <Badge tone="accent">admin</Badge>}
                      </span>
                    </td>
                    <td>{admin || !a.libraries ? <span className="muted">All</span> : a.libraries.length === 0 ? <span className="muted">None</span> : a.libraries.map(libName).join(", ")}</td>
                    <td>{admin ? <span className="muted">None</span> : LEVELS.find(([l]) => l === a.max_level)?.[1]}</td>
                    <td className="hide-sm">{qualityLabel(a.max_quality)}</td>
                    <td className="hide-sm">{formatRelative(p.last_seen)}</td>
                    <td className="col-actions">
                      {!admin && (
                        <button className="btn btn-sm" onClick={() => setEditing(p)}>
                          Limits…
                        </button>
                      )}
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
        <p className="muted small">
          Admins in Blofish can watch everything. Someone shows up here once they've signed in to Playfish; until you set limits, they can watch everything too.
        </p>
      </section>
      {editing && <AccessDialog person={editing} onClose={() => setEditing(null)} />}
    </div>
  );
}

function AccessDialog({ person, onClose }: { person: Person; onClose: () => void }) {
  const qc = useQueryClient();
  const libs = useQuery({ queryKey: ["libraries"], queryFn: api.libraries });
  const [a, setA] = useState<Access>(person.access);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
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
      await api.setAccess(person.user_id, a);
      await qc.invalidateQueries({ queryKey: ["people"] });
      onClose();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Modal
      title={`What ${person.username} may watch`}
      onClose={onClose}
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" loading={busy} onClick={() => void save()}>
            Save
          </Button>
        </>
      }
    >
      <h4 className="pf-subhead">Libraries</h4>
      <div className="pf-checks">
        {all.map((l) => (
          <Toggle key={l.id} checked={chosen.has(l.id)} onChange={(on) => toggleLib(l.id, on)} label={l.name} />
        ))}
      </div>
      <h4 className="pf-subhead">Age limit</h4>
      <div className="pf-modes">
        {LEVELS.map(([lvl, label, hint]) => (
          <label key={lvl} className={a.max_level === lvl ? "pf-mode on" : "pf-mode"}>
            <input type="radio" name="level" checked={a.max_level === lvl} onChange={() => setA({ ...a, max_level: lvl })} />
            <span>
              <strong>{label}</strong>
              <span className="muted small">{hint}</span>
            </span>
          </label>
        ))}
      </div>
      {a.max_level < 4 && <Toggle checked={a.allow_unrated} onChange={(v) => setA({ ...a, allow_unrated: v })} label="Also show titles without an age rating" />}
      <label className="field">
        <span className="field-label">Best quality</span>
        <select value={a.max_quality} onChange={(e) => setA({ ...a, max_quality: e.target.value as Access["max_quality"] })}>
          {QUALITIES.map(([v, label]) => (
            <option key={v} value={v}>
              {label}
            </option>
          ))}
        </select>
        <small className="muted">Anything better is converted down, e.g. for someone watching away from home.</small>
      </label>
      {error && <div className="form-error">{error}</div>}
    </Modal>
  );
}

const MODE: Record<string, [string, "good" | "info" | "warn"]> = {
  direct: ["Direct play", "good"],
  repackage: ["Repackaging", "info"],
  convert: ["Converting", "warn"],
};

export function NowPlayingPage() {
  const qc = useQueryClient();
  const q = useQuery({ queryKey: ["now-playing"], queryFn: api.nowPlaying, refetchInterval: 4000 });
  if (q.isPending) return <Loading />;
  if (q.isError) return <ErrorState error={q.error} retry={() => void q.refetch()} />;
  const { streams, server } = q.data;
  const busy = Math.round((server.load[0] / Math.max(1, server.cpus)) * 100);
  return (
    <div className="page">
      <PageHeader
        title="Now playing"
        subtitle={`${streams.length} stream${streams.length === 1 ? "" : "s"} · ${server.conversions} video conversion${server.conversions === 1 ? "" : "s"}${server.max_conversions ? ` of at most ${server.max_conversions}` : ""} on the ${server.converting_on} · server ${busy}% busy`}
      />
      {streams.length === 0 ? (
        <EmptyState title="Nobody's watching" hint="Streams show up here while they play (music isn't listed)." icon="▶" />
      ) : (
        <div className="pf-streams">
          {streams.map((st) => {
            const [label, tone] = MODE[st.mode] ?? [st.mode, "info"];
            return (
              <section key={st.key} className="panel pf-stream">
                <Poster url={st.poster_url} title={st.title} width={200} className="pf-stream-poster" />
                <div className="pf-stream-main">
                  <div className="pf-stream-head">
                    <strong>{st.title || `${st.kind} ${st.item_id}`}</strong>
                    <Badge tone={tone}>{label}</Badge>
                    {st.paused && <Badge>Paused</Badge>}
                  </div>
                  <div className="muted small">{st.subtitle}</div>
                  <div className="pf-stream-bar">
                    <div style={{ width: `${st.duration ? Math.min(100, (st.position / st.duration) * 100) : 0}%` }} />
                  </div>
                  <div className="muted small">
                    {clock(st.position)} of {clock(st.duration)}
                  </div>
                  {st.mode !== "direct" && st.summary && <div className="small">{st.summary}</div>}
                  <div className="muted small">
                    {st.username} · {st.client || "Unknown device"} · {st.address} · since {formatRelative(st.started_at)}
                  </div>
                </div>
                <Button
                  size="sm"
                  onClick={async () => {
                    if (!window.confirm(`Stop ${st.username}'s stream of ${st.title}?`)) return;
                    qc.setQueryData(["now-playing"], await api.stopStream(st.key));
                  }}
                >
                  Stop
                </Button>
              </section>
            );
          })}
        </div>
      )}
    </div>
  );
}

const SPEEDS: [string, string][] = [
  ["ultrafast", "Fastest (biggest files, lowest quality)"],
  ["superfast", "Very fast"],
  ["veryfast", "Fast (recommended)"],
  ["faster", "Balanced"],
  ["fast", "Slower, better"],
  ["medium", "Slowest, best (needs a strong CPU)"],
];
const QUALITY: [number, string][] = [
  [18, "Very high (18)"],
  [21, "High (21, recommended)"],
  [23, "Good (23)"],
  [26, "Smaller files (26)"],
];

/** The transcoder's settings, on the Settings page. */
export function TranscoderPanel() {
  const qc = useQueryClient();
  const q = useQuery({ queryKey: ["transcoder"], queryFn: api.transcoder });
  const [error, setError] = useState<string | null>(null);
  if (!q.data) return null;
  const t = q.data;
  const set = async (change: Partial<Transcoder>) => {
    setError(null);
    try {
      qc.setQueryData(["transcoder"], await api.setTranscoder({ ...t, ...change }));
    } catch (e) {
      setError(errorMessage(e));
    }
  };
  return (
    <section className="panel">
      <h3>Transcoder</h3>
      <div className="form-grid">
        <label className="field">
          <span className="field-label">Video conversions at once</span>
          <select value={t.max_conversions} onChange={(e) => void set({ max_conversions: Number(e.target.value) })}>
            <option value={0}>No limit</option>
            {[1, 2, 3, 4, 6, 8].map((n) => (
              <option key={n} value={n}>
                {n}
              </option>
            ))}
          </select>
          <small className="muted">More are turned down with a message. Playing files as they are, or only repackaging them, doesn't count.</small>
        </label>
        <label className="field">
          <span className="field-label">Convert ahead</span>
          <select value={t.ahead_minutes} onChange={(e) => void set({ ahead_minutes: Number(e.target.value) })}>
            {[1, 2, 3, 5, 10, 20].map((n) => (
              <option key={n} value={n}>
                {n} minute{n === 1 ? "" : "s"}
              </option>
            ))}
          </select>
          <small className="muted">ffmpeg pauses this far ahead of the viewer, so it doesn't convert what nobody may watch.</small>
        </label>
        <label className="field">
          <span className="field-label">Speed on the CPU</span>
          <select value={t.preset} onChange={(e) => void set({ preset: e.target.value })}>
            {SPEEDS.map(([v, label]) => (
              <option key={v} value={v}>
                {label}
              </option>
            ))}
          </select>
        </label>
        <label className="field">
          <span className="field-label">Quality on the CPU</span>
          <select value={t.crf} onChange={(e) => void set({ crf: Number(e.target.value) })}>
            {QUALITY.map(([v, label]) => (
              <option key={v} value={v}>
                {label}
              </option>
            ))}
          </select>
        </label>
      </div>
      <Toggle checked={t.previews} onChange={(v) => void set({ previews: v })} label="Make preview thumbnails for the timeline (in the background, the first time something is played)" />
      <Toggle checked={t.markers} onChange={(v) => void set({ markers: v })} label="Find intros and credits for Skip buttons (in the background, the first time a season is played)" />
      {error && <div className="form-error">{error}</div>}
    </section>
  );
}
