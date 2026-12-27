// web/src/SettingsPage.tsx
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// The admin's settings page for the server, such as GPU and transcoding choices.

import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Badge, Button, ErrorState, Loading, PageHeader } from "@libfish/web/components/ui";
import { errorMessage, formatRelative } from "@libfish/web/lib/format";
import { api, type GpuMode, type GpuSettings } from "./api";
import { TranscoderPanel } from "./AdminPages";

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
