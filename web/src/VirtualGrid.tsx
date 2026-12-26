// web/playfish/VirtualGrid.tsx
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// A poster grid that builds only the rows on screen, to stay fast on TVs.

import { Fragment, useLayoutEffect, useRef, useState, type ReactNode } from "react";

/**
 * A poster grid that builds only the rows on the screen and a few either side. A library of 750
 * films otherwise builds 750 cards (thousands of elements) at once: slow to open on a TV, and
 * every press of the remote then has all of them to look through.
 *
 * The rows not built are room left empty above and below (padding of the right height), so the
 * page scrolls and the scroll bar sizes as if they were there. The cards are expected to be the
 * same height (they are: a poster and a line or two of text, clipped).
 */
const AROUND = 3; // rows built beyond the screen, each way (the remote moves a row at a time)
const FIRST = 60; // cards built before the grid has been measured

interface Size {
  cols: number;
  row: number; // a row's height, with the gap below it
}

export function VirtualGrid<T>({ items, keyOf, render }: { items: T[]; keyOf: (t: T) => string | number; render: (t: T) => ReactNode }) {
  const grid = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState<Size | null>(null);
  const [rows, setRows] = useState<[number, number]>([0, 0]);
  // The focused card's row: the rows round it are built too, even before the page has scrolled
  // to it (holding Down moves the focus faster than the page glides after it).
  const [focusRow, setFocusRow] = useState<number | null>(null);

  // Columns (from the grid's own tracks) and a row's height (from the cards built).
  useLayoutEffect(() => {
    const g = grid.current;
    if (!g) return;
    const measure = () => {
      const s = getComputedStyle(g);
      const cols = s.gridTemplateColumns.split(" ").filter(Boolean).length || 1;
      const gap = parseFloat(s.rowGap) || 0;
      let h = 0;
      for (let c = g.firstElementChild, i = 0; c && i < cols; c = c.nextElementSibling, i++) h = Math.max(h, (c as HTMLElement).offsetHeight);
      if (!h) return;
      const row = h + gap;
      setSize((old) => (old && old.cols === cols && Math.abs(old.row - row) < 0.5 ? old : { cols, row }));
    };
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(g);
    return () => ro.disconnect();
  }, [items.length > 0]); // eslint-disable-line react-hooks/exhaustive-deps

  // Which rows are on the screen (or nearly), as the page scrolls (worked out before it's drawn).
  useLayoutEffect(() => {
    if (!size) return;
    const total = Math.ceil(items.length / size.cols);
    const update = () => {
      const g = grid.current;
      if (!g) return;
      const top = g.getBoundingClientRect().top;
      const first = Math.max(0, Math.floor(-top / size.row) - AROUND);
      const last = Math.min(total, Math.ceil((window.innerHeight - top) / size.row) + AROUND);
      setRows((r) => (r[0] === first && r[1] === last ? r : [first, last]));
    };
    update();
    // (Whatever scrolls it: the page, or the panel it's in.)
    document.addEventListener("scroll", update, { passive: true, capture: true });
    window.addEventListener("resize", update);
    return () => {
      document.removeEventListener("scroll", update, { capture: true });
      window.removeEventListener("resize", update);
    };
  }, [size, items.length]);

  if (!size) {
    return (
      <div className="poster-grid" ref={grid}>
        {items.slice(0, FIRST).map((t) => (
          <Fragment key={keyOf(t)}>{render(t)}</Fragment>
        ))}
      </div>
    );
  }
  const total = Math.ceil(items.length / size.cols);
  const first = Math.max(0, Math.min(rows[0], focusRow === null ? Infinity : focusRow - AROUND));
  const last = Math.min(total, Math.max(rows[1], focusRow === null ? 0 : focusRow + AROUND + 1));
  const onFocus = (e: React.FocusEvent) => {
    const g = grid.current;
    let card = e.target as Element | null;
    while (card && card.parentElement !== g) card = card.parentElement;
    if (!g || !card) return;
    const i = first * size.cols + [...g.children].indexOf(card);
    setFocusRow(Math.floor(i / size.cols));
  };
  return (
    <div
      className="poster-grid pf-virtual"
      ref={grid}
      onFocus={onFocus}
      style={{ paddingTop: first * size.row, paddingBottom: Math.max(0, (total - last) * size.row) }}
    >
      {items.slice(first * size.cols, last * size.cols).map((t) => (
        <Fragment key={keyOf(t)}>{render(t)}</Fragment>
      ))}
    </div>
  );
}
