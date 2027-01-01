// web/src/App.tsx
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Playfish's web app shell: sign-in gate, routes and the menu.

import { lazy, Suspense, useEffect, useState, type ReactNode } from "react";
import { NavLink, Navigate, Outlet, Route, Routes, useLocation } from "react-router";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Icons } from "@libfish/web/components/icons";
import { Loading } from "@libfish/web/components/ui";
import { api, type User } from "./api";
import { Login, Setup } from "./Auth";
import Home from "./Home";
import LibraryPage from "./LibraryPage";
import MoviePage from "./MoviePage";
import SeriesPage from "./SeriesPage";
import { AlbumPage, ArtistPage } from "./MusicPages";
import { AudiobookPage, AudiobookSeriesPage } from "./AudiobookPage";
import Player from "./Player";
import PreferencesPage from "./PreferencesPage";
import { PlaylistPage, PlaylistsPage, WatchlistPage } from "./ListsPages";
import SearchPage from "./SearchPage";
import { Avatar, ProfilePicker, ProfilesPage } from "./Profiles";
import { Popover } from "./actions";
import { PlayfishMark, playable, STATUS_KEY } from "./shared";
import { bringBack, forget } from "./keep";
import About, { LaunchUpdate, openAbout, useAboutOpen } from "./About";

// The admin's pages, fetched when first opened (most people never do).
const SettingsPage = lazy(() => import("./SettingsPage"));
const UsersPage = lazy(() => import("./AdminPages").then((m) => ({ default: m.UsersPage })));
const LibrariesPage = lazy(() => import("./AdminPages").then((m) => ({ default: m.LibrariesPage })));
const NowPlayingPage = lazy(() => import("./AdminPages").then((m) => ({ default: m.NowPlayingPage })));
// Explore and Downloads: Blofish's pages (fetched when first opened).
const BlofishPages = lazy(() => import("./Explore"));
// Live TV (fetched when first opened).
const LiveGuide = lazy(() => import("./LiveTv").then((m) => ({ default: m.LiveGuide })));
const LivePlayer = lazy(() => import("./LiveTv").then((m) => ({ default: m.LivePlayer })));
const RecordingsPage = lazy(() => import("./LiveTv").then((m) => ({ default: m.RecordingsPage })));
const LiveReminders = lazy(() => import("./LiveTv").then((m) => ({ default: m.LiveReminders })));
const EXPLORE_PATH = "/blofish/discover";
const DOWNLOADS_PATH = "/blofish/downloads";

export default function App() {
  const status = useQuery({ queryKey: STATUS_KEY, queryFn: api.status, staleTime: Infinity });
  // What this profile saw last time, put back before Home is first drawn (keep.ts).
  const qc = useQueryClient();
  const userId = status.data?.user && !status.data.needs_profile ? status.data.user.user_id : undefined;
  const [back, setBack] = useState<number | null>(null);
  useEffect(() => {
    if (userId === undefined) return;
    let live = true;
    void bringBack(qc, userId).then(() => live && setBack(userId));
    return () => {
      live = false;
    };
  }, [qc, userId]);
  if (status.isPending) return <Loading />;
  if (status.isError) return <div className="auth-shell"><div className="auth-card"><h1>Playfish can't start</h1><p className="muted">{String(status.error)}</p></div></div>;
  const s = status.data;
  if (!s.configured) return <Setup firstAdmin={!s.has_accounts} tmdbKeyGiven={s.tmdb_key_given} downloadsTmdbKeyGiven={s.downloads_tmdb_key_given} />;
  if (!s.user) return <Login source={s.source} />;
  if (s.needs_profile) return <ProfilePicker />;
  if (back !== s.user.user_id) return null; // (a moment: the database answers in milliseconds)
  // Explore and Downloads come with a Blofish.
  const blofish = s.source === "blofish";
  return (
    <>
      {/* A reminder's pop-up, on any page (Live TV). */}
      {s.live_tv && (
        <Suspense fallback={null}>
          <LiveReminders />
        </Suspense>
      )}
    <Routes>
      <Route path="/who" element={<ProfilePicker />} />
      <Route path="/play/:kind/:id" element={<Player />} />
      {s.live_tv && (
        <Route
          path="/live/:id"
          element={
            <Suspense fallback={<Loading />}>
              <LivePlayer />
            </Suspense>
          }
        />
      )}
      <Route element={<Layout user={s.user} blofish={blofish} liveTv={s.live_tv} />}>
        <Route index element={<Home />} />
        <Route path="/library/:slug" element={<LibraryPage />} />
        {s.live_tv && <Route path="/live" element={<LiveGuide />} />}
        {s.live_tv && <Route path="/live/recordings" element={<RecordingsPage />} />}
        <Route path="/movie/:id" element={<MoviePage />} />
        <Route path="/series/:id" element={<SeriesPage />} />
        <Route path="/artist/:id" element={<ArtistPage />} />
        <Route path="/album/:id" element={<AlbumPage />} />
        <Route path="/audiobook/:id" element={<AudiobookPage />} />
        <Route path="/audiobooks/series/:name" element={<AudiobookSeriesPage />} />
        <Route path="/preferences" element={<PreferencesPage />} />
        {s.user.main && <Route path="/profiles" element={<ProfilesPage />} />}
        <Route path="/watchlist" element={<WatchlistPage />} />
        <Route path="/search" element={<SearchPage />} />
        <Route path="/playlists" element={<PlaylistsPage />} />
        <Route path="/playlist/:id" element={<PlaylistPage />} />
        {blofish && (s.user.explore || s.user.downloads) && <Route path="/blofish/*" element={<BlofishPages user={s.user} />} />}
        {s.user.role === "admin" && <Route path="/settings" element={<SettingsPage />} />}
        {s.user.role === "admin" && <Route path="/admin/users" element={<UsersPage />} />}
        {s.user.role === "admin" && <Route path="/admin/playing" element={<NowPlayingPage />} />}
        {s.user.role === "admin" && <Route path="/admin/libraries" element={<LibrariesPage />} />}
        <Route path="*" element={<Navigate to="/" replace />} />
      </Route>
    </Routes>
    </>
  );
}

