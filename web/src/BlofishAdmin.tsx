// web/src/BlofishAdmin.tsx
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Blofish's admin pages in Playfish's Admin: approvals, the library, activity, indexers, settings.

// The pages are Blofish's own (libfish web/blofish), under /blofish/…; Explore.tsx sets them up
// (their API through /api/blofish, their own cache, who's signed in). Fetched only when an admin
// first opens one. Pages that belong together get a row of tabs above them.

import type { ReactNode } from "react";
import { Navigate, NavLink, Route, Routes } from "react-router";
import { Loading } from "@libfish/web/components/ui";
import { at } from "@libfish/web/blofish/lib/router";
import { libraryPath, useLibraries, visibleLibraries } from "@libfish/web/blofish/lib/libraries";
import Movies from "@libfish/web/blofish/pages/Movies";
import MovieDetail from "@libfish/web/blofish/pages/MovieDetail";
import AddMedia from "@libfish/web/blofish/pages/AddMedia";
import { LibraryPage } from "@libfish/web/blofish/pages/Libraries";
import SeriesList from "@libfish/web/blofish/pages/SeriesList";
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
      <Route path="library" element={<FirstLibrary />} />
      <Route path="library/:slug" element={<LibraryTabs><LibraryPage /></LibraryTabs>} />
      <Route path="library/:slug/add" element={<LibraryPage add />} />
      <Route path="wanted" element={<LibraryTabs><Wanted /></LibraryTabs>} />
      <Route path="movies" element={<Movies />} />
      <Route path="movies/add" element={<AddMedia kind="movie" />} />
      <Route path="movies/:id" element={<MovieDetail />} />
      <Route path="tv" element={<SeriesList />} />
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

/** Blofish's libraries (as its own menu lists them) and Wanted. */
function LibraryTabs({ children }: { children: ReactNode }) {
  const libs = useLibraries();
  const tabs = [...visibleLibraries(libs.data ?? []).map((l) => ({ to: at(libraryPath(l)), label: l.name })), { to: at("/wanted"), label: "Wanted" }];
  return <Tabs tabs={tabs}>{children}</Tabs>;
}

/** The first of Blofish's libraries. */
function FirstLibrary() {
  const libs = useLibraries();
  if (libs.isPending) return <Loading />;
  const first = visibleLibraries(libs.data ?? [])[0];
  return <Navigate to={at(first ? libraryPath(first) : "/wanted")} replace />;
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
