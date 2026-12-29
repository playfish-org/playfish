// web/src/Auth.tsx
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Playfish's sign-in and first-run setup screens.

import { useState, type FormEvent } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Button } from "@libfish/web/components/ui";
import { api, type LibrarySource } from "./api";
import { FolderField } from "./Folders";
import { PlayfishMark, STATUS_KEY } from "./shared";

function useSubmit(run: () => Promise<unknown>) {
  const qc = useQueryClient();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      await run();
      await qc.invalidateQueries({ queryKey: STATUS_KEY });
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };
  return { busy, error, submit };
}

function Brand({ line }: { line: string }) {
  return (
    <div className="auth-brand">
      <PlayfishMark size={56} />
      <div>
        <div className="brand-name">Playfish</div>
        <div className="muted small">{line}</div>
      </div>
    </div>
  );
}

export function Login({ source }: { source: LibrarySource | null }) {
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const { busy, error, submit } = useSubmit(() => api.login(username.trim(), password));
  return (
    <div className="auth-shell">
      <form className="auth-card" onSubmit={(e) => void submit(e)}>
        <Brand line="Plays your movies, series and music" />
        <h1>Sign in</h1>
        <p className="muted">
          Use your Playfish account.{source === "blofish" && " (From before Playfish had its own: your Blofish username and password, once.)"}
        </p>
        <label className="field">
          <span className="field-label">Username</span>
          <input autoFocus autoComplete="username" value={username} onChange={(e) => setUsername(e.target.value)} />
        </label>
        <label className="field">
          <span className="field-label">Password</span>
          <input type="password" autoComplete="current-password" value={password} onChange={(e) => setPassword(e.target.value)} />
        </label>
        {error && <div className="form-error">{error}</div>}
        <Button type="submit" variant="primary" loading={busy} className="btn-block" disabled={!username.trim() || !password}>
          Sign in
        </Button>
      </form>
    </div>
  );
}