/** Preferences' icon: sliders. */
const SLIDERS = (
  <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" aria-hidden>
    <path d="M4 6h10M18 6h2M4 12h4M12 12h8M4 18h12M20 18h0" />
    <circle cx="16" cy="6" r="2" />
    <circle cx="10" cy="12" r="2" />
    <circle cx="18" cy="18" r="2" />
  </svg>
);

/** Blofish's admin pages, in the menu: each entry, and the pages it's the menu's place for. */
const BLOFISH_ADMIN: { to: string; label: string; icon: ReactNode; at: RegExp }[] = [
  { to: "/blofish/requests", label: "Approvals", icon: Icons.requests, at: /^\/blofish\/requests/ },
  { to: "/blofish/wanted", label: "Wanted", icon: Icons.wanted, at: /^\/blofish\/wanted(\/|$)/ },
  { to: "/blofish/activity", label: "Activity", icon: Icons.activity, at: /^\/blofish\/(activity|torrents)(\/|$)/ },
  { to: "/blofish/indexers", label: "Indexers", icon: Icons.indexers, at: /^\/blofish\/indexers(\/|$)/ },
  { to: "/blofish/settings", label: "Download settings", icon: Icons.settings, at: /^\/blofish\/settings(\/|$)/ },
  { to: "/blofish/system", label: "Services", icon: Icons.system, at: /^\/blofish\/system(\/|$)/ },
];

const KIND_ICON: Record<string, ReactNode> = { movie: Icons.movies, tv: Icons.tv, music: Icons.music, audiobook: Icons.headphones };

