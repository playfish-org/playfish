// web/src/SettingsPage.tsx
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// The admin's settings page for the server, such as GPU and transcoding choices.

import { useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { Badge, Button, ErrorState, Loading, PageHeader, Toggle } from "@libfish/web/components/ui";
import { errorMessage, formatRelative } from "@libfish/web/lib/format";
import { api, type GpuMode, type GpuSettings, type LiveTvSettings } from "./api";
import { TranscoderPanel } from "./AdminPages";
import { STATUS_KEY } from "./shared";

const MODES: [GpuMode, string, string][] = [
  ["auto", "Automatic", "The first GPU that works: NVIDIA, then Intel or AMD. The CPU when there's none."],
  ["nvenc", "NVIDIA", "NVENC and NVDEC."],
  ["vaapi", "Intel or AMD", "Through VAAPI (Intel's Quick Sync hardware, AMD's VCN)."],
  ["off", "CPU only", "Never use a GPU."],
];

const KIND: Record<string, string> = { nvenc: "NVIDIA", vaapi: "Intel/AMD" };

export default function SettingsPage() {
  const qc = useQueryClient();
  const q = useQuery({ queryKey: ["gpu"], queryFn: api.gpu, refetchInterval: (x) => (x.state.data && !x.state.data.tested_at ? 2000 : false) });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const run = async (f: () => Promise<GpuSettings>) => {
    setBusy(true);
    setError(null);
    try {
      qc.setQueryData(["gpu"], await f());
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };
  if (q.isPending) return <Loading />;
  if (q.isError) return <ErrorState error={q.error} retry={() => void q.refetch()} />;
  const g = q.data;
  const vaapi = g.found.filter((f) => f.kind === "vaapi");
  return (
    <div className="page">
      <PageHeader title="Settings" />
      <TranscoderPanel />
      <LiveTvPanel />
      <section className="panel">
        <div className="panel-head">
          <h3>Converting video</h3>
          <Button size="sm" loading={busy && !g.tested_at} onClick={() => void run(api.testGpus)}>
            Test GPUs again
          </Button>
        </div>
        <p className="muted small">
          Files a browser can't play are converted as they're watched. A GPU does it with little CPU, so several people can watch at once. Now converting on: <strong>{g.active_label}</strong>.
        </p>
        <div className="pf-modes">
          {MODES.map(([m, label, hint]) => (
            <label key={m} className={g.mode === m ? "pf-mode on" : "pf-mode"}>
              <input type="radio" name="gpu-mode" checked={g.mode === m} disabled={busy} onChange={() => void run(() => api.setGpu(m, g.device))} />
              <span>
                <strong>{label}</strong>
                <span className="muted small">{hint}</span>
              </span>
            </label>
          ))}
        </div>
        {vaapi.length > 1 && (
          <label className="field">
            <span className="field-label">Intel/AMD GPU to use</span>
            <select value={g.device ?? ""} disabled={busy} onChange={(e) => void run(() => api.setGpu(g.mode, e.target.value || null))}>
              <option value="">The first that works</option>
              {vaapi.map((f) => (
                <option key={f.device} value={f.device ?? ""}>
                  {f.device} {f.works ? "" : "(doesn't work)"}
                </option>
              ))}
            </select>
          </label>
        )}
        {error && <div className="form-error">{error}</div>}
        <h4 className="pf-subhead">What the test found {g.tested_at ? <span className="muted small">· {formatRelative(g.tested_at)}</span> : <span className="muted small">· testing…</span>}</h4>
        {g.found.length === 0 ? (
          <p className="muted small">
            No GPU in Playfish's container, so video is converted on the CPU. To use one, start Playfish with docker-compose.gpu-intel.yml (Intel or AMD) or
            docker-compose.gpu-nvidia.yml (NVIDIA); see the notes in those files.
          </p>
        ) : (
          <ul className="pf-found">
            {g.found.map((f) => (
              <li key={`${f.kind}${f.device ?? ""}`}>
                <Badge tone={f.works ? "good" : "bad"}>{f.works ? "Works" : "Doesn't work"}</Badge>
                <span>
                  <strong>{KIND[f.kind]}</strong> {f.device && <code>{f.device}</code>}
                  {f.message && <span className="muted small pf-found-msg">{f.message}</span>}
                </span>
              </li>
            ))}
          </ul>
        )}
      </section>
    </div>
  );
}

const LIVE_KEY = ["livetv-settings"];

/** New Live TV settings: kept, and the menu and the channels asked for again. */
function applied(qc: QueryClient, v: LiveTvSettings) {
  qc.setQueryData(LIVE_KEY, v);
  void qc.invalidateQueries({ queryKey: STATUS_KEY });
  void qc.invalidateQueries({ queryKey: ["livetv"] });
}

/** Live TV's services: Pluto TV (no account), Plex (a Plex account, linked with a code at plex.tv/link). */
function LiveTvPanel() {
  const qc = useQueryClient();
  const q = useQuery({ queryKey: LIVE_KEY, queryFn: api.liveTvSettings });
  const [pin, setPin] = useState<{ id: number; code: string } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const changed = (v: LiveTvSettings) => applied(qc, v);
  const save = async (f: () => Promise<LiveTvSettings>) => {
    setError(null);
    try {
      changed(await f());
    } catch (e) {
      setError(errorMessage(e));
    }
  };
  // While a code is up: asks every few seconds whether it was entered (Plex's codes last 15 minutes).
  useEffect(() => {
    if (!pin) return;
    const ask = window.setInterval(() => {
      void api
        .plexLinked(pin.id)
        .then((v) => {
          if (!v.plex_linked) return;
          setPin(null);
          applied(qc, v);
        })
        .catch(() => undefined);
    }, 3000);
    const expire = window.setTimeout(() => setPin(null), 15 * 60_000);
    return () => {
      window.clearInterval(ask);
      window.clearTimeout(expire);
    };
  }, [pin, qc]);
  if (!q.data) return null;
  const v = q.data;
  return (
    <section className="panel">
      <div className="panel-head">
        <h3>Live TV</h3>
      </div>
      <p className="muted small">
        Free channels paid for by ads, with a guide. The lineup is the one for the country Playfish's server is in. Profiles with an age limit don't have Live TV
        (channels have no age rating).
      </p>
      <Toggle checked={v.pluto} onChange={(on) => void save(() => api.setLiveTv({ ...v, pluto: on }))} label="Pluto TV: hundreds of channels, no account needed" />
      <Toggle checked={v.tubi} onChange={(on) => void save(() => api.setLiveTv({ ...v, tubi: on }))} label="Tubi: its live channels (news, sports and more), no account needed" />
      <Toggle checked={v.plex} onChange={(on) => void save(() => api.setLiveTv({ ...v, plex: on }))} label="Plex's free channels: needs a Plex account (free), linked here" />
      {v.plex &&
        (v.plex_linked ? (
          <p className="small">
            A Plex account is linked.{" "}
            <Button size="sm" onClick={() => void save(api.plexUnlink)}>
              Unlink it
            </Button>
          </p>
        ) : pin ? (
          <p className="small">
            On any device, go to <strong>plex.tv/link</strong>, sign in, and enter <code className="pf-pin">{pin.code}</code>. This page notices when it's done.
          </p>
        ) : (
          <p className="small">
            <Button
              size="sm"
              onClick={() => {
                setError(null);
                api.plexLink().then(setPin, (e: unknown) => setError(errorMessage(e)));
              }}
            >
              Link a Plex account
            </Button>
          </p>
        ))}
      <Toggle
        checked={v.skip_ads}
        onChange={(on) => void save(() => api.setLiveTv({ ...v, skip_ads: on }))}
        label="Leave out ad breaks in recordings (Pluto TV's and Tubi's; Plex's where they're marked)"
      />
      <RecordingsFolder v={v} save={save} />
      {error && <div className="form-error">{error}</div>}
    </section>
  );
}

/** Where recordings go: a folder Playfish's container can write to (empty: the one in its config folder). */
function RecordingsFolder({ v, save }: { v: LiveTvSettings; save: (f: () => Promise<LiveTvSettings>) => Promise<void> }) {
  const [folder, setFolder] = useState(v.recordings);
  return (
    <form
      className="pf-rec-folder"
      onSubmit={(e) => {
        e.preventDefault();
        void save(() => api.setLiveTv({ ...v, recordings: folder }));
      }}
    >
      <label className="field">
        <span className="field-label">Recordings folder</span>
        <input value={folder} onChange={(e) => setFolder(e.target.value)} placeholder={v.recordings_folder} spellCheck={false} />
        <span className="muted small">
          Now: <code>{v.recordings_folder}</code>. A folder in Playfish's container it can write to; empty for the one in its config folder. An hour is about 1–2 GB.
        </span>
      </label>
      <Button size="sm" type="submit" disabled={folder.trim() === v.recordings}>
        Save
      </Button>
    </form>
  );
}
