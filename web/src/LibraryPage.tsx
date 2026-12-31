// web/src/LibraryPage.tsx
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// A library's page: its films, series, artists or audiobooks as a grid, with search and sorting.

import { lazy, Suspense, useEffect, useMemo, useState, type ReactNode } from "react";
import { useParams } from "react-router";
import { useQuery } from "@tanstack/react-query";
import type { Artist, BookEntry, Library, Movie, Series } from "@libfish/web/api/types";
import { EmptyState, Loading, PageHeader, SearchInput } from "@libfish/web/components/ui";
import { decade, languageName, ListControls, titleSort, useListView, type ListConfig } from "@libfish/web/lib/listView";
import { api, type Progress } from "./api";
import { ArtistCard, AudiobookCard, AudiobookSeriesCard, MovieCard, SeriesCard, progressOf, seriesOrder, useBlofishAdmin, useProgress, watchedEpisodes } from "./shared";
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
  if (lib.kind === "audiobook") return <AudiobookLibrary key={lib.id} lib={lib} />;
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

function audiobookConfig(lib: Library, progress: Map<string, Progress>): ListConfig<BookEntry> {
  const p = (b: BookEntry) => progressOf(progress, "audiobook", b.id);
  const left = (b: BookEntry) => {
    const x = p(b);
    return x && !x.watched ? x.duration - x.position : null;
  };
  return {
    storageKey: `playfish.${lib.slug}`,
    id: (b) => b.id,
    text: (b) => [b.title, b.author_name, b.series ?? "", ...b.narrators].join(" "),
    quick: [
      { key: "unheard", label: "Not started", test: (b) => !p(b) },
      { key: "progress", label: "In progress", test: (b) => !!p(b) && !p(b)!.watched },
      { key: "finished", label: "Finished", test: (b) => !!p(b)?.watched },
    ],
    fields: [
      { key: "author", label: "Author", values: (b) => [b.author_name] },
      { key: "series", label: "Series", values: (b) => (b.series ? [b.series] : []) },
      { key: "narrator", label: "Narrator", values: (b) => b.narrators },
      { key: "decade", label: "Decade", values: (b) => decade(b.year), order: "desc" },
    ],
    sorts: [
      // (An author's books in series order, then the rest by title.)
      { key: "author", label: "Author", value: (b) => `${b.author_sort_name.toLowerCase()} ${b.series ? `0 ${seriesOrder(b)}` : `1 ${titleSort(b.title)}`}` },
      { key: "title", label: "Title", value: (b) => titleSort(b.title) },
      { key: "series", label: "Series", value: seriesOrder },
      { key: "year", label: "Year", value: (b) => b.year, desc: true },
      { key: "listened", label: "Date Listened", value: (b) => p(b)?.updated_at ?? null, desc: true },
      { key: "left", label: "Time Left", value: left },
      { key: "length", label: "Length", value: (b) => b.runtime_min, desc: true },
    ],
    defaultSort: "author",
  };
}

/** A card on the Audiobooks page: a book, or (grouped) a series of them. */
type Shelved = { book: BookEntry } | { series: string; books: BookEntry[] };

const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });

/**
 * The books shown, with each series of two or more books in the library as one card where its
 * first book shown would be (sorted by title: where the series' name would be). A series shows
 * when any of its books passes the filters; its card has them all.
 */
function groupSeries(shown: BookEntry[], all: BookEntry[], byTitle: boolean, desc: boolean): Shelved[] {
  const key = (b: BookEntry) => b.series?.trim().toLowerCase() || null;
  const series = new Map<string, BookEntry[]>();
  for (const b of all) {
    const k = key(b);
    if (k) series.set(k, [...(series.get(k) ?? []), b]);
  }
  const placed = new Set<string>();
  const out: Shelved[] = [];
  for (const b of shown) {
    const k = key(b);
    const books = k ? series.get(k) : undefined;
    if (!k || !books || books.length < 2) out.push({ book: b });
    else if (!placed.has(k)) {
      placed.add(k);
      out.push({ series: b.series!.trim(), books: [...books].sort((x, y) => collator.compare(seriesOrder(x)!, seriesOrder(y)!)) });
    }
  }
  if (byTitle) {
    const name = (s: Shelved) => titleSort("book" in s ? s.book.title : s.series);
    out.sort((a, b) => collator.compare(name(a), name(b)) * (desc ? -1 : 1));
  }
  return out;
}

/** Whether a library's Audiobooks page groups series, remembered per library on this device. */
function useGrouped(lib: Library): [boolean, (on: boolean) => void] {
  const storageKey = `playfish.${lib.slug}.groupSeries`;
  const [on, setOn] = useState(() => localStorage.getItem(storageKey) === "1");
  useEffect(() => {
    try {
      localStorage.setItem(storageKey, on ? "1" : "0");
    } catch {
      /* ignore */
    }
  }, [storageKey, on]);
  return [on, setOn];
}

function AudiobookLibrary({ lib }: { lib: Library }) {
  const books = useQuery({ queryKey: ["audiobooks"], queryFn: api.audiobooks });
  const progress = useProgress();
  const [q, setQ] = useState("");
  const [grouped, setGrouped] = useGrouped(lib);
  const items = inLibrary(lib, books.data);
  const view = useListView(audiobookConfig(lib, progress), books.data ? items : undefined, q);
  const { sort, desc } = view.state;
  const cards = useMemo<Shelved[]>(
    () => (grouped ? groupSeries(view.shown, view.items, sort === "title", desc) : view.shown.map((book) => ({ book }))),
    [grouped, view.shown, view.items, sort, desc],
  );
  return (
    <div className="page">
      <PageHeader title={lib.name} actions={<Actions lib={lib} search={<SearchInput value={q} onChange={setQ} placeholder="Search books, authors, series" />} />} />
      {books.isPending ? (
        <Loading />
      ) : !items.length ? (
        <EmptyState title="No audiobooks on disk yet" />
      ) : (
        <>
          <ListControls view={view} noun={["book", "books"]}>
            <label className="lv-check" title="Show each series as one card">
              <input type="checkbox" checked={grouped} onChange={(e) => setGrouped(e.target.checked)} />
              Group series
            </label>
          </ListControls>
          <VirtualGrid
            items={cards}
            keyOf={(c) => ("book" in c ? c.book.id : `series:${c.series}`)}
            render={(c) =>
              "book" in c ? <AudiobookCard b={c.book} p={progressOf(progress, "audiobook", c.book.id)} /> : <AudiobookSeriesCard series={c.series} books={c.books} progress={progress} />
            }
          />
        </>
      )}
    </div>
  );
}