/** Username and password: of the first admin (twice), or of an admin, to set Playfish up again. */
function AccountFields({ firstAdmin, username, setUsername, password, setPassword, again, setAgain }: {
  firstAdmin: boolean; username: string; setUsername: (v: string) => void; password: string; setPassword: (v: string) => void; again: string; setAgain: (v: string) => void;
}) {
  const mismatch = firstAdmin && again !== "" && again !== password;
  return (
    <>
      <h4 className="pf-subhead">{firstAdmin ? "Your account" : "An admin's account"}</h4>
      <label className="field">
        <span className="field-label">{firstAdmin ? "Your username" : "Admin username"}</span>
        <input autoComplete="username" value={username} onChange={(e) => setUsername(e.target.value)} />
      </label>
      <label className="field">
        <span className="field-label">{firstAdmin ? "A password (6 characters or more)" : "Password"}</span>
        <input type="password" autoComplete={firstAdmin ? "new-password" : "current-password"} value={password} onChange={(e) => setPassword(e.target.value)} />
      </label>
      {firstAdmin && (
        <label className="field">
          <span className="field-label">The password again</span>
          <input type="password" autoComplete="new-password" value={again} onChange={(e) => setAgain(e.target.value)} />
          {mismatch && <small className="form-error">The two passwords aren't the same.</small>}
        </label>
      )}
    </>
  );
}

/**
 * First-run setup: where the library comes from (Playfish's own media folders, or a Blofish),
 * and the first admin account.
 */
export function Setup({ suggestedUrl, firstAdmin, tmdbKeyGiven }: { suggestedUrl: string; firstAdmin: boolean; tmdbKeyGiven: boolean }) {
  const [source, setSource] = useState<LibrarySource>("local");
  const [chosen, setChosen] = useState(false);
  const [url, setUrl] = useState(suggestedUrl);
  const [key, setKey] = useState("");
  const [folders, setFolders] = useState({ movie: "", tv: "", music: "" });
  const [tmdb, setTmdb] = useState("");
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [again, setAgain] = useState("");
  const libraries = (["movie", "tv", "music"] as const)
    .filter((k) => folders[k].trim())
    .map((k) => ({ name: LIBRARY_NAME[k], kind: k, folders: [folders[k].trim()] }));
  const { busy, error, submit } = useSubmit(() =>
    api.setup(
      source === "blofish"
        ? { source, blofish_url: url.trim(), api_key: key.trim(), username: username.trim(), password }
        : { source, libraries, tmdb_api_key: tmdb.trim() || undefined, username: username.trim(), password },
    ),
  );
  const account = username.trim() && password && (!firstAdmin || again === password);
  const ready = account && (source === "blofish" ? url.trim() && key.trim() : libraries.length > 0);
  const fields = { firstAdmin, username, setUsername, password, setPassword, again, setAgain };

  if (!chosen) {
    return (
      <div className="auth-shell">
        <div className="auth-card">
          <Brand line="Plays your movies, series and music" />
          <h1>Set up Playfish</h1>
          <p className="muted">Where should Playfish's library come from?</p>
          <div className="pf-modes">
            <label className={source === "local" ? "pf-mode on" : "pf-mode"}>
              <input type="radio" name="source" checked={source === "local"} onChange={() => setSource("local")} />
              <span>
                <strong>My media folders</strong>
                <span className="muted small">Playfish finds the movies, series and music in folders on this server.</span>
              </span>
            </label>
            <label className={source === "blofish" ? "pf-mode on" : "pf-mode"}>
              <input type="radio" name="source" checked={source === "blofish"} onChange={() => setSource("blofish")} />
              <span>
                <strong>Blofish</strong>
                <span className="muted small">Playfish plays the library Blofish keeps (Blofish finds, downloads and sorts it).</span>
              </span>
            </label>
          </div>
          <Button variant="primary" className="btn-block" onClick={() => setChosen(true)}>
            Continue
          </Button>
        </div>
      </div>
    );
  }

  return (
    <div className="auth-shell">
      <form className="auth-card" onSubmit={(e) => void submit(e)}>
        <Brand line="Plays your movies, series and music" />
        {source === "blofish" ? (
          <>
            <h1>Connect to Blofish</h1>
            <p className="muted">
              Playfish plays the library Blofish keeps. In Blofish, make a service key under Settings → Users → API keys.{" "}
              {firstAdmin ? "Then make Playfish's first admin account: you add everyone else in Playfish, under Users." : "Then sign in as one of Playfish's admins."}
            </p>
            <label className="field">
              <span className="field-label">Blofish's address</span>
              <input value={url} onChange={(e) => setUrl(e.target.value)} spellCheck={false} placeholder="http://blofish:7979" />
            </label>
            <label className="field">
              <span className="field-label">API key</span>
              <input value={key} onChange={(e) => setKey(e.target.value)} spellCheck={false} autoComplete="off" placeholder="bfk_…" className="mono" />
            </label>
          </>
        ) : (
          <>
            <h1>Your media folders</h1>
            <p className="muted">
              The folders on this server (as Playfish's container sees them) that hold your movies, series and music. Leave out what you don't have; you can add
              more libraries later, under Libraries.
            </p>
            <FolderField label="Movies" value={folders.movie} onChange={(v) => setFolders({ ...folders, movie: v })} hint="A folder per movie, or the videos themselves" />
            <FolderField label="Series" value={folders.tv} onChange={(v) => setFolders({ ...folders, tv: v })} hint="A folder per series, its episodes named S01E01 and so on" />
            <FolderField label="Music" value={folders.music} onChange={(v) => setFolders({ ...folders, music: v })} hint="A folder per artist or per album" />
            {!tmdbKeyGiven && (
              <label className="field">
                <span className="field-label">TMDB API key (optional)</span>
                <input value={tmdb} onChange={(e) => setTmdb(e.target.value)} spellCheck={false} autoComplete="off" className="mono" />
                <small className="muted">
                  For posters, descriptions and age ratings: free from themoviedb.org (Settings → API). Without one, titles go by their file names, with a frame from
                  each video as its picture.
                </small>
              </label>
            )}
          </>
        )}
        <AccountFields {...fields} />
        {error && <div className="form-error">{error}</div>}
        <div className="pf-setup-actions">
          <Button onClick={() => setChosen(false)}>Back</Button>
          <Button type="submit" variant="primary" loading={busy} disabled={!ready}>
            {source === "blofish" ? "Connect" : "Set up"}
          </Button>
        </div>
      </form>
    </div>
  );
}

const LIBRARY_NAME = { movie: "Movies", tv: "Series", music: "Music" } as const;
