// web/src/LibraryPage.tsx
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// A library's page: its films, series or artists as a grid, with search and sorting.

import { lazy, Suspense, useState, type ReactNode } from "react";
import { useParams } from "react-router";
import { useQuery } from "@tanstack/react-query";
import type { Artist, Library, Movie, Series } from "@libfish/web/api/types";
import { EmptyState, Loading, PageHeader, SearchInput } from "@libfish/web/components/ui";
import { decade, languageName, ListControls, titleSort, useListView, type ListConfig } from "@libfish/web/lib/listView";
import { api, type Progress } from "./api";
import { ArtistCard, MovieCard, SeriesCard, progressOf, useBlofishAdmin, useProgress, watchedEpisodes } from "./shared";
import { useRatings } from "./actions";
import { VirtualGrid } from "./VirtualGrid";

// Blofish's buttons for admins (scan folders, duplicates, rename files, add): fetched when needed.
const LibraryAdmin = lazy(() => import("./LibraryAdmin"));

/** The page's buttons: Blofish's for its admins, then the search. */
function Actions({ lib, search }: { lib: Library; search: ReactNode }) {
  const admin = useBlofishAdmin();
  return (
    <>
      {admin && (
        <Suspense fallback={null}>
          <LibraryAdmin library={lib} />
        </Suspense>
      )}
      {search}
    </>
  );
}

/** The titles in a library: those whose root folder is one of its folders. */
function inLibrary<T extends { root_folder_id: number }>(lib: Library, items: T[] | undefined): T[] {
  const folders = new Set(lib.root_folders.map((r) => r.id));
  return (items ?? []).filter((i) => folders.has(i.root_folder_id));
}

export default function LibraryPage() {
  const { slug } = useParams();
  const libraries = useQuery({ queryKey: ["libraries"], queryFn: api.libraries });
  if (libraries.isPending) return <Loading />;
  const lib = libraries.data?.find((l) => l.slug === slug);
  if (!lib) return <EmptyState title="No such library" />;
  if (lib.kind === "movie") return <MovieLibrary key={lib.id} lib={lib} />;
  if (lib.kind === "tv") return <SeriesLibrary key={lib.id} lib={lib} />;
  if (lib.kind === "music") return <MusicLibrary key={lib.id} lib={lib} />;
  return <EmptyState title={`Playfish can't play ${lib.name} yet`} />;
}

function movieConfig(lib: Library, progress: Map<string, Progress>, ratings: Map<string, number>): ListConfig<Movie> {
  const p = (m: Movie) => progressOf(progress, "movie", m.id);
  return {
    storageKey: `playfish.${lib.slug}`,
    id: (m) => m.id,
    text: (m) => m.title,
    quick: [
      { key: "unwatched", label: "Unwatched", test: (m) => !p(m)?.watched },
      { key: "progress", label: "In progress", test: (m) => !!p(m) && !p(m)!.watched },
      { key: "watched", label: "Watched", test: (m) => !!p(m)?.watched },
    ],
    fields: [
      { key: "genre", label: "Genre", values: (m) => m.genres },
      { key: "decade", label: "Decade", values: (m) => decade(m.year), order: "desc" },
      { key: "rating", label: "Content rating", values: (m) => (m.certification ? [m.certification] : []) },
      { key: "language", label: "Language", values: (m) => (m.language ? [m.language] : []), format: languageName },
    ],
    sorts: [
      { key: "title", label: "Title", value: (m) => titleSort(m.title) },
      { key: "year", label: "Year", value: (m) => m.year, desc: true },
      // The same as Blofish's: added to the library, and the file brought in.
      { key: "added", label: "Date Added", value: (m) => m.added_at, desc: true },
      { key: "imported", label: "Date Downloaded", value: (m) => m.file?.imported_at, desc: true },
      { key: "viewed", label: "Date Viewed", value: (m) => p(m)?.updated_at ?? null, desc: true },
      { key: "rating", label: "My Rating", value: (m) => ratings.get(`movie:${m.id}`) ?? null, desc: true },
    ],
    defaultSort: "title",
  };
}

function MovieLibrary({ lib }: { lib: Library }) {
  const movies = useQuery({ queryKey: ["movies"], queryFn: api.movies });
  const progress = useProgress();
  const ratings = useRatings();
  const [q, setQ] = useState("");
  const items = inLibrary(lib, movies.data).filter((m) => m.file);
  const view = useListView(movieConfig(lib, progress, ratings), movies.data ? items : undefined, q);
  return (
    <div className="page">
      <PageHeader title={lib.name} actions={<Actions lib={lib} search={<SearchInput value={q} onChange={setQ} placeholder={`Search ${lib.name.toLowerCase()}`} />} />} />
      {movies.isPending ? (
        <Loading />
      ) : !items.length ? (
        <EmptyState title="Nothing on disk yet" />
      ) : (
        <>
          <ListControls view={view} noun={["movie", "movies"]} />
          <VirtualGrid items={view.shown} keyOf={(m) => m.id} render={(m) => <MovieCard m={m} p={progressOf(progress, "movie", m.id)} />} />
        </>
      )}
    </div>
  );
}

