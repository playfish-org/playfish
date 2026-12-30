// web/src/LibraryAdmin.tsx
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// A library's admin buttons (Blofish's): scan folders, duplicates, rename files, add a title.

// Fetched only when an admin with a Blofish opens a library.

import type { Library } from "@libfish/web/api/types";
import LibraryActions from "@libfish/web/blofish/components/LibraryActions";
import { BlofishScope } from "./blofish";

export default function LibraryAdmin({ library }: { library: Library }) {
  return (
    <BlofishScope>
      <LibraryActions library={library} />
    </BlofishScope>
  );
}
