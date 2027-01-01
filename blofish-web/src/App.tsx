// web/src/App.tsx
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Blofish's own web app: first setup, sign-in, and the way to Playfish.

// People use Blofish through Playfish: its Discover, Requests and admin pages are Blofish's (libfish
// web/blofish), shown by Playfish. Blofish's own page is only first setup, sign-in, and then a
// link to Playfish; admins also make Playfish's key here and say where Playfish is.

import { useEffect } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { api, setUnauthorizedHandler } from "@libfish/web/blofish/api/client";
import type { AuthStatus } from "@libfish/web/api/types";
import { AUTH_KEY } from "@libfish/web/blofish/lib/auth";
import { ErrorState, Loading } from "@libfish/web/components/ui";
import AuthPage from "./pages/AuthPage";
import Home from "./pages/Home";

export default function App() {
  const qc = useQueryClient();
  const status = useQuery({ queryKey: AUTH_KEY, queryFn: api.auth.status, staleTime: Infinity });

  useEffect(() => {
    setUnauthorizedHandler(() => {
      qc.setQueryData<AuthStatus>(AUTH_KEY, (s) => (s ? { ...s, user: null } : s));
    });
    return () => setUnauthorizedHandler(null);
  }, [qc]);

  if (status.isPending) return <Loading label="Opening a hundred eyes…" />;
  if (status.isError)
    return (
      <div className="auth-shell">
        <ErrorState error={status.error} retry={() => void status.refetch()} />
      </div>
    );
  const { setup_required, user } = status.data;
  if (setup_required || !user) return <AuthPage setup={setup_required} />;
  return <Home user={user} playfishUrl={status.data.playfish_url ?? null} />;
}
