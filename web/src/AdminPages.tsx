// web/src/AdminPages.tsx
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Admin pages: users, libraries, who is watching now, and the transcoder panel.

import { useEffect, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Badge, Button, EmptyState, ErrorState, Loading, Modal, PageHeader, Poster, Toggle } from "@libfish/web/components/ui";
import { errorMessage, formatRelative } from "@libfish/web/lib/format";
import { api, QUALITIES, type Access, type LibrarySettings, type MediaLibrary, type Person, type PlayfishLibrary, type SourceInfo, type Transcoder } from "./api";
import { FolderField } from "./Folders";
import { playable } from "./shared";
import { clock, LEVELS, STATUS_KEY } from "./shared";


const qualityLabel = (q: string) => QUALITIES.find(([v]) => v === q)?.[1] ?? q;

export function UsersPage() {
  const q = useQuery({ queryKey: ["people"], queryFn: api.people });
  const libs = useQuery({ queryKey: ["libraries"], queryFn: api.libraries });
  const [editing, setEditing] = useState<Person | null>(null);
  const [account, setAccount] = useState<Person | "new" | null>(null);
  // Explore and Downloads come with a Blofish.
  const status = useQuery({ queryKey: STATUS_KEY, queryFn: api.status, staleTime: Infinity });
  const blofish = status.data?.source === "blofish";
  const qc = useQueryClient();
  const [switching, setSwitching] = useState<string | null>(null);
  const toggle = async (p: Person, what: "explore" | "downloads", on: boolean) => {
    setSwitching(`${p.user_id}-${what}`);
    try {
      qc.setQueryData(["people"], await api.editUser(p.user_id, { [what]: on }));
    } finally {
      setSwitching(null);
    }
  };
  if (q.isPending) return <Loading />;
  if (q.isError) return <ErrorState error={q.error} retry={() => void q.refetch()} />;
  const libName = (id: number) => libs.data?.find((l) => l.id === id)?.name ?? `#${id}`;
  return (
    <div className="page">
      <PageHeader
        title="Users"
        subtitle="Playfish's accounts, and what each may watch"
        actions={
          <Button variant="primary" onClick={() => setAccount("new")}>
            Add user
          </Button>
        }
      />
      <section className="panel">
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th>User</th>
                <th>Libraries</th>
                <th>Age limit</th>
                {blofish && <th title="Find titles and request them">Discover</th>}
                {blofish && <th title="Their requests on their way, with each download's progress">Requests</th>}
                <th className="hide-sm">Quality</th>
                <th className="hide-sm">Last seen</th>
                <th className="col-actions" aria-label="Actions" />
              </tr>
            </thead>
            <tbody>
              {q.data.map((p) => {
                const a = p.access;
                const admin = p.role === "admin";
                return (
                  <tr key={p.user_id}>
                    <td>
                      <span className="user-cell">
                        <span className="avatar sm">{p.username.slice(0, 1).toUpperCase()}</span>
                        <strong>{p.username}</strong>
                        {admin && <Badge tone="accent">admin</Badge>}
                        {!p.has_password && <Badge title="From before Playfish had its own accounts: their old password becomes their Playfish one when they next sign in">Old password</Badge>}
                      </span>
                    </td>
                    <td>{admin ? <span className="muted">All</span> : <LibrariesCell person={p} all={libs.data ?? []} name={libName} />}</td>
                    <td>{admin ? <span className="muted">None</span> : LEVELS.find(([l]) => l === a.max_level)?.[1]}</td>
                    {blofish &&
                      (["explore", "downloads"] as const).map((what) => (
                        <td key={what}>
                          {admin ? (
                            <span className="muted">Always</span>
                          ) : (
                            <Toggle
                              checked={p[what]}
                              disabled={switching === `${p.user_id}-${what}`}
                              onChange={(on) => void toggle(p, what, on)}
                              title={`${what === "explore" ? "Discover" : "Requests"} for ${p.username}`}
                            />
                          )}
                        </td>
                      ))}
                    <td className="hide-sm">{qualityLabel(a.max_quality)}</td>
                    <td className="hide-sm">{formatRelative(p.last_seen)}</td>
                    <td className="col-actions">
                      <span className="pf-row-buttons">
                        <button className="btn btn-sm" onClick={() => setAccount(p)}>
                          Edit…
                        </button>
                        {!admin && (
                          <button className="btn btn-sm" onClick={() => setEditing(p)}>
                            Limits…
                          </button>
                        )}
                      </span>
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
        <p className="muted small">
          Admins can watch everything, and manage Playfish. Until you set limits, a user can watch everything too (except libraries kept to some people, in Libraries).
          {blofish &&
            " Discover lets someone find titles and request them; Requests shows their requests on their way, with each download's progress. Both leave out what their limits don't allow, and their other profiles get what the account has."}
        </p>
      </section>
      {editing && <AccessDialog person={editing} onClose={() => setEditing(null)} />}
      {account && <AccountDialog person={account === "new" ? null : account} onClose={() => setAccount(null)} />}
    </div>
  );
}

/** A new account, or one's name, role and password (and deleting it). */
function AccountDialog({ person, onClose }: { person: Person | null; onClose: () => void }) {
  const qc = useQueryClient();
  const me = useQuery({ queryKey: STATUS_KEY, queryFn: api.status }).data?.user?.account_id;
  const [username, setUsername] = useState(person?.username ?? "");
  const [role, setRole] = useState<"admin" | "user">(person?.role ?? "user");
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const self = person?.user_id === me;
  const run = async (f: () => Promise<Person[]>) => {
    setBusy(true);
    setError(null);
    try {
      qc.setQueryData(["people"], await f());
      onClose();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };
  const save = () =>
    run(() =>
      person
        ? api.editUser(person.user_id, {
            username: username.trim() !== person.username ? username.trim() : undefined,
            role: role !== person.role ? role : undefined,
            password: password || undefined,
          })
        : api.addUser({ username: username.trim(), password, role }),
    );
  const remove = () => {
    if (person && window.confirm(`Delete ${person.username}'s account, with their profiles, what they've watched, their lists and ratings?`)) void run(() => api.removeUser(person.user_id));
  };
  return (
    <Modal
      title={person ? person.username : "Add user"}
      onClose={onClose}
      footer={
        <>
          {person && !self && (
            <Button variant="danger" onClick={remove} disabled={busy}>
              Delete…
            </Button>
          )}
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" loading={busy} disabled={!username.trim() || (!person && !password)} onClick={() => void save()}>
            {person ? "Save" : "Add"}
          </Button>
        </>
      }
    >
      <label className="field">
        <span className="field-label">Username</span>
        <input autoFocus={!person} autoComplete="off" value={username} onChange={(e) => setUsername(e.target.value)} />
      </label>
      <label className="field">
        <span className="field-label">{person ? "New password (empty: keep theirs)" : "Password (6 characters or more)"}</span>
        <input type="password" autoComplete="new-password" value={password} onChange={(e) => setPassword(e.target.value)} />
        {person && password && !self && <small className="muted">They're signed out on their devices, and sign in again with this one.</small>}
      </label>
      <h4 className="pf-subhead">Role</h4>
      <div className="pf-modes">
        {(
          [
            ["user", "User", "Watches, within the limits you set"],
            ["admin", "Admin", "Watches everything, and manages Playfish: users, libraries, settings"],
          ] as const
        ).map(([v, label, hint]) => (
          <label key={v} className={role === v ? "pf-mode on" : "pf-mode"}>
            <input type="radio" name="role" checked={role === v} disabled={self} onChange={() => setRole(v)} />
            <span>
              <strong>{label}</strong>
              <span className="muted small">{hint}</span>
            </span>
          </label>
        ))}
      </div>
      {self && <p className="muted small">You can't change your own role.</p>}
      {error && <div className="form-error">{error}</div>}
    </Modal>
  );
}

/** The libraries someone may watch: their own limits, less those kept to other people. */
function LibrariesCell({ person, all, name }: { person: Person; all: PlayfishLibrary[]; name: (id: number) => string }) {
  const blocked = new Set(person.blocked);
  const allowed = person.access.libraries ?? all.filter((l) => playable(l.kind)).map((l) => l.id);
  if (!person.access.libraries && blocked.size === 0) return <span className="muted">All</span>;
  const ids = allowed.filter((id) => !blocked.has(id));
  return ids.length === 0 ? <span className="muted">None</span> : <>{ids.map(name).join(", ")}</>;
}

function AccessDialog({ person, onClose }: { person: Person; onClose: () => void }) {
  const qc = useQueryClient();
  const libs = useQuery({ queryKey: ["libraries"], queryFn: api.libraries });
  const settings = useQuery({ queryKey: ["library-settings"], queryFn: api.librarySettings });
  const [a, setA] = useState<Access>(person.access);
  // Libraries kept to the people chosen (Admin → Libraries) that this person isn't one of: off
  // unless switched on here, which makes them one of the people chosen.
  const [kept, setKept] = useState<Set<number>>(new Set(person.blocked));
  const keptLib = (id: number) => settings.data?.find((x) => x.library_id === id && x.users !== null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const all = (libs.data ?? []).filter((l) => playable(l.kind));
  const chosen = new Set(a.libraries ?? all.map((l) => l.id));
  const toggleLib = (id: number, on: boolean) => {
    const next = new Set(chosen);
    if (on) next.add(id);
    else next.delete(id);
    setA({ ...a, libraries: all.every((l) => next.has(l.id)) ? null : [...next] });
  };
  const switchKept = (id: number, on: boolean) => {
    const next = new Set(kept);
    if (on) next.delete(id);
    else next.add(id);
    setKept(next);
    if (on && !chosen.has(id)) toggleLib(id, true);
  };
  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      await api.setAccess(person.user_id, a);
      // Kept libraries switched on or off: the person joins or leaves their people chosen.
      for (const l of all) {
        const set = keptLib(l.id);
        if (!set || kept.has(l.id) === person.blocked.includes(l.id)) continue;
        const others = (set.users ?? []).filter((u) => u !== person.user_id);
        await api.setLibrarySettings({ ...set, users: kept.has(l.id) ? others : [...others, person.user_id] });
      }
      await Promise.all([qc.invalidateQueries({ queryKey: ["people"] }), qc.invalidateQueries({ queryKey: ["library-settings"] })]);
      onClose();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Modal
      title={`What ${person.username} may watch`}
      onClose={onClose}
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" loading={busy} onClick={() => void save()}>
            Save
          </Button>
        </>
      }
    >
      <h4 className="pf-subhead">Libraries</h4>
      <div className="pf-checks">
        {all.map((l) =>
          keptLib(l.id) ? (
            <Toggle
              key={l.id}
              checked={!kept.has(l.id) && chosen.has(l.id)}
              onChange={(on) => switchKept(l.id, on)}
              label={l.name}
              title={`Kept to the people chosen in Libraries: on makes ${person.username} one of them`}
            />
          ) : (
            <Toggle key={l.id} checked={chosen.has(l.id)} onChange={(on) => toggleLib(l.id, on)} label={l.name} />
          ),
        )}
      </div>
      {all.some((l) => keptLib(l.id)) && (
        <p className="muted small">
          {all
            .filter((l) => keptLib(l.id))
            .map((l) => l.name)
            .join(", ")}{" "}
          {all.filter((l) => keptLib(l.id)).length === 1 ? "is" : "are"} kept to the people chosen (Admin → Libraries): off for everyone else, unless switched on here.
        </p>
      )}
      <h4 className="pf-subhead">Age limit</h4>
      <div className="pf-modes">
        {LEVELS.map(([lvl, label, hint]) => (
          <label key={lvl} className={a.max_level === lvl ? "pf-mode on" : "pf-mode"}>
            <input type="radio" name="level" checked={a.max_level === lvl} onChange={() => setA({ ...a, max_level: lvl })} />
            <span>
              <strong>{label}</strong>
              <span className="muted small">{hint}</span>
            </span>
          </label>
        ))}
      </div>
      {a.max_level < 4 && <Toggle checked={a.allow_unrated} onChange={(v) => setA({ ...a, allow_unrated: v })} label="Also show titles without an age rating" />}
      <label className="field">
        <span className="field-label">Best quality</span>
        <select value={a.max_quality} onChange={(e) => setA({ ...a, max_quality: e.target.value as Access["max_quality"] })}>
          {QUALITIES.map(([v, label]) => (
            <option key={v} value={v}>
              {label}
            </option>
          ))}
        </select>
        <small className="muted">Anything better is converted down, e.g. for someone watching away from home.</small>
      </label>
      {error && <div className="form-error">{error}</div>}
    </Modal>
  );
}

const KIND: Record<string, string> = { movie: "Movies", tv: "Series", music: "Music" };

export function LibrariesPage() {
  const libs = useQuery({ queryKey: ["libraries"], queryFn: api.libraries });
  const settings = useQuery({ queryKey: ["library-settings"], queryFn: api.librarySettings });
  const people = useQuery({ queryKey: ["people"], queryFn: api.people });
  const [editing, setEditing] = useState<{ lib: PlayfishLibrary; set: LibrarySettings } | null>(null);
  const failed = libs.error ?? settings.error ?? people.error;
  const nameOf = (id: number) => people.data?.find((p) => p.user_id === id)?.username ?? `#${id}`;
  const shown = (libs.data ?? []).filter((l) => playable(l.kind));
  return (
    <div className="page">
      <PageHeader title="Libraries" subtitle="Who can watch each library, and whether its titles are on the Home screen" />
      <OwnLibraries />
      <BlofishConnection />
      {libs.isPending || settings.isPending || people.isPending ? (
        <Loading />
      ) : failed ? (
        <ErrorState error={failed} retry={() => void Promise.all([libs.refetch(), settings.refetch(), people.refetch()])} />
      ) : (
      <section className="panel">
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th>Library</th>
                <th>Who can watch</th>
                <th>On Home</th>
                <th className="col-actions" aria-label="Actions" />
              </tr>
            </thead>
            <tbody>
              {shown.map((l) => {
                const set = settings.data?.find((x) => x.library_id === l.id) ?? { library_id: l.id, users: null, on_home: true };
                return (
                  <tr key={l.id}>
                    <td>
                      <strong>{l.name}</strong> {l.name !== KIND[l.kind] && <span className="muted small">{KIND[l.kind] ?? l.kind}</span>}
                    </td>
                    <td>
                      {!set.users ? (
                        <span className="muted">Everyone</span>
                      ) : set.users.length === 0 ? (
                        "Only admins"
                      ) : (
                        `Admins, ${set.users.map(nameOf).join(", ")}`
                      )}
                    </td>
                    <td>{set.on_home ? "Yes" : <span className="muted">No</span>}</td>
                    <td className="col-actions">
                      <button className="btn btn-sm" onClick={() => setEditing({ lib: l, set })}>
                        Edit…
                      </button>
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
        <p className="muted small">
          Admins can watch every library. A library kept to some people is hidden from everyone else, also from users you add later. Titles
          of a library that isn't on Home stay out of Continue watching, Next up and the other rows on Home (and the TV's own Home screen), but are still in the library, search
          and lists.
        </p>
      </section>
      )}
      {editing && <LibraryDialog lib={editing.lib} initial={editing.set} people={people.data ?? []} onClose={() => setEditing(null)} />}
    </div>
  );
}

/** Playfish's own libraries (when it has no Blofish): their folders, scans, and TMDB. */
function OwnLibraries() {
  const qc = useQueryClient();
  const [scanning, setScanning] = useState(false);
  const source = useQuery({ queryKey: ["source"], queryFn: api.source, refetchInterval: (q) => (q.state.data?.scanning || scanning ? 2000 : false) });
  const local = source.data?.kind === "local";
  const libs = useQuery({ queryKey: ["media-libraries"], queryFn: api.mediaLibraries, enabled: local });
  const [editing, setEditing] = useState<MediaLibrary | "new" | null>(null);
  const [tmdb, setTmdb] = useState(false);
  const busy = source.data?.scanning || scanning;
  // When a scan ends: the lists again.
  const scanningNow = !!source.data?.scanning;
  const before = useRef(false);
  useEffect(() => {
    if (before.current && !scanningNow) {
      void Promise.all(["libraries", "movies", "series", "artists", "library-settings"].map((k) => qc.invalidateQueries({ queryKey: [k] })));
    }
    before.current = scanningNow;
  }, [scanningNow, qc]);
  if (!local) return null;
  const scan = async () => {
    setScanning(true);
    try {
      await api.scan();
      // (It starts in the background: the status says when it's done.)
      await new Promise((r) => setTimeout(r, 1500));
      await source.refetch();
    } finally {
      setScanning(false);
    }
  };
  const last = source.data?.last_scan;
  return (
    <section className="panel">
      <div className="panel-head">
        <h3>Folders</h3>
        <div className="pf-row-buttons">
          <Button size="sm" onClick={() => setTmdb(true)}>
            TMDB…
          </Button>
          <Button size="sm" loading={busy} onClick={() => void scan()}>
            Scan now
          </Button>
          <Button size="sm" variant="primary" onClick={() => setEditing("new")}>
            Add library
          </Button>
        </div>
      </div>
      {libs.isPending ? (
        <Loading />
      ) : libs.isError ? (
        <ErrorState error={libs.error} retry={() => void libs.refetch()} />
      ) : (
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th>Library</th>
                <th>Holds</th>
                <th>Folders</th>
                <th className="col-actions" aria-label="Actions" />
              </tr>
            </thead>
            <tbody>
              {libs.data.map((l) => (
                <tr key={l.id}>
                  <td>
                    <strong>{l.name}</strong>
                  </td>
                  <td>{KIND[l.kind] ?? l.kind}</td>
                  <td>
                    <ul className="pf-folder-list mono small">
                      {l.folders.map((f) => (
                        <li key={f}>{f}</li>
                      ))}
                    </ul>
                  </td>
                  <td className="col-actions">
                    <button className="btn btn-sm" onClick={() => setEditing(l)}>
                      Edit…
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      <p className="muted small">
        {busy
          ? "Scanning the folders…"
          : last
            ? `Last scanned ${formatRelative(last.at)}: ${scanSummary(last.report)}.`
            : "Playfish scans the folders when it starts, every two hours, and when a library changes."}{" "}
        {source.data && !source.data.tmdb.key_set && !source.data.tmdb.key_given && "Without a TMDB key, titles go by their file names (TMDB… to add one)."}
      </p>
      {last && last.report.problems.length > 0 && (
        <ul className="form-error small">
          {last.report.problems.map((p) => (
            <li key={p}>{p}</li>
          ))}
        </ul>
      )}
      {editing && <MediaLibraryDialog lib={editing === "new" ? null : editing} onClose={() => setEditing(null)} />}
      {tmdb && source.data && <TmdbDialog info={source.data} onClose={() => setTmdb(false)} />}
    </section>
  );
}

function scanSummary(r: { added: number; updated: number; removed: number; matched: number }) {
  const parts = [`${r.added} added`, `${r.updated} updated`, `${r.removed} removed`];
  if (r.matched) parts.push(`${r.matched} found on TMDB`);
  return parts.join(", ");
}

function MediaLibraryDialog({ lib, onClose }: { lib: MediaLibrary | null; onClose: () => void }) {
  const qc = useQueryClient();
  const [name, setName] = useState(lib?.name ?? "");
  const [kind, setKind] = useState<MediaLibrary["kind"]>(lib?.kind ?? "movie");
  const [folders, setFolders] = useState<string[]>(lib?.folders.length ? lib.folders : [""]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const done = async (run: () => Promise<unknown>) => {
    setBusy(true);
    setError(null);
    try {
      await run();
      await Promise.all(["media-libraries", "source", "libraries", "library-settings"].map((k) => qc.invalidateQueries({ queryKey: [k] })));
      onClose();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };
  const body = { name: name.trim(), kind, folders: folders.map((f) => f.trim()).filter(Boolean) };
  const save = () => done(() => (lib ? api.editMediaLibrary({ ...body, id: lib.id }) : api.addMediaLibrary(body)));
  const remove = () => {
    if (lib && window.confirm(`Delete ${lib.name}? Its titles leave Playfish (the files stay where they are), and so does everyone's place in them.`)) {
      void done(() => api.removeMediaLibrary(lib.id));
    }
  };
  return (
    <Modal
      title={lib ? lib.name : "Add a library"}
      onClose={onClose}
      footer={
        <>
          {lib && (
            <Button variant="danger" onClick={remove} disabled={busy}>
              Delete…
            </Button>
          )}
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" loading={busy} disabled={!body.name || body.folders.length === 0} onClick={() => void save()}>
            Save
          </Button>
        </>
      }
    >
      <label className="field">
        <span className="field-label">Name</span>
        <input value={name} onChange={(e) => setName(e.target.value)} placeholder="Movies" />
      </label>
      {!lib && (
        <div className="pf-modes">
          {(["movie", "tv", "music"] as const).map((k) => (
            <label key={k} className={kind === k ? "pf-mode on" : "pf-mode"}>
              <input type="radio" name="kind" checked={kind === k} onChange={() => setKind(k)} />
              <span>
                <strong>{KIND[k]}</strong>
              </span>
            </label>
          ))}
        </div>
      )}
      {folders.map((f, i) => (
        <FolderField
          key={i}
          label={folders.length > 1 ? `Folder ${i + 1}` : "Folder"}
          value={f}
          onChange={(v) => setFolders(folders.map((x, j) => (j === i ? v : x)))}
          hint={i === folders.length - 1 ? (lib ? "A folder taken out takes its titles with it (the files stay)." : undefined) : undefined}
        />
      ))}
      <Button size="sm" onClick={() => setFolders([...folders, ""])}>
        Another folder
      </Button>
      {error && <div className="form-error">{error}</div>}
    </Modal>
  );
}

/** The Blofish Playfish plays from: its address, and what Playfish's key for it may do. */
function BlofishConnection() {
  const source = useQuery({ queryKey: ["source"], queryFn: api.source });
  const [changing, setChanging] = useState(false);
  const info = source.data;
  if (info?.kind !== "blofish") return null;
  if (info.built_in) {
    return (
      <section className="panel">
        <h3>Downloads</h3>
        <p className="small">
          <Badge tone="accent">built in</Badge>{" "}
          {info.blofish_key !== "service" && <Badge tone="bad">not working</Badge>}
        </p>
        <p className="muted small">
          {info.blofish_key === "service"
            ? "Playfish finds and downloads titles itself: its settings are under Downloads."
            : "Playfish's downloading didn't answer: see the server's log."}
        </p>
      </section>
    );
  }
  return (
    <section className="panel">
      <div className="panel-head">
        <h3>Blofish</h3>
        <div className="pf-row-buttons">
          <Button size="sm" onClick={() => setChanging(true)}>
            Change key…
          </Button>
        </div>
      </div>
      <p className="small">
        <span className="mono">{info.blofish_url}</span>{" "}
        {info.blofish_key === "service" ? (
          <Badge tone="accent">service key</Badge>
        ) : info.blofish_key === "read" ? (
          <Badge>read key</Badge>
        ) : (
          <Badge tone="bad">key not working</Badge>
        )}
      </p>
      <p className="muted small">
        {info.blofish_key === "service"
          ? "Playfish plays Blofish's library, and can act in Blofish for the people signed in here."
          : info.blofish_key === "read"
            ? "Playfish plays Blofish's library. To request titles and follow downloads from Playfish, give it a service key (Blofish → Settings → Users → API keys)."
            : "Blofish didn't answer with this key: it may be down, or the key may have been revoked."}
      </p>
      {changing && <BlofishKeyDialog onClose={() => setChanging(false)} />}
    </section>
  );
}

function BlofishKeyDialog({ onClose }: { onClose: () => void }) {
  const qc = useQueryClient();
  const [key, setKey] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      await api.setBlofishKey(key.trim());
      await qc.invalidateQueries({ queryKey: ["source"] });
      onClose();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Modal
      title="Blofish key"
      onClose={onClose}
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" loading={busy} disabled={!key.trim()} onClick={() => void save()}>
            Save
          </Button>
        </>
      }
    >
      <p className="muted small">
        Make a key in Blofish (Settings → Users → API keys). A service key lets Playfish act for its people in Blofish; a read key only plays the library.
        Playfish checks it with Blofish before using it.
      </p>
      <label className="field">
        <span className="field-label">API key</span>
        <input autoFocus value={key} onChange={(e) => setKey(e.target.value)} spellCheck={false} autoComplete="off" className="mono" placeholder="bfk_…" />
      </label>
      {error && <div className="form-error">{error}</div>}
    </Modal>
  );
}

function TmdbDialog({ info, onClose }: { info: SourceInfo; onClose: () => void }) {
  const qc = useQueryClient();
  const [key, setKey] = useState("");
  const [region, setRegion] = useState(info.tmdb.region);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const save = async (apiKey?: string) => {
    setBusy(true);
    setError(null);
    try {
      await api.setTmdb({ api_key: apiKey, region: region.trim() });
      await qc.invalidateQueries({ queryKey: ["source"] });
      onClose();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Modal
      title="TMDB"
      onClose={onClose}
      footer={
        <>
          {info.tmdb.key_set && (
            <Button variant="danger" onClick={() => void save("")} disabled={busy}>
              Remove the key
            </Button>
          )}
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" loading={busy} onClick={() => void save(key.trim() ? key.trim() : undefined)}>
            Save
          </Button>
        </>
      }
    >
      <p className="muted small">
        TMDB gives movies and series their posters, descriptions and age ratings (which Users' age limits go by).{" "}
        {info.tmdb.key_set
          ? "A key is set."
          : info.tmdb.key_given
            ? "Playfish has a key of its own; one entered here is used instead."
            : "There's no key yet: one is free from themoviedb.org (Settings → API)."}
      </p>
      <label className="field">
        <span className="field-label">{info.tmdb.key_set ? "A new API key" : "API key"}</span>
        <input value={key} onChange={(e) => setKey(e.target.value)} spellCheck={false} autoComplete="off" className="mono" />
      </label>
      <label className="field">
        <span className="field-label">Age ratings from (country code)</span>
        <input value={region} onChange={(e) => setRegion(e.target.value)} maxLength={2} placeholder="US" className="mono" />
      </label>
      {error && <div className="form-error">{error}</div>}
    </Modal>
  );
}

function LibraryDialog({ lib, initial, people, onClose }: { lib: PlayfishLibrary; initial: LibrarySettings; people: Person[]; onClose: () => void }) {
  const qc = useQueryClient();
  const [set, setSet] = useState<LibrarySettings>(initial);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const users = people.filter((p) => p.role !== "admin");
  const chosen = new Set(set.users ?? []);
  const toggle = (id: number, on: boolean) => {
    const next = new Set(chosen);
    if (on) next.add(id);
    else next.delete(id);
    setSet({ ...set, users: [...next] });
  };
  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      await api.setLibrarySettings(set);
      await Promise.all(["library-settings", "libraries", "people", "movies", "series", "artists", "progress"].map((k) => qc.invalidateQueries({ queryKey: [k] })));
      onClose();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Modal
      title={lib.name}
      onClose={onClose}
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" loading={busy} onClick={() => void save()}>
            Save
          </Button>
        </>
      }
    >
      <h4 className="pf-subhead">Who can watch it</h4>
      <div className="pf-modes">
        <label className={!set.users ? "pf-mode on" : "pf-mode"}>
          <input type="radio" name="who" checked={!set.users} onChange={() => setSet({ ...set, users: null })} />
          <span>
            <strong>Everyone</strong>
            <span className="muted small">Within each person's own limits (Users)</span>
          </span>
        </label>
        <label className={set.users ? "pf-mode on" : "pf-mode"}>
          <input type="radio" name="who" checked={!!set.users} onChange={() => setSet({ ...set, users: set.users ?? [] })} />
          <span>
            <strong>Only the people chosen</strong>
            <span className="muted small">And admins. Someone you add later doesn't get it until you choose them here.</span>
          </span>
        </label>
      </div>
      {set.users && (
        <div className="pf-checks">
          {users.length === 0 && <span className="muted small">Nobody but admins has signed in to Playfish yet.</span>}
          {users.map((p) => (
            <Toggle key={p.user_id} checked={chosen.has(p.user_id)} onChange={(on) => toggle(p.user_id, on)} label={p.username} />
          ))}
        </div>
      )}
      <h4 className="pf-subhead">Home screen</h4>
      <Toggle checked={set.on_home} onChange={(v) => setSet({ ...set, on_home: v })} label="Show its titles on Home" />
      {error && <div className="form-error">{error}</div>}
    </Modal>
  );
}

const MODE: Record<string, [string, "good" | "info" | "warn"]> = {
  direct: ["Direct play", "good"],
  repackage: ["Repackaging", "info"],
  convert: ["Converting", "warn"],
};

export function NowPlayingPage() {
  const qc = useQueryClient();
  const q = useQuery({ queryKey: ["now-playing"], queryFn: api.nowPlaying, refetchInterval: 4000 });
  if (q.isPending) return <Loading />;
  if (q.isError) return <ErrorState error={q.error} retry={() => void q.refetch()} />;
  const { streams, server } = q.data;
  const busy = Math.round((server.load[0] / Math.max(1, server.cpus)) * 100);
  return (
    <div className="page">
      <PageHeader
        title="Now playing"
        subtitle={`${streams.length} stream${streams.length === 1 ? "" : "s"} · ${server.conversions} video conversion${server.conversions === 1 ? "" : "s"}${server.max_conversions ? ` of at most ${server.max_conversions}` : ""} on the ${server.converting_on} · server ${busy}% busy`}
      />
      {streams.length === 0 ? (
        <EmptyState title="Nobody's watching" hint="Streams show up here while they play (music isn't listed)." icon="▶" />
      ) : (
        <div className="pf-streams">
          {streams.map((st) => {
            const [label, tone] = MODE[st.mode] ?? [st.mode, "info"];
            return (
              <section key={st.key} className="panel pf-stream">
                <Poster url={st.poster_url} title={st.title} width={200} className="pf-stream-poster" />
                <div className="pf-stream-main">
                  <div className="pf-stream-head">
                    <strong>{st.title || `${st.kind} ${st.item_id}`}</strong>
                    <Badge tone={tone}>{label}</Badge>
                    {st.paused && <Badge>Paused</Badge>}
                  </div>
                  <div className="muted small">{st.subtitle}</div>
                  <div className="pf-stream-bar">
                    <div style={{ width: `${st.duration ? Math.min(100, (st.position / st.duration) * 100) : 0}%` }} />
                  </div>
                  <div className="muted small">
                    {clock(st.position)} of {clock(st.duration)}
                  </div>
                  {st.mode !== "direct" && st.summary && <div className="small">{st.summary}</div>}
                  <div className="muted small">
                    {st.username} · {st.client || "Unknown device"} · {st.address} · since {formatRelative(st.started_at)}
                  </div>
                </div>
                <Button
                  size="sm"
                  onClick={async () => {
                    if (!window.confirm(`Stop ${st.username}'s stream of ${st.title}?`)) return;
                    qc.setQueryData(["now-playing"], await api.stopStream(st.key));
                  }}
                >
                  Stop
                </Button>
              </section>
            );
          })}
        </div>
      )}
    </div>
  );
}

const SPEEDS: [string, string][] = [
  ["ultrafast", "Fastest (biggest files, lowest quality)"],
  ["superfast", "Very fast"],
  ["veryfast", "Fast (recommended)"],
  ["faster", "Balanced"],
  ["fast", "Slower, better"],
  ["medium", "Slowest, best (needs a strong CPU)"],
];
const QUALITY: [number, string][] = [
  [18, "Very high (18)"],
  [21, "High (21, recommended)"],
  [23, "Good (23)"],
  [26, "Smaller files (26)"],
];

/** The transcoder's settings, on the Settings page. */
export function TranscoderPanel() {
  const qc = useQueryClient();
  const q = useQuery({ queryKey: ["transcoder"], queryFn: api.transcoder });
  const [error, setError] = useState<string | null>(null);
  if (!q.data) return null;
  const t = q.data;
  const set = async (change: Partial<Transcoder>) => {
    setError(null);
    try {
      qc.setQueryData(["transcoder"], await api.setTranscoder({ ...t, ...change }));
    } catch (e) {
      setError(errorMessage(e));
    }
  };
  return (
    <section className="panel">
      <h3>Transcoder</h3>
      <div className="form-grid">
        <label className="field">
          <span className="field-label">Video conversions at once</span>
          <select value={t.max_conversions} onChange={(e) => void set({ max_conversions: Number(e.target.value) })}>
            <option value={0}>No limit</option>
            {[1, 2, 3, 4, 6, 8].map((n) => (
              <option key={n} value={n}>
                {n}
              </option>
            ))}
          </select>
          <small className="muted">More are turned down with a message. Playing files as they are, or only repackaging them, doesn't count.</small>
        </label>
        <label className="field">
          <span className="field-label">Convert ahead</span>
          <select value={t.ahead_minutes} onChange={(e) => void set({ ahead_minutes: Number(e.target.value) })}>
            {[1, 2, 3, 5, 10, 20].map((n) => (
              <option key={n} value={n}>
                {n} minute{n === 1 ? "" : "s"}
              </option>
            ))}
          </select>
          <small className="muted">ffmpeg pauses this far ahead of the viewer, so it doesn't convert what nobody may watch.</small>
        </label>
        <label className="field">
          <span className="field-label">Speed on the CPU</span>
          <select value={t.preset} onChange={(e) => void set({ preset: e.target.value })}>
            {SPEEDS.map(([v, label]) => (
              <option key={v} value={v}>
                {label}
              </option>
            ))}
          </select>
        </label>
        <label className="field">
          <span className="field-label">Quality on the CPU</span>
          <select value={t.crf} onChange={(e) => void set({ crf: Number(e.target.value) })}>
            {QUALITY.map(([v, label]) => (
              <option key={v} value={v}>
                {label}
              </option>
            ))}
          </select>
        </label>
      </div>
      <Toggle checked={t.previews} onChange={(v) => void set({ previews: v })} label="Make preview thumbnails for the timeline (in the background, the first time something is played)" />
      <Toggle checked={t.markers} onChange={(v) => void set({ markers: v })} label="Find intros and credits for Skip buttons (in the background, the first time a season is played)" />
      {error && <div className="form-error">{error}</div>}
    </section>
  );
}
