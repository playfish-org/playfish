// web/src/SearchPage.tsx
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Search: films and series by title, ignoring case and accents.

import { useQuery } from "@tanstack/react-query";
import { useSearchParams } from "react-router";
import { EmptyState, Loading, PageHeader, SearchInput } from "@libfish/web/components/ui";
import { api } from "./api";
import { MovieCard, SeriesCard, progressOf, useProgress, watchedEpisodes } from "./shared";
import { VirtualGrid } from "./VirtualGrid";

/** Letters only, without accents or case ("Amélie" finds "amelie"). */
const plain = (s: string) => s.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();

/**
 * Searching films and series by title: the page voice search opens on a TV ("search for … on
 * Playfish"), at /search?q=….
 */
export default function SearchPage() {
  const [params, setParams] = useSearchParams();
  const q = params.get("q") ?? "";
  const movies = useQuery({ queryKey: ["movies"], queryFn: api.movies });
  const series = useQuery({ queryKey: ["series"], queryFn: api.series });
  const progress = useProgress();
  const seen = watchedEpisodes(progress);
  const words = plain(q).split(/\s+/).filter(Boolean);
  const hit = (title: string) => words.length > 0 && words.every((w) => plain(title).includes(w));
  type Hit = { kind: "m"; m: NonNullable<typeof movies.data>[number] } | { kind: "s"; s: NonNullable<typeof series.data>[number] };
  const hits: Hit[] = [
    ...(movies.data ?? []).filter((m) => m.file && hit(m.title)).map((m) => ({ kind: "m" as const, m })),
    ...(series.data ?? []).filter((s) => s.episode_file_count > 0 && hit(s.title)).map((s) => ({ kind: "s" as const, s })),
  ];
  return (
    <div className="page">
      <PageHeader title="Search" actions={<SearchInput value={q} onChange={(v) => setParams(v ? { q: v } : {}, { replace: true })} placeholder="Films and series" />} />
      {movies.isPending || series.isPending ? (
        <Loading />
      ) : !words.length ? (
        <EmptyState title="Search films and series" />
      ) : !hits.length ? (
        <EmptyState title={`Nothing called “${q}”`} />
      ) : (
        <VirtualGrid
          items={hits}
          keyOf={(h) => (h.kind === "m" ? `m${h.m.id}` : `s${h.s.id}`)}
          render={(h) => (h.kind === "m" ? <MovieCard m={h.m} p={progressOf(progress, "movie", h.m.id)} /> : <SeriesCard s={h.s} watched={seen.get(h.s.id)} />)}
        />
      )}
    </div>
  );
}
