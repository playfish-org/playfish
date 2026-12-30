// web/src/blofish.tsx
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Blofish's pages and buttons in Playfish: where they call Blofish, and the cache they keep.

// Blofish's pages and buttons come from libfish (web/blofish) and call Blofish through
// /api/blofish, which Playfish passes on for the person signed in (and leaves out what they may not
// watch). They sit under /blofish/…, with a cache of their own: their lists have the same names as
// Playfish's. Only imported by files fetched when first needed (Explore.tsx, LibraryAdmin.tsx).

import type { ReactNode } from "react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { ApiError, setApiBase } from "@libfish/web/blofish/api/client";
import { setHost, setRouteBase } from "@libfish/web/blofish/lib/router";
import { ToastProvider } from "@libfish/web/blofish/lib/toast";

setApiBase("/api/blofish");
setRouteBase("/blofish");
// A title that's in the library opens to Play (and, for admins, to Blofish's page for it too).
setHost({ libraryPages: true, watch: (kind, id) => (kind === "movie" ? `/movie/${id}` : `/series/${id}`) });

const queries = new QueryClient({
  defaultOptions: {
    queries: {
      staleTime: 15_000,
      refetchOnWindowFocus: false,
      retry: (count, err) => !(err instanceof ApiError && err.status >= 400 && err.status < 500) && count < 2,
    },
  },
});

/** Around anything of Blofish's: its cache and its toasts. */
export function BlofishScope({ children }: { children: ReactNode }) {
  return (
    <QueryClientProvider client={queries}>
      <ToastProvider>{children}</ToastProvider>
    </QueryClientProvider>
  );
}