function seriesConfig(lib: Library, seen: Map<number, number>, ratings: Map<string, number>): ListConfig<Series> {
  const watched = (s: Series) => seen.get(s.id) ?? 0;
  return {
    storageKey: `playfish.${lib.slug}`,
    id: (s) => s.id,
    text: (s) => s.title,
    quick: [
      { key: "unwatched", label: "Unwatched", test: (s) => watched(s) < s.episode_file_count },
      { key: "progress", label: "In progress", test: (s) => watched(s) > 0 && watched(s) < s.episode_file_count },
      { key: "watched", label: "Watched", test: (s) => watched(s) > 0 && watched(s) >= s.episode_file_count },
      { key: "continuing", label: "Continuing", test: (s) => s.status === "continuing" },
      { key: "ended", label: "Ended", test: (s) => s.status === "ended" },
    ],
    fields: [
      { key: "genre", label: "Genre", values: (s) => s.genres },
      { key: "decade", label: "Decade", values: (s) => decade(s.year), order: "desc" },
      { key: "rating", label: "Content rating", values: (s) => (s.certification ? [s.certification] : []) },
    ],
    sorts: [
      { key: "title", label: "Title", value: (s) => titleSort(s.title) },
      { key: "year", label: "Year", value: (s) => s.year, desc: true },
      { key: "added", label: "Date Added", value: (s) => s.added_at, desc: true },
      { key: "episodes", label: "Episodes", value: (s) => s.episode_file_count, desc: true },
      { key: "left", label: "Episodes Left", value: (s) => Math.max(0, s.episode_file_count - watched(s)), desc: true },
      { key: "rating", label: "My Rating", value: (s) => ratings.get(`series:${s.id}`) ?? null, desc: true },
    ],
    defaultSort: "title",
  };
}

function SeriesLibrary({ lib }: { lib: Library }) {
  const series = useQuery({ queryKey: ["series"], queryFn: api.series });
  const seen = watchedEpisodes(useProgress());
  const ratings = useRatings();
  const [q, setQ] = useState("");
  const items = inLibrary(lib, series.data).filter((s) => s.episode_file_count > 0);
  const view = useListView(seriesConfig(lib, seen, ratings), series.data ? items : undefined, q);
  return (
    <div className="page">
      <PageHeader title={lib.name} actions={<Actions lib={lib} search={<SearchInput value={q} onChange={setQ} placeholder={`Search ${lib.name.toLowerCase()}`} />} />} />
      {series.isPending ? (
        <Loading />
      ) : !items.length ? (
        <EmptyState title="Nothing on disk yet" />
      ) : (
        <>
          <ListControls view={view} noun={["series", "series"]} />
          <VirtualGrid items={view.shown} keyOf={(s) => s.id} render={(s) => <SeriesCard s={s} watched={seen.get(s.id)} />} />
        </>
      )}
    </div>
  );
}

function musicConfig(lib: Library): ListConfig<Artist> {
  return {
    storageKey: `playfish.${lib.slug}`,
    id: (a) => a.id,
    text: (a) => a.name,
    quick: [],
    fields: [
      { key: "genre", label: "Genre", values: (a) => a.genres },
      { key: "country", label: "Country", values: (a) => (a.country ? [a.country] : []) },
    ],
    sorts: [
      { key: "name", label: "Name", value: (a) => a.sort_name.toLowerCase() },
      { key: "added", label: "Date Added", value: (a) => a.added_at, desc: true },
      { key: "albums", label: "Albums", value: (a) => a.album_file_count, desc: true },
    ],
    defaultSort: "name",
  };
}

function MusicLibrary({ lib }: { lib: Library }) {
  const artists = useQuery({ queryKey: ["artists"], queryFn: api.artists });
  const [q, setQ] = useState("");
  const items = inLibrary(lib, artists.data).filter((a) => a.track_file_count > 0);
  const view = useListView(musicConfig(lib), artists.data ? items : undefined, q);
  return (
    <div className="page">
      <PageHeader title={lib.name} actions={<Actions lib={lib} search={<SearchInput value={q} onChange={setQ} placeholder="Search artists" />} />} />
      {artists.isPending ? (
        <Loading />
      ) : !items.length ? (
        <EmptyState title="No music on disk yet" />
      ) : (
        <>
          <ListControls view={view} noun={["artist", "artists"]} />
          <VirtualGrid items={view.shown} keyOf={(a) => a.id} render={(a) => <ArtistCard a={a} />} />
        </>
      )}
    </div>
  );
}
