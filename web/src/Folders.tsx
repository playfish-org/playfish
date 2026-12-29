// web/src/Folders.tsx
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Choosing a media folder on the server: typed in, or picked from its folders.

import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Button } from "@libfish/web/components/ui";
import { errorMessage } from "@libfish/web/lib/format";
import { api } from "./api";

/** A folder on the server: typed in, or chosen by going through its folders ("Browse…"). */
export function FolderField({ label, value, onChange, hint }: { label: string; value: string; onChange: (v: string) => void; hint?: string }) {
  const [browsing, setBrowsing] = useState(false);
  return (
    <div className="field">
      <span className="field-label">{label}</span>
      <div className="pf-folder-row">
        <input value={value} onChange={(e) => onChange(e.target.value)} spellCheck={false} placeholder="/data/movies" className="mono" aria-label={label} />
        <Button type="button" onClick={() => setBrowsing(!browsing)}>
          {browsing ? "Close" : "Browse…"}
        </Button>
      </div>
      {hint && <small className="muted">{hint}</small>}
      {browsing && (
        <FolderBrowser
          start={value.trim() || "/"}
          onPick={(p) => {
            onChange(p);
            setBrowsing(false);
          }}
        />
      )}
    </div>
  );
}

function FolderBrowser({ start, onPick }: { start: string; onPick: (path: string) => void }) {
  const [path, setPath] = useState(start);
  const q = useQuery({ queryKey: ["folders", path], queryFn: () => api.folders(path), retry: false });
  const join = (name: string) => (q.data?.path === "/" ? `/${name}` : `${q.data?.path}/${name}`);
  return (
    <div className="pf-folders" role="group" aria-label="Folders on the server">
      <div className="pf-folders-head">
        <span className="mono small">{q.data?.path ?? path}</span>
        {q.data && (
          <Button type="button" variant="primary" size="sm" onClick={() => onPick(q.data.path)}>
            Use this folder
          </Button>
        )}
      </div>
      {q.isError && (
        <div className="form-error">
          {errorMessage(q.error)}{" "}
          <button type="button" className="link-btn" onClick={() => setPath("/")}>
            Start from /
          </button>
        </div>
      )}
      <ul className="pf-folders-list">
        {q.data?.parent != null && (
          <li>
            <button type="button" onClick={() => setPath(q.data?.parent ?? "/")}>
              ↑ Up
            </button>
          </li>
        )}
        {q.data?.folders.map((name) => (
          <li key={name}>
            <button type="button" onClick={() => setPath(join(name))}>
              {name}/
            </button>
          </li>
        ))}
        {q.data && q.data.folders.length === 0 && <li className="muted small">No folders in here.</li>}
      </ul>
    </div>
  );
}
