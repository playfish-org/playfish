// web/src/pages/Home.tsx
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// After signing in: the way to Playfish, and for admins Playfish's key and address.

import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { api } from "@libfish/web/blofish/api/client";
import type { AuthStatus, User } from "@libfish/web/api/types";
import { AUTH_KEY } from "@libfish/web/blofish/lib/auth";
import { ApiKeysPanel } from "@libfish/web/blofish/components/ApiKeys";
import { BlofishMark } from "@libfish/web/components/icons";
import { Button, Field } from "@libfish/web/components/ui";
import { PAGE_BUILD, PAGE_VERSION } from "@libfish/web/components/About";
import { errorMessage } from "@libfish/web/lib/format";

export default function Home({ user, playfishUrl }: { user: User; playfishUrl: string | null }) {
  const qc = useQueryClient();
  const admin = user.role === "admin";
  const signOut = () => {
    void api.auth.logout().finally(() => {
      qc.setQueryData<AuthStatus>(AUTH_KEY, { setup_required: false, user: null });
    });
  };
  return (
    <div className="auth-shell">
      <div className={admin ? "auth-card bf-home bf-home-admin" : "auth-card bf-home"}>
        <div className="auth-brand">
          <BlofishMark size={56} />
          <div>
            <div className="brand-name">Blofish</div>
            <div className="muted small">
              Signed in as {user.username} ·{" "}
              <button type="button" className="link-btn" onClick={signOut}>
                Sign out
              </button>
            </div>
          </div>
        </div>
        <h1>Blofish works behind Playfish</h1>
        <p className="muted">
          Finding titles, requests, downloads{admin && ", the library and Blofish's settings"} are all in Playfish now, signed in with your Playfish account.
        </p>
        {playfishUrl ? (
          <a className="btn btn-primary btn-block" href={playfishUrl}>
            Open Playfish
          </a>
        ) : (
          <p className="muted small">{admin ? "Say where Playfish is (below) for a link to it here." : "Ask whoever runs Blofish for Playfish's address."}</p>
        )}
        {admin && <PlayfishAddress current={playfishUrl ?? ""} />}
        {admin && (
          <>
            <h2 className="bf-home-head">Connecting Playfish</h2>
            <p className="muted small">
              Playfish needs a service key: make one here (New key), and give it to Playfish when you set it up, or under its Admin → Libraries → Change key.
            </p>
            <ApiKeysPanel />
          </>
        )}
        <p className="muted small bf-home-version">
          Blofish {PAGE_VERSION} ({PAGE_BUILD})
        </p>
      </div>
    </div>
  );
}

/** Where Playfish is: a setting of Blofish's, for the link above. */
function PlayfishAddress({ current }: { current: string }) {
  const qc = useQueryClient();
  const settings = useQuery({ queryKey: ["settings"], queryFn: api.settings.get });
  const [url, setUrl] = useState(current);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const save = async () => {
    if (!settings.data) return;
    setBusy(true);
    setError(null);
    try {
      await api.settings.save({ ...settings.data, playfish_url: url.trim() });
      await qc.invalidateQueries({ queryKey: AUTH_KEY });
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <form
      className="bf-home-form"
      onSubmit={(e) => {
        e.preventDefault();
        void save();
      }}
    >
      <Field label="Playfish's address" hint="Where people open Playfish, e.g. http://nas:7980. Blofish takes Playfish's service key only from this address.">
        <div className="input-row">
          <input value={url} onChange={(e) => setUrl(e.target.value)} inputMode="url" placeholder="http://nas:7980" />
          <Button type="submit" loading={busy} disabled={!settings.data || url.trim() === current}>
            Save
          </Button>
        </div>
      </Field>
      {error && <div className="form-error">{error}</div>}
    </form>
  );
}