function Layout({ user, blofish, liveTv }: { user: User; blofish: boolean; liveTv: boolean }) {
  const [open, setOpen] = useState(false);
  const [about, closeAbout] = useAboutOpen();
  const qc = useQueryClient();
  const location = useLocation();
  // Asked again every few seconds while empty (Playfish may still be loading the library).
  const libraries = useQuery({ queryKey: ["libraries"], queryFn: api.libraries, refetchInterval: (q) => (q.state.data?.length ? false : 3000) });
  // (A library with no folder yet has nothing in it, so it isn't in the menu until it has one.)
  const withFolders = (libraries.data ?? []).filter((l) => l.root_folders.length > 0);
  const shown = withFolders.filter((l) => playable(l.kind));
  // Books (Playfish doesn't read them): Blofish's pages for them, for its admins.
  const books = blofish && user.role === "admin" ? withFolders.filter((l) => l.kind === "book") : [];
  const signOut = async () => {
    await api.logout();
    qc.clear();
    await forget();
    window.location.assign("/");
  };
  return (
    <div className={open ? "shell nav-open" : "shell"}>
      <header className="topbar">
        <button className="icon-btn" onClick={() => setOpen((o) => !o)} aria-label="Toggle navigation">
          {Icons.menu}
        </button>
        <NavLink to="/" className="brand">
          <PlayfishMark size={26} />
          <span className="brand-name">Playfish</span>
        </NavLink>
      </header>
      <div className="scrim" onClick={() => setOpen(false)} />
      <nav className="sidebar" aria-label="Main" onClick={(e) => (e.target as HTMLElement).closest("a") && setOpen(false)}>
        <NavLink to="/" className="brand sidebar-brand">
          <PlayfishMark size={32} />
          <span className="brand-name">Playfish</span>
        </NavLink>
        <div className="nav-sections">
          <div className="nav-section">
            <NavLink to="/" end className={({ isActive }) => (isActive ? "nav-link active" : "nav-link")}>
              {Icons.discover}
              <span>Home</span>
            </NavLink>
            {liveTv && (
              <NavLink to="/live" end className={({ isActive }) => (isActive ? "nav-link active" : "nav-link")}>
                {Icons.live}
                <span>Live TV</span>
              </NavLink>
            )}
            {blofish && user.explore && (
              <NavLink to={EXPLORE_PATH} className={() => (location.pathname.startsWith("/blofish/discover") ? "nav-link active" : "nav-link")}>
                {Icons.search}
                <span>Discover</span>
              </NavLink>
            )}
            {blofish && user.downloads && (
              <NavLink to={DOWNLOADS_PATH} className={({ isActive }) => (isActive ? "nav-link active" : "nav-link")}>
                {Icons.download}
                <span>Requests</span>
              </NavLink>
            )}
          </div>
          <div className="nav-section pf-libs">
            <div className="nav-title">Libraries</div>
            {/* On a TV, while the menu is a strip of icons: one icon for all the libraries. */}
            <span className="nav-link pf-libs-icon" aria-hidden>
              {Icons.grid}
            </span>
            {shown.map((l) => (
              <NavLink key={l.id} to={`/library/${l.slug}`} className={({ isActive }) => (isActive ? "nav-link active" : "nav-link")}>
                {(Icons as Record<string, ReactNode>)[l.icon] ?? KIND_ICON[l.kind] ?? Icons.movies}
                <span>{l.name}</span>
              </NavLink>
            ))}
            {books.map((l) => (
              <NavLink key={l.id} to={`/blofish/library/${l.slug}`} className={({ isActive }) => (isActive ? "nav-link active" : "nav-link")}>
                {(Icons as Record<string, ReactNode>)[l.icon] ?? Icons.book}
                <span>{l.name}</span>
              </NavLink>
            ))}
          </div>
          <div className="nav-section">
            <div className="nav-title">You</div>
            <NavLink to="/watchlist" className={({ isActive }) => (isActive ? "nav-link active" : "nav-link")}>
              {Icons.star}
              <span>Watchlist</span>
            </NavLink>
            <NavLink to="/playlists" className={({ isActive }) => (isActive ? "nav-link active" : "nav-link")}>
              {Icons.list}
              <span>Playlists</span>
            </NavLink>
            <NavLink to="/preferences" className={({ isActive }) => (isActive ? "nav-link active" : "nav-link")}>
              {SLIDERS}
              <span>Preferences</span>
            </NavLink>
          </div>
          {user.role === "admin" && blofish && (
            <div className="nav-section">
              <div className="nav-title">Downloads</div>
              {BLOFISH_ADMIN.map((e) => (
                <NavLink key={e.to} to={e.to} className={() => (e.at.test(location.pathname) ? "nav-link active" : "nav-link")}>
                  {e.icon}
                  <span>{e.label}</span>
                </NavLink>
              ))}
            </div>
          )}
          {user.role === "admin" && (
            <div className="nav-section">
              <div className="nav-title">Admin</div>
              <NavLink to="/admin/playing" className={({ isActive }) => (isActive ? "nav-link active" : "nav-link")}>
                {Icons.pulse}
                <span>Now playing</span>
              </NavLink>
              <NavLink to="/admin/users" className={({ isActive }) => (isActive ? "nav-link active" : "nav-link")}>
                {Icons.user}
                <span>Users</span>
              </NavLink>
              <NavLink to="/admin/libraries" className={({ isActive }) => (isActive ? "nav-link active" : "nav-link")}>
                {Icons.grid}
                <span>Libraries</span>
              </NavLink>
              <NavLink to="/settings" className={({ isActive }) => (isActive ? "nav-link active" : "nav-link")}>
                {Icons.settings}
                <span>Settings</span>
              </NavLink>
            </div>
          )}
        </div>
        <div className="sidebar-foot">
          <Popover
            className="pf-whoami"
            title="Profiles and signing out"
            label={
              <>
                <Avatar name={user.username} color={user.color} size={32} />
                <span>
                  <span className="whoami-name">{user.username}</span>
                  <span className="muted small">{user.main ? user.account_role : `on ${user.account_name}'s account`}</span>
                </span>
              </>
            }
          >
            {(close) => (
              <>
                <NavLink to="/who" onClick={close}>
                  Switch profile
                </NavLink>
                {user.main && (
                  <NavLink to="/profiles" onClick={close}>
                    Manage profiles
                  </NavLink>
                )}
                <button
                  onClick={() => {
                    close();
                    openAbout();
                  }}
                >
                  About Playfish
                </button>
                <button onClick={() => void signOut()}>Sign out</button>
              </>
            )}
          </Popover>
        </div>
      </nav>
      <main className="content">
        {/* (Keyed by the page: each fades in, with animations on.) */}
        <div className="pf-page" key={location.pathname}>
          <Suspense fallback={<Loading />}>
            <Outlet />
          </Suspense>
        </div>
      </main>
      {about ? <About onClose={closeAbout} /> : <LaunchUpdate paused={location.pathname.startsWith("/play/")} />}
    </div>
  );
}
