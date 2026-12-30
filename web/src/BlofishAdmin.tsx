// web/src/BlofishAdmin.tsx
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Blofish's admin pages in Playfish's Admin: approvals, wanted, activity, indexers, settings.

// The pages are Blofish's own (libfish web/blofish), under /blofish/…; Explore.tsx sets them up
// (their API through /api/blofish, their own cache, who's signed in). Fetched only when an admin
// first opens one. Activity and Torrents get a row of tabs above them.
//
// The library itself is Playfish's own library pages (with Blofish's buttons for admins:
// LibraryAdmin.tsx). From here: books and audiobooks (which Playfish doesn't play), adding a title,
// and each title's page in Blofish (Manage in Blofish on Playfish's).

import type { ReactNode } from "react";
import { Navigate, NavLink, Route, Routes, useParams } from "react-router";
import { Loading } from "@libfish/web/components/ui";
import { at } from "@libfish/web/blofish/lib/router";
import { useLibraries } from "@libfish/web/blofish/lib/libraries";
import MovieDetail from "@libfish/web/blofish/pages/MovieDetail";
import AddMedia from "@libfish/web/blofish/pages/AddMedia";
import { LibraryPage } from "@libfish/web/blofish/pages/Libraries";
import SeriesDetailPage from "@libfish/web/blofish/pages/SeriesDetail";
import ArtistDetailPage from "@libfish/web/blofish/pages/ArtistDetail";
import AlbumDetailPage from "@libfish/web/blofish/pages/AlbumDetail";
import AuthorDetailPage from "@libfish/web/blofish/pages/AuthorDetail";
import BookDetailPage from "@libfish/web/blofish/pages/BookDetail";
import Wanted from "@libfish/web/blofish/pages/Wanted";
import Activity from "@libfish/web/blofish/pages/Activity";
import Torrents from "@libfish/web/blofish/pages/Torrents";
import Indexers from "@libfish/web/blofish/pages/Indexers";
import ManualSearch from "@libfish/web/blofish/pages/ManualSearch";
import SettingsPage from "@libfish/web/blofish/pages/Settings";
import SystemPage from "@libfish/web/blofish/pages/System";
import NotFound from "@libfish/web/blofish/pages/NotFound";

/** Blofish's admin pages (the routes under /blofish/ that aren't Discover's). */
export default function BlofishAdmin() {
  return (
    <Routes>
      <Route path="library/:slug" element={<BooksOrPlayfish />} />
      <Route path="library/:slug/add" element={<LibraryPage add />} />
      <Route path="wanted" element={<Wanted />} />
      {/* (Blofish's pages go here after deleting a title: Playfish's Home instead.) */}
      <Route path="library" element={<Navigate to="/" replace />} />
      <Route path="movies" element={<Navigate to="/" replace />} />
      <Route path="tv" element={<Navigate to="/" replace />} />
      <Route path="movies/add" element={<AddMedia kind="movie" />} />
      <Route path="movies/:id" element={<MovieDetail />} />
      <Route path="tv/add" element={<AddMedia kind="tv" />} />
      <Route path="tv/:id" element={<SeriesDetailPage />} />
      <Route path="music/artist/:id" element={<ArtistDetailPage />} />
      <Route path="music/album/:id" element={<AlbumDetailPage />} />
      <Route path="books/author/:id" element={<AuthorDetailPage />} />
      <Route path="books/:id" element={<BookDetailPage />} />
      <Route path="activity" element={<DownloadTabs><Activity /></DownloadTabs>} />
      <Route path="torrents" element={<DownloadTabs><Torrents /></DownloadTabs>} />
      <Route path="indexers" element={<Indexers />} />
      <Route path="indexers/search" element={<ManualSearch />} />
      <Route path="settings" element={<Navigate to={at("/settings/general")} replace />} />
      <Route path="settings/:tab" element={<SettingsPage />} />
      <Route path="system" element={<SystemPage />} />
      <Route path="*" element={<NotFound />} />
    </Routes>
  );
}

/** A row of tabs: pages that belong together. */
function Tabs({ tabs, children }: { tabs: { to: string; label: string }[]; children: ReactNode }) {
  return (
    <>
      <nav className="tabs pf-blofish-tabs" aria-label="Pages">
        {tabs.map((t) => (
          <NavLink key={t.to} to={t.to} className={({ isActive }) => (isActive ? "tab active" : "tab")}>
            {t.label}
          </NavLink>
        ))}
      </nav>
      {children}
    </>
  );
}

/** A library's page: Blofish's for books and audiobooks (Playfish doesn't play them), else
 *  Playfish's own (where admins have Blofish's buttons). */
function BooksOrPlayfish() {
  const { slug } = useParams();
  const libs = useLibraries();
  if (libs.isPending) return <Loading />;
  const lib = libs.data?.find((l) => l.slug === slug);
  if (lib && (lib.kind === "book" || lib.kind === "audiobook")) return <LibraryPage />;
  return <Navigate to={`/library/${slug}`} replace />;
}

function DownloadTabs({ children }: { children: ReactNode }) {
  return (
    <Tabs
      tabs={[
        { to: at("/activity"), label: "Activity" },
        { to: at("/torrents"), label: "Torrents" },
      ]}
    >
      {children}
    </Tabs>
  );
}
