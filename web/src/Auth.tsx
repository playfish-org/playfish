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
          Use your Playfish account.{source === "blofish" && " (From before Playfish had its own accounts: your old username and password, once.)"}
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
 * First-run setup: whether Playfish finds and downloads titles too (Blofish, built in) or only
 * plays the media folders given, the folders, and the first admin account.
 */
export function Setup({ firstAdmin, tmdbKeyGiven, downloadsTmdbKeyGiven }: { firstAdmin: boolean; tmdbKeyGiven: boolean; downloadsTmdbKeyGiven: boolean }) {
  const [mode, setMode] = useState<"local" | "builtin">("local");
  const [chosen, setChosen] = useState(false);
  const [folders, setFolders] = useState({ movie: "", tv: "", music: "" });
  const [tmdb, setTmdb] = useState("");
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [again, setAgain] = useState("");
  const libraries = (["movie", "tv", "music"] as const)
    .filter((k) => folders[k].trim())
    .map((k) => ({ name: LIBRARY_NAME[k], kind: k, folders: [folders[k].trim()] }));
  const { busy, error, submit } = useSubmit(() =>
    api.setup({ source: mode, libraries, tmdb_api_key: tmdb.trim() || undefined, username: username.trim(), password }),
  );
  const account = username.trim() && password && (!firstAdmin || again === password);
  const ready = account && libraries.length > 0;
  const fields = { firstAdmin, username, setUsername, password, setPassword, again, setAgain };
  const askTmdb = mode === "builtin" ? !downloadsTmdbKeyGiven : !tmdbKeyGiven;

  if (!chosen) {
    return (
      <div className="auth-shell">
        <div className="auth-card">
          <Brand line="Plays your movies, series and music" />
          <h1>Set up Playfish</h1>
          <p className="muted">Should Playfish also find and download new titles?</p>
          <div className="pf-modes">
            <label className={mode === "local" ? "pf-mode on" : "pf-mode"}>
              <input type="radio" name="mode" checked={mode === "local"} onChange={() => setMode("local")} />
              <span>
                <strong>Just play my media</strong>
                <span className="muted small">Playfish plays the movies, series and music in folders on this server.</span>
              </span>
            </label>
            <label className={mode === "builtin" ? "pf-mode on" : "pf-mode"}>
              <input type="radio" name="mode" checked={mode === "builtin"} onChange={() => setMode("builtin")} />
              <span>
                <strong>Find and download titles too</strong>
                <span className="muted small">
                  Playfish also finds new movies, series and music, lets people ask for them, downloads them and files them in your folders.
                </span>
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
        <h1>Your media folders</h1>
        <p className="muted">
          {mode === "builtin"
            ? "The folders on this server (as Playfish's container sees them) for your movies, series and music: what's in them already, and where new titles go. " +
              "Leave out what you don't want; you can add more later, under Admin."
            : "The folders on this server (as Playfish's container sees them) that hold your movies, series and music. Leave out what you don't have; you can add " +
              "more libraries later, under Libraries."}
        </p>
        <FolderField label="Movies" value={folders.movie} onChange={(v) => setFolders({ ...folders, movie: v })} hint="A folder per movie, or the videos themselves" />
        <FolderField label="Series" value={folders.tv} onChange={(v) => setFolders({ ...folders, tv: v })} hint="A folder per series, its episodes named S01E01 and so on" />
        <FolderField label="Music" value={folders.music} onChange={(v) => setFolders({ ...folders, music: v })} hint="A folder per artist or per album" />
        {askTmdb && (
          <label className="field">
            <span className="field-label">TMDB API key{mode === "local" && " (optional)"}</span>
            <input value={tmdb} onChange={(e) => setTmdb(e.target.value)} spellCheck={false} autoComplete="off" className="mono" />
            <small className="muted">
              {mode === "builtin"
                ? "For finding titles, with their posters and details: free from themoviedb.org (Settings → API). You can also enter it later, under Admin."
                : "For posters, descriptions and age ratings: free from themoviedb.org (Settings → API). Without one, titles go by their file names, with a frame " +
                  "from each video as its picture."}
            </small>
          </label>
        )}
        <AccountFields {...fields} />
        {error && <div className="form-error">{error}</div>}
        <div className="pf-setup-actions">
          <Button onClick={() => setChosen(false)}>Back</Button>
          <Button type="submit" variant="primary" loading={busy} disabled={!ready}>
            Set up
          </Button>
        </div>
      </form>
    </div>
  );
}

const LIBRARY_NAME = { movie: "Movies", tv: "Series", music: "Music" } as const;
