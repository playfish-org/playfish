// web/src/Auth.tsx
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Playfish's sign-in and first-run setup screens.

import { useState, type FormEvent } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Button } from "@libfish/web/components/ui";
import { api } from "./api";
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

export function Login() {
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const { busy, error, submit } = useSubmit(() => api.login(username.trim(), password));
  return (
    <div className="auth-shell">
      <form className="auth-card" onSubmit={(e) => void submit(e)}>
        <Brand line="Plays what Blofish gathers" />
        <h1>Sign in</h1>
        <p className="muted">Use your Blofish account.</p>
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

export function Setup({ suggestedUrl }: { suggestedUrl: string }) {
  const [url, setUrl] = useState(suggestedUrl);
  const [key, setKey] = useState("");
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const { busy, error, submit } = useSubmit(() => api.setup({ blofish_url: url.trim(), api_key: key.trim(), username: username.trim(), password }));
  const ready = url.trim() && key.trim() && username.trim() && password;
  return (
    <div className="auth-shell">
      <form className="auth-card" onSubmit={(e) => void submit(e)}>
        <Brand line="Plays what Blofish gathers" />
        <h1>Connect to Blofish</h1>
        <p className="muted">
          Playfish plays the library Blofish keeps. In Blofish, make a key under Settings → Users → API keys, then sign in with a Blofish admin account.
        </p>
        <label className="field">
          <span className="field-label">Blofish's address</span>
          <input value={url} onChange={(e) => setUrl(e.target.value)} spellCheck={false} placeholder="http://blofish:7979" />
        </label>
        <label className="field">
          <span className="field-label">API key</span>
          <input value={key} onChange={(e) => setKey(e.target.value)} spellCheck={false} autoComplete="off" placeholder="bfk_…" className="mono" />
        </label>
        <label className="field">
          <span className="field-label">Admin username</span>
          <input autoComplete="username" value={username} onChange={(e) => setUsername(e.target.value)} />
        </label>
        <label className="field">
          <span className="field-label">Password</span>
          <input type="password" autoComplete="current-password" value={password} onChange={(e) => setPassword(e.target.value)} />
        </label>
        {error && <div className="form-error">{error}</div>}
        <Button type="submit" variant="primary" loading={busy} className="btn-block" disabled={!ready}>
          Connect
        </Button>
      </form>
    </div>
  );
}
