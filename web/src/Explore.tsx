// web/src/Explore.tsx
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Discover (Blofish's) and Requests, and Blofish's admin pages, through Playfish's pass-through.

// Blofish's pages come from libfish (web/blofish) and call Blofish through /api/blofish, which
// Playfish passes on for the person signed in (and leaves out what they may not watch). They sit
// under /blofish/…, with a cache of their own: their lists have the same names as Playfish's.

import { lazy, Suspense } from "react";
import { Link, Navigate, Route, Routes } from "react-router";
import { QueryClient, QueryClientProvider, useQuery } from "@tanstack/react-query";
import { Badge, EmptyState, ErrorState, Loading, PageHeader, Poster, Progress } from "@libfish/web/components/ui";
import { Icons } from "@libfish/web/components/icons";
import { formatEta, formatPercent, formatSpeed, titleYear } from "@libfish/web/lib/format";
import type { RequestDownload, RequestProgress } from "@libfish/web/api/types";
import { api as blofish, ApiError, setApiBase } from "@libfish/web/blofish/api/client";
import { setHost, setRouteBase } from "@libfish/web/blofish/lib/router";
import { AuthProvider } from "@libfish/web/blofish/lib/auth";
import { ToastProvider } from "@libfish/web/blofish/lib/toast";
import Discover from "@libfish/web/blofish/pages/Discover";
import DiscoverDetailPage from "@libfish/web/blofish/pages/DiscoverDetail";
import DiscoverArtistPage from "@libfish/web/blofish/pages/DiscoverMusic";
import Requests from "@libfish/web/blofish/pages/Requests";
import NotFound from "@libfish/web/blofish/pages/NotFound";
import type { User } from "./api";

setApiBase("/api/blofish");
setRouteBase("/blofish");
// A title that's in the library opens to Play (and, for admins, to Blofish's page for it too).
setHost({ libraryPages: true, watch: (kind, id) => (kind === "movie" ? `/movie/${id}` : `/series/${id}`) });

// Blofish's admin pages: fetched when an admin first opens one.
const BlofishAdmin = lazy(() => import("./BlofishAdmin"));

/** Where Explore is (App.tsx has it too, so the menu doesn't load this file). */
const EXPLORE_PATH = "/blofish/discover";

const queries = new QueryClient({
  defaultOptions: {
    queries: {
      staleTime: 15_000,
      refetchOnWindowFocus: false,
      retry: (count, err) => !(err instanceof ApiError && err.status >= 400 && err.status < 500) && count < 2,
    },
  },
});

/** Blofish's pages, for this person (the routes under /blofish/). */
export default function BlofishPages({ user }: { user: User }) {
  return (
    <QueryClientProvider client={queries}>
      <ToastProvider>
        <AsBlofishUser user={user} />
      </ToastProvider>
    </QueryClientProvider>
  );
}

function AsBlofishUser({ user }: { user: User }) {
  // (The Blofish user Playfish acts as: the pages tell their own requests by its id.)
  const me = useQuery({ queryKey: ["me", user.account_id, user.role], queryFn: blofish.auth.me, staleTime: Infinity });
  if (me.isPending) return <Loading />;
  if (me.isError) return <ErrorState error={me.error} retry={() => void me.refetch()} />;
  return (
    <AuthProvider value={{ user: me.data, isAdmin: me.data.role === "admin", logout: () => undefined }}>
      <Routes>
        {user.explore && <Route path="discover" element={<Discover />} />}
        {user.explore && <Route path="discover/music/:mbid" element={<DiscoverArtistPage />} />}
        {user.explore && <Route path="discover/:mediaType/:tmdbId" element={<DiscoverDetailPage />} />}
        {user.explore && <Route path="requests" element={<Requests />} />}
        {user.downloads && <Route path="downloads" element={<Downloads user={user} />} />}
        {/* Admins: Blofish's admin pages. Others, somewhere else under /blofish/: their own part of it. */}
        <Route
          path="*"
          element={
            user.role === "admin" ? (
              <Suspense fallback={<Loading />}>
                <BlofishAdmin />
              </Suspense>
            ) : user.explore ? (
              <NotFound />
            ) : (
              <Navigate to="/blofish/downloads" replace />
            )
          }
        />
      </Routes>
    </AuthProvider>
  );
}

// ------------------------------------------------------------------ Downloads

/** Where a request's title is watched in Playfish, once it's there. */
function watchPath(r: RequestProgress): string | null {
  if (r.status !== "available") return null;
  if (r.movie_id !== null) return `/movie/${r.movie_id}`;
  if (r.series_id !== null) return `/series/${r.series_id}`;
  if (r.artist_id !== null) return `/artist/${r.artist_id}`;
  return null;
}

/** The person's requests on their way (admins: everyone's), each download's progress, and Play once ready. */
function Downloads({ user }: { user: User }) {
  const q = useQuery({
    queryKey: ["request-downloads"],
    queryFn: () => blofish.requests.downloads(),
    // Live while something's on its way.
    refetchInterval: (q) => (q.state.data?.some((r) => r.status === "approved") ? 5000 : 30_000),
  });
  const admin = user.role === "admin";
  return (
    <div className="page">
      <PageHeader title="Requests" subtitle={admin ? "Everyone's requests, on their way" : "What you asked for, on its way"} />
      {q.isPending ? (
        <Loading />
      ) : q.isError ? (
        <ErrorState error={q.error} retry={() => void q.refetch()} />
      ) : q.data.length === 0 ? (
        <EmptyState
          title="Nothing on its way"
          hint={user.explore ? "Find something in Discover and request it: it shows here while it downloads." : "Requests show here while they download."}
          action={
            user.explore ? (
              <Link className="btn btn-primary" to={EXPLORE_PATH}>
                Discover
              </Link>
            ) : undefined
          }
        />
      ) : (
        <ul className="pf-downloads">
          {q.data.map((r) => (
            <DownloadRow key={r.id} r={r} showWho={admin} explore={user.explore} />
          ))}
        </ul>
      )}
    </div>
  );
}

const STATUS: Record<RequestDownload["status"], string> = { queued: "Queued", downloading: "Downloading", importing: "Adding to the library", failed: "Failed" };

function DownloadRow({ r, showWho, explore }: { r: RequestProgress; showWho: boolean; explore: boolean }) {
  const play = watchPath(r);
  const detail = r.media_type === "music" ? `/blofish/discover/music/${r.mbid}` : `/blofish/discover/${r.media_type}/${r.tmdb_id}`;
  const title = titleYear(r.title, r.year);
  return (
    <li className="pf-download">
      <Poster url={r.poster_url} title={r.title} width={160} kind={r.media_type} className="pf-download-poster" />
      <div className="pf-download-body">
        <div className="pf-download-head">
          {play || explore ? (
            // (Ready: Playfish's own page for it; on its way: Explore's.)
            <Link to={play ?? detail} className="pf-download-title">
              {title}
            </Link>
          ) : (
            <span className="pf-download-title" tabIndex={0}>
              {title}
            </span>
          )}
          {showWho && <span className="muted small">for {r.user.username}</span>}
          {/* (On the title's line: Right from the title reaches it with the remote.) */}
          {play && (
            <Link className="btn btn-primary btn-sm pf-download-play" to={play}>
              {Icons.play} Play
            </Link>
          )}
        </div>
        {r.status === "available" ? (
          <div className="pf-download-line">
            <Badge tone="good">Ready to play</Badge>
          </div>
        ) : r.status === "pending" ? (
          <div className="pf-download-line">
            <Badge tone="warn">Waiting for approval</Badge>
          </div>
        ) : r.status === "declined" ? (
          <div className="pf-download-line">
            <Badge tone="bad">Declined</Badge>
          </div>
        ) : r.downloads.length === 0 ? (
          <div className="pf-download-line">
            <Badge tone="info">Looking for a download</Badge>
          </div>
        ) : (
          r.downloads.map((d, i) => (
            <div className="pf-download-progress" key={i}>
              <div className="pf-download-line small">
                <span>{d.media_title}</span>
                <span className="muted">
                  {STATUS[d.status] ?? d.status}
                  {d.status === "downloading" && ` · ${formatPercent(d.progress)}`}
                  {d.status === "downloading" && d.download_rate > 0 && ` · ${formatSpeed(d.download_rate)}`}
                  {d.status === "downloading" && d.eta !== null && ` · ${formatEta(d.eta)} left`}
                </span>
              </div>
              {d.status === "failed" ? <p className="form-error small">{d.error ?? "The download failed: Blofish looks for another."}</p> : <Progress value={d.progress} tone={d.status === "importing" ? "good" : undefined} />}
            </div>
          ))
        )}
      </div>
    </li>
  );
}
