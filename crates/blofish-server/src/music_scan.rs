// crates/blofish-server/src/music_scan.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Scans root folders for music, cataloging files and linking them to MusicBrainz.

//! Music in the root folders, in two steps.
//!
//! 1. **Catalog** (part of the library scan, see scan.rs; local only, so it's quick): every audio
//!    file is listed in `music_files` with what its tags say, read once and again only when the
//!    file changes. Files gone from disk are forgotten (only when the root folder is clearly
//!    there), and artists the scan added whose folder and files are all gone are removed.
//! 2. **Match** (the `music_match` task, at MusicBrainz's pace of one request a second): the
//!    catalog's new files are matched folder by folder. The artist of a folder: the one whose
//!    folder it is, else the files' MusicBrainz artist tag, else its name on MusicBrainz (several
//!    of one name told apart by which has these albums). Each album folder is one of the artist's
//!    albums by the files' release-group tag, album tag or the folder's name; then each file is
//!    matched to a track, as an import does. When MusicBrainz is busy the task stops and starts
//!    again two minutes later; it keeps going until nothing is left.
//!
//! Folder layouts: a folder per artist ("Radiohead/OK Computer (1997)/…", loose files in the
//! artist folder count as one more album folder) or a folder per album ("Radiohead - OK
//! Computer/…", with or without disc subfolders).

use crate::db;
use crate::history;
use crate::library::{self, RootFolder};
use crate::music::{self, AlbumRow, ArtistRow};
use crate::music_import::{self, FileInfo};
use crate::music_release;
use crate::quality;
use crate::scan::{self, DirEntry, Report, Unmatched};
use crate::state::AppState;
use anyhow::anyhow;
use futures::stream::{self, StreamExt};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Files of one folder whose tags are read at the same time (network shares answer faster in
/// parallel).
const READ_AT_ONCE: usize = 8;

/// Held while files are attached to tracks, and while music is renamed (rename.rs).
pub static ATTACH_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

use libfish_scan::music::{DiskFile, Layout, layout, most_common, same_name};
pub use libfish_scan::music::{album_from_folder, is_local, local_id};

fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

// ------------------------------------------------------------------ 1. catalog

/// A file on disk with where it sits: (file, top-level folder, album folder, artist folder?).
type Placed = (DiskFile, String, String, bool);

/// Top-level folders catalogued at the same time. With READ_AT_ONCE files each, that's up to 64
/// requests in flight: a NAS answers each one slowly but many at once quickly.
const FOLDERS_AT_ONCE: usize = 8;

/// The files of one top-level folder (an artist's, or one album's), with where they sit.
fn place(top: &Path) -> Vec<Placed> {
    let top_s = path_str(top);
    match layout(top) {
        Layout::Artist(groups) => groups
            .into_iter()
            .flat_map(|g| {
                let album_dir = path_str(&g.dir);
                let top_s = top_s.clone();
                g.files.into_iter().map(move |f| (f, top_s.clone(), album_dir.clone(), true))
            })
            .collect(),
        Layout::Album(g) => g.files.into_iter().map(|f| (f, top_s.clone(), top_s.clone(), false)).collect(),
    }
}

/// List a music root's audio files in the catalog: new and changed files have their tags read,
/// files gone from disk are forgotten. Folders are saved as they're done (so a big first
/// catalog shows progress and survives a restart) and matching starts on them right away.
/// Returns how many files were (re)read.
pub async fn catalog(state: &AppState, root: &RootFolder, entries: &[DirEntry], r: &mut Report) -> anyhow::Result<usize> {
    let known: HashMap<String, (i64, i64, Option<i64>)> =
        sqlx::query_as::<_, (String, i64, i64, Option<i64>)>("SELECT path, size, mtime, track_id FROM music_files WHERE root_folder_id = ?")
            .bind(root.id)
            .fetch_all(&state.db)
            .await?
            .into_iter()
            .map(|(p, s, m, t)| (p, (s, m, t)))
            .collect();
    let track_files: HashMap<String, (i64, i64)> = sqlx::query_as::<_, (String, i64, i64)>(
        "SELECT t.file_path, t.id, al.artist_id FROM tracks t JOIN albums al ON al.id = t.album_id WHERE t.file_path IS NOT NULL",
    )
    .fetch_all(&state.db)
    .await?
    .into_iter()
    .filter(|(p, _, _)| scan::under(p, &root.path))
    .map(|(p, t, a)| (p, (t, a)))
    .collect();
    if entries.is_empty() && (!known.is_empty() || !track_files.is_empty()) {
        r.problems.push(format!("{} is empty: is the share mounted?", root.path));
        return Ok(0);
    }

    let known_dirs: HashMap<String, (String, Option<i64>)> =
        sqlx::query_as::<_, (String, String, Option<i64>)>("SELECT path, album_dir, track_id FROM music_files WHERE root_folder_id = ?")
            .bind(root.id)
            .fetch_all(&state.db)
            .await?
            .into_iter()
            .map(|(p, d, t)| (p, (d, t)))
            .collect();
    let tops: Vec<PathBuf> = entries.iter().filter(|e| e.is_dir).map(|e| e.path.clone()).collect();
    let (known, track_files, known_dirs) = (&known, &track_files, &known_dirs);
    let results: Vec<anyhow::Result<(Vec<String>, usize)>> = stream::iter(tops)
        .map(|top| async move {
            let placed = tokio::task::spawn_blocking(move || place(&top)).await?;
            let seen: Vec<String> = placed.iter().map(|((p, _, _), ..)| path_str(p)).collect();
            // Known files whose album folder changed (the layout reads folders differently now):
            // back in the queue, without reading their tags again.
            replace_moved(state, known_dirs, &placed).await?;
            let todo: Vec<Placed> = placed
                .into_iter()
                .filter(|((p, size, mtime), ..)| known.get(&path_str(p)).is_none_or(|(s, m, _)| *s != *size as i64 || *m != *mtime))
                .collect();
            let read: Vec<(Placed, FileInfo)> = stream::iter(todo)
                .map(|placed| async move {
                    let (p, size, _) = placed.0.clone();
                    let info = tokio::task::spawn_blocking(move || music_import::read_file(&p, size)).await.unwrap_or_default();
                    (placed, info)
                })
                .buffer_unordered(READ_AT_ONCE)
                .collect()
                .await;
            save(state, root, known, track_files, &read).await?;
            if !read.is_empty() {
                state.tasks.trigger("music_match");
            }
            Ok((seen, read.len()))
        })
        .buffer_unordered(FOLDERS_AT_ONCE)
        .collect()
        .await;
    let mut on_disk: HashSet<String> = HashSet::new();
    let mut read_count = 0;
    for res in results {
        let (seen, n) = res?;
        on_disk.extend(seen);
        read_count += n;
    }

    // Gone from disk: catalogued files, and track files the catalog never saw.
    let mut gone_by_artist: HashMap<i64, usize> = HashMap::new();
    let missing: Vec<String> = known.keys().chain(track_files.keys()).filter(|p| !on_disk.contains(*p)).cloned().collect::<HashSet<_>>().into_iter().collect();
    for path in missing {
        if !scan::gone(&path).await {
            continue;
        }
        if !scan::root_ok(root).await {
            return Ok(read_count);
        }
        sqlx::query("DELETE FROM music_files WHERE path = ?").bind(&path).execute(&state.db).await?;
        if let Some((track, artist)) = track_files.get(&path) {
            sqlx::query("UPDATE tracks SET file_path = NULL, file_size = NULL, file_quality = NULL, file_imported_at = NULL WHERE id = ?")
                .bind(track)
                .execute(&state.db)
                .await?;
            *gone_by_artist.entry(*artist).or_default() += 1;
            r.missing += 1;
        }
    }
    for (artist_id, n) in &gone_by_artist {
        if let Ok(a) = music::artist_row(&state.db, *artist_id).await {
            history::add_music(
                &state.db,
                history::Entry {
                    event: "missing",
                    media_type: Some("music"),
                    title: a.name.clone(),
                    message: format!("{n} track file(s) gone from disk"),
                    ..Default::default()
                },
                Some(a.id),
                None,
            )
            .await;
        }
    }

    // Artists the scan added whose folder and files are all gone.
    let added: Vec<ArtistRow> = sqlx::query_as("SELECT * FROM artists WHERE source = 'scan' AND root_folder_id = ?").bind(root.id).fetch_all(&state.db).await?;
    for a in added {
        let has_files: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM tracks t JOIN albums al ON al.id = t.album_id WHERE al.artist_id = ? AND t.file_path IS NOT NULL")
                .bind(a.id)
                .fetch_one(&state.db)
                .await?;
        let downloading: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM downloads WHERE artist_id = ? AND status IN ('queued','downloading','importing')")
            .bind(a.id)
            .fetch_one(&state.db)
            .await?;
        if has_files == 0 && downloading == 0 && scan::gone(&a.path).await && scan::root_ok(root).await {
            sqlx::query("DELETE FROM artists WHERE id = ?").bind(a.id).execute(&state.db).await?;
            history::add(
                &state.db,
                history::Entry {
                    event: "deleted",
                    media_type: Some("music"),
                    title: a.name.clone(),
                    message: format!("{} was deleted from disk and nobody asked for it", a.path),
                    ..Default::default()
                },
            )
            .await;
            r.removed += 1;
        }
    }
    Ok(read_count)
}

/// Catalogued files now in another album folder: placed again from scratch (detached from the
/// track they were on; albums left without files go in `drop_empty_local_albums`).
async fn replace_moved(state: &AppState, known_dirs: &HashMap<String, (String, Option<i64>)>, placed: &[Placed]) -> anyhow::Result<()> {
    let moved: Vec<(&Placed, Option<i64>)> = placed
        .iter()
        .filter_map(|pl| {
            let ((p, ..), _, album_dir, _) = pl;
            known_dirs.get(&path_str(p)).filter(|(d, _)| d != album_dir).map(|(_, t)| (pl, *t))
        })
        .collect();
    if moved.is_empty() {
        return Ok(());
    }
    let mut tx = state.db.begin().await?;
    for (((p, ..), top, album_dir, artist_folder), track) in moved {
        if let Some(t) = track {
            sqlx::query("UPDATE tracks SET file_path = NULL, file_size = NULL, file_quality = NULL, file_imported_at = NULL WHERE id = ?")
                .bind(t)
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query("UPDATE music_files SET top = ?, album_dir = ?, artist_folder = ?, status = 'new', track_id = NULL, reason = NULL WHERE path = ?")
            .bind(top)
            .bind(album_dir)
            .bind(*artist_folder)
            .bind(path_str(p))
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Albums found on disk whose files have all gone (or moved to other albums).
pub async fn drop_empty_local_albums(state: &AppState) -> anyhow::Result<u64> {
    Ok(sqlx::query(
        "DELETE FROM albums WHERE mbid LIKE 'local:%' AND NOT EXISTS (SELECT 1 FROM tracks t WHERE t.album_id = albums.id AND t.file_path IS NOT NULL)",
    )
    .execute(&state.db)
    .await?
    .rows_affected())
}

/// Save files just read into the catalog (matched already when Blofish imported them).
async fn save(
    state: &AppState,
    root: &RootFolder,
    known: &HashMap<String, (i64, i64, Option<i64>)>,
    track_files: &HashMap<String, (i64, i64)>,
    read: &[(Placed, FileInfo)],
) -> anyhow::Result<()> {
    let now = db::now();
    for chunk in read.chunks(500) {
        let mut tx = state.db.begin().await?;
        for (((p, size, mtime), top, album_dir, artist_folder), f) in chunk {
            let path = path_str(p);
            let q = music_import::pick_quality(quality::by_id("audio-unknown"), f.quality);
            // Blofish imported it (or a rename moved it here): it's matched already.
            let track = track_files.get(&path).map(|(t, _)| *t).or_else(|| known.get(&path).and_then(|k| k.2));
            sqlx::query(
                "INSERT INTO music_files (path, root_folder_id, top, album_dir, artist_folder, size, mtime, disc, number, title, album, album_artist,
                   release_group_mbid, artist_mbid, bit_depth, sample_rate, quality, track_id, status, reason, checked_at, added_at)
                 VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,NULL,NULL,?)
                 ON CONFLICT(path) DO UPDATE SET top = excluded.top, album_dir = excluded.album_dir, artist_folder = excluded.artist_folder,
                   size = excluded.size, mtime = excluded.mtime, disc = excluded.disc, number = excluded.number, title = excluded.title,
                   album = excluded.album, album_artist = excluded.album_artist, release_group_mbid = excluded.release_group_mbid,
                   artist_mbid = excluded.artist_mbid, bit_depth = excluded.bit_depth, sample_rate = excluded.sample_rate,
                   quality = excluded.quality, track_id = excluded.track_id, status = excluded.status, reason = NULL, checked_at = NULL",
            )
            .bind(&path)
            .bind(root.id)
            .bind(top)
            .bind(album_dir)
            .bind(*artist_folder)
            .bind(*size as i64)
            .bind(*mtime)
            .bind(f.disc)
            .bind(f.number)
            .bind(&f.title)
            .bind(&f.album)
            .bind(&f.album_artist)
            .bind(&f.release_group_mbid)
            .bind(&f.artist_mbid)
            .bind(f.bit_depth)
            .bind(f.sample_rate)
            .bind(q.id)
            .bind(track)
            .bind(if track.is_some() { "matched" } else { "new" })
            .bind(&now)
            .execute(&mut *tx)
            .await?;
            // A matched file that changed (replaced by a better copy outside Blofish).
            if let Some(t) = track {
                sqlx::query("UPDATE tracks SET file_size = ?, file_quality = ?, bit_depth = ?, sample_rate = ? WHERE id = ?")
                    .bind(*size as i64)
                    .bind(q.id)
                    .bind(f.bit_depth)
                    .bind(f.sample_rate)
                    .bind(t)
                    .execute(&mut *tx)
                    .await?;
            }
        }
        tx.commit().await?;
    }
    Ok(())
}

// ------------------------------------------------------------------ 2. the library, locally

/// MusicBrainz didn't answer: stop for now and try again soon.
fn is_busy(e: &impl std::fmt::Display) -> bool {
    e.to_string().contains(crate::musicbrainz::BUSY)
}

#[derive(sqlx::FromRow, Clone)]
struct FileRow {
    path: String,
    root_folder_id: i64,
    top: String,
    album_dir: String,
    artist_folder: bool,
    size: i64,
    disc: Option<i64>,
    number: Option<i64>,
    title: Option<String>,
    album: Option<String>,
    album_artist: Option<String>,
    release_group_mbid: Option<String>,
    artist_mbid: Option<String>,
    bit_depth: Option<i64>,
    sample_rate: Option<i64>,
    quality: Option<String>,
}

impl FileRow {
    fn info(&self) -> FileInfo {
        FileInfo {
            path: PathBuf::from(&self.path),
            size: self.size as u64,
            disc: self.disc,
            number: self.number,
            title: self.title.clone(),
            album: self.album.clone(),
            album_artist: self.album_artist.clone(),
            release_group_mbid: self.release_group_mbid.clone(),
            artist_mbid: self.artist_mbid.clone(),
            bit_depth: self.bit_depth,
            sample_rate: self.sample_rate,
            quality: self.quality.as_deref().map(quality::by_id).filter(|q| q.kind == "audio"),
            duration_ms: None,
        }
    }
}

/// Put the catalog's new files in the library from what they say themselves, without asking
/// anyone: each album folder becomes an album of its artist (by MusicBrainz ids in the tags
/// where there are any, else by name), each file a track. Quick: it's all in the database.
/// MusicBrainz links them afterwards (`link_artists`).
pub async fn build_local(state: &AppState) -> anyhow::Result<(usize, usize)> {
    let add_new = state.settings().await.library_scan_add_new;
    let rows: Vec<FileRow> = sqlx::query_as(
        "SELECT path, root_folder_id, top, album_dir, artist_folder, size, disc, number, title, album, album_artist, release_group_mbid, artist_mbid,
                bit_depth, sample_rate, quality FROM music_files WHERE status = 'new' ORDER BY album_dir, path",
    )
    .fetch_all(&state.db)
    .await?;
    let mut groups: Vec<Vec<FileRow>> = Vec::new();
    for row in rows {
        match groups.last_mut() {
            Some(g) if g[0].album_dir == row.album_dir => g.push(row),
            _ => groups.push(vec![row]),
        }
    }
    // "Ring Ring" before "Ring Ring (Deluxe Edition)" within an artist.
    groups.sort_by_key(|g| (g[0].top.clone(), g[0].album_dir.len()));
    let (mut albums, mut files) = (0, 0);
    for g in groups {
        match place_group(state, &g, add_new).await {
            Ok((new_album, n)) => {
                albums += new_album as usize;
                files += n;
            }
            Err(e) => {
                tracing::warn!(folder = %g[0].album_dir, "music library: {e:#}");
                mark_unmatched(state, "album_dir", &g[0].album_dir, &format!("{e:#}")).await?;
            }
        }
    }
    drop_empty_local_albums(state).await?;
    Ok((albums, files))
}

async fn mark_unmatched(state: &AppState, column: &str, value: &str, why: &str) -> anyhow::Result<()> {
    sqlx::query(&format!("UPDATE music_files SET status = 'unmatched', reason = ?, checked_at = ? WHERE {column} = ? AND status != 'matched'"))
        .bind(why)
        .bind(db::now())
        .bind(value)
        .execute(&state.db)
        .await?;
    Ok(())
}

/// One album folder into the library. Returns whether it made a new album, and how many files
/// it attached.
async fn place_group(state: &AppState, g: &[FileRow], add_new: bool) -> anyhow::Result<(bool, usize)> {
    let first = &g[0];
    let infos: Vec<FileInfo> = g.iter().map(FileRow::info).collect();
    let Some(artist) = local_artist(state, g, add_new).await? else {
        mark_unmatched(state, "album_dir", &first.album_dir, "not in the library (adding new folders is off in Settings → Media management)").await?;
        return Ok((false, 0));
    };
    let (album, created) = local_album(state, &artist, g).await?;
    if album.tracks_refreshed_at.is_none() && music::tracks(&state.db, album.id).await?.is_empty() {
        local_tracks(state, album.id, &infos).await?;
    }
    let attached = {
        // Renames move files while holding this: never attach a path mid-move.
        let _lock = ATTACH_LOCK.lock().await;
        let mut attached = attach(state, &artist, &album, &infos).await?;
        // Files the track list has no place for (bonus tracks, other versions): extra tracks
        // after the album's own, so everything on disk is in the library.
        let left: Vec<FileInfo> = infos.iter().filter(|f| !attached.iter().any(|(p, _)| *p == path_str(&f.path))).cloned().collect();
        if !left.is_empty() {
            extra_tracks(state, album.id, &left).await?;
            attached.extend(attach(state, &artist, &album, &left).await?);
        }
        attached
    };
    let now = db::now();
    for (path, track) in &attached {
        sqlx::query("UPDATE music_files SET status = 'matched', track_id = ?, reason = NULL, checked_at = ? WHERE path = ?")
            .bind(track)
            .bind(&now)
            .bind(path)
            .execute(&state.db)
            .await?;
    }
    mark_unmatched(state, "album_dir", &first.album_dir, &format!("not one of {}'s tracks, or that track has a file already", album.title)).await?;
    Ok((created, attached.len()))
}

/// The artist of an album folder: whose folder it is, else by the tags' MusicBrainz id, else by
/// name; a new one (local until MusicBrainz is asked) when there's none.
async fn local_artist(state: &AppState, g: &[FileRow], add_new: bool) -> anyhow::Result<Option<ArtistRow>> {
    let first = &g[0];
    if first.artist_folder
        && let Some(a) = sqlx::query_as::<_, ArtistRow>("SELECT * FROM artists WHERE path = ?").bind(&first.top).fetch_optional(&state.db).await?
    {
        return Ok(Some(a));
    }
    let tagged = most_common(g.iter().map(|f| f.artist_mbid.clone()));
    if let Some(m) = &tagged
        && let Some(a) = sqlx::query_as::<_, ArtistRow>("SELECT * FROM artists WHERE mbid = ?").bind(m).fetch_optional(&state.db).await?
    {
        return Ok(Some(a));
    }
    let tag_name = most_common(g.iter().map(|f| f.album_artist.clone()));
    let top_name = Path::new(&first.top).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let folder_name = if first.artist_folder {
        Some(top_name.clone())
    } else {
        top_name.split(" - ").next().map(|s| s.trim().to_string()).filter(|s| !s.is_empty() && *s != top_name)
    };
    // The tag spells the name better ("Elvis Presley" for a folder "Elvis PresleY") when they agree.
    let name = match (&folder_name, &tag_name) {
        (Some(f), Some(t)) if same_name(f, t) => t.clone(),
        (Some(f), _) if first.artist_folder => f.clone(),
        (_, Some(t)) => t.clone(),
        (Some(f), None) => f.clone(),
        (None, None) => anyhow::bail!("no artist name in the folder or the tags"),
    };
    let artists: Vec<ArtistRow> = sqlx::query_as("SELECT * FROM artists").fetch_all(&state.db).await?;
    if let Some(a) = artists.iter().find(|a| same_name(&a.name, &name)) {
        return Ok(Some(a.clone()));
    }
    if !add_new {
        return Ok(None);
    }
    let root = library::root_folder(&state.db, first.root_folder_id).await.map_err(|e| anyhow!("{e}"))?;
    let lib = crate::libraries::of_root(&state.db, root.id).await.map_err(|e| anyhow!("{e}"))?;
    let profile = match lib.and_then(|l| l.quality_profile_id) {
        Some(p) => p,
        None => library::profiles(&state.db)
            .await
            .map_err(|e| anyhow!("{e}"))?
            .into_iter()
            .find(|p| p.kind == "audio")
            .map(|p| p.id)
            .ok_or_else(|| anyhow!("create a music quality profile first"))?,
    };
    let path = if first.artist_folder {
        first.top.clone()
    } else {
        crate::library::join(&root.path, &crate::naming::artist_folder(&state.settings().await, &crate::naming::Artist { name: &name, mbid: "" }))
    };
    let mbid = tagged.unwrap_or_else(|| local_id(&[&name]));
    // Already on disk: not monitored (switch it on to look for what's missing).
    let id = sqlx::query(
        "INSERT INTO artists (mbid, name, sort_name, monitored, monitor_new, quality_profile_id, root_folder_id, path, source, added_at)
         VALUES (?, ?, '', 0, 'none', ?, ?, ?, 'scan', ?) ON CONFLICT(mbid) DO NOTHING",
    )
    .bind(&mbid)
    .bind(&name)
    .bind(profile)
    .bind(root.id)
    .bind(&path)
    .bind(db::now())
    .execute(&state.db)
    .await?
    .last_insert_rowid();
    let a: ArtistRow = if id > 0 {
        sqlx::query_as("SELECT * FROM artists WHERE id = ?").bind(id).fetch_one(&state.db).await?
    } else {
        sqlx::query_as("SELECT * FROM artists WHERE mbid = ?").bind(&mbid).fetch_one(&state.db).await?
    };
    Ok(Some(a))
}

/// The album an album folder holds: the one its other files are on already, else the artist's
/// album with the tags' release-group id or this title that has no files yet, else a new one.
async fn local_album(state: &AppState, artist: &ArtistRow, g: &[FileRow]) -> anyhow::Result<(AlbumRow, bool)> {
    let first = &g[0];
    // New files in a folder that's already an album (a track added later).
    if let Some(id) = sqlx::query_scalar::<_, i64>(
        "SELECT t.album_id FROM music_files mf JOIN tracks t ON t.id = mf.track_id WHERE mf.album_dir = ? AND mf.status = 'matched' LIMIT 1",
    )
    .bind(&first.album_dir)
    .fetch_optional(&state.db)
    .await?
    {
        return Ok((music::album_row(&state.db, id).await.map_err(|e| anyhow!("{e}"))?, false));
    }
    let albums = music::albums(&state.db, artist.id).await?;
    let files = music::album_files(&state.db, Some(artist.id)).await?;
    let empty = |a: &&AlbumRow| files.get(&a.id).is_none_or(|f| f.files == 0);
    let rg = most_common(g.iter().map(|f| f.release_group_mbid.clone()));
    if let Some(rg) = &rg
        && let Some(a) = albums.iter().filter(empty).find(|a| &a.mbid == rg)
    {
        return Ok((a.clone(), false));
    }
    let folder = Path::new(&first.album_dir).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let loose = first.artist_folder && first.album_dir == first.top;
    let tag_title = most_common(g.iter().map(|f| f.album.clone()));
    let (folder_title, year) = album_from_folder(&folder, &artist.name);
    let title = tag_title.clone().unwrap_or_else(|| if loose { format!("{} (loose tracks)", artist.name) } else { folder_title.clone() });
    let mut names: Vec<&str> = tag_title.iter().map(String::as_str).collect();
    if !loose {
        names.push(&folder);
    }
    let by_name = albums
        .iter()
        .filter(empty)
        .filter(|a| names.iter().any(|n| music_release::album_matches(n, &a.title, &artist.name)))
        .min_by_key(|a| (a.secondary_types != "[]", a.album_type != "Album", a.release_date.clone()));
    if let Some(a) = by_name {
        return Ok((a.clone(), false));
    }
    // A new album. Its id: the tags' release group (unless the artist has that album with files
    // already: this is another copy), else one made from its folder.
    let mbid = match rg {
        Some(rg) if !albums.iter().any(|a| a.mbid == rg) => rg,
        _ => local_id(&[&artist.name, &folder]),
    };
    let cover = if is_local(&mbid) { None } else { Some(crate::musicbrainz::cover_url(&mbid)) };
    let id = sqlx::query(
        "INSERT INTO albums (artist_id, mbid, title, album_type, secondary_types, release_date, cover_url, monitored, added_at)
         VALUES (?, ?, ?, 'Album', '[]', ?, ?, 1, ?) ON CONFLICT(artist_id, mbid) DO NOTHING",
    )
    .bind(artist.id)
    .bind(&mbid)
    .bind(&title)
    .bind(year.map(|y| y.to_string()))
    .bind(&cover)
    .bind(db::now())
    .execute(&state.db)
    .await?
    .last_insert_rowid();
    let album: AlbumRow = sqlx::query_as("SELECT * FROM albums WHERE artist_id = ? AND mbid = ?").bind(artist.id).bind(&mbid).fetch_one(&state.db).await?;
    if album.cover_url.is_none() {
        // The folder's own cover picture (served by /api/albums/{id}/cover).
        sqlx::query("UPDATE albums SET cover_url = ? WHERE id = ?").bind(format!("/api/albums/{}/cover", album.id)).bind(album.id).execute(&state.db).await?;
        if artist.image_url.is_none() {
            sqlx::query("UPDATE artists SET image_url = ? WHERE id = ? AND image_url IS NULL")
                .bind(format!("/api/albums/{}/cover", album.id))
                .bind(artist.id)
                .execute(&state.db)
                .await?;
        }
    }
    Ok((music::album_row(&state.db, album.id).await.map_err(|e| anyhow!("{e}"))?, id > 0))
}

/// Track rows from an album's files (number, disc and title from their tags, else their names),
/// for albums MusicBrainz hasn't given a track list yet. Tracks already there are kept.
async fn local_tracks(state: &AppState, album_id: i64, infos: &[FileInfo]) -> anyhow::Result<()> {
    let mut sorted: Vec<&FileInfo> = infos.iter().collect();
    sorted.sort_by(|a, b| (a.disc.unwrap_or(1), a.number.unwrap_or(i64::MAX), &a.path).cmp(&(b.disc.unwrap_or(1), b.number.unwrap_or(i64::MAX), &b.path)));
    let mut next = 1;
    let mut tx = state.db.begin().await?;
    for f in sorted {
        let number = f.number.unwrap_or(next);
        next = number + 1;
        let title = f.title.clone().unwrap_or_else(|| {
            let stem = f.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            // "01. Make It" → "Make It"
            stem.trim_start_matches(|c: char| c.is_ascii_digit() || " .-_".contains(c)).to_string()
        });
        sqlx::query("INSERT INTO tracks (album_id, disc, number, title) VALUES (?,?,?,?) ON CONFLICT(album_id, disc, number) DO NOTHING")
            .bind(album_id)
            .bind(f.disc.unwrap_or(1))
            .bind(number)
            .bind(title)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

// ------------------------------------------------------------------ 3. linking with MusicBrainz

/// Task: put the catalog's new files in the library (quick, local), then link artists with
/// MusicBrainz one by one (its pace: a few requests each), then fetch official track lists.
/// When MusicBrainz is busy it stops and starts again two minutes later.
pub async fn match_pending(state: &AppState) -> anyhow::Result<String> {
    let (albums, files) = build_local(state).await?;
    let linked = link_artists(state).await;
    let lists = if linked.1 { fetch_track_lists(state).await } else { "track lists later".into() };
    // Files the official track lists made room for.
    let (more_albums, more_files) = build_local(state).await?;
    Ok(format!("{} albums ({} files) added from disk; {}; {lists}", albums + more_albums, files + more_files, linked.0))
}

fn retry_soon(state: &AppState) {
    let st = state.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(120)).await;
        st.tasks.trigger("music_match");
    });
}

/// Link artists that MusicBrainz hasn't been asked about: find them (by the tags' id, else by
/// name), then fetch their details and albums and merge the albums found on disk into those.
/// Returns a summary and whether it got through all of them.
async fn link_artists(state: &AppState) -> (String, bool) {
    // Not found last time: try again after a week (MusicBrainz grows).
    let retry = db::ago(chrono::Duration::days(7));
    let todo: Vec<ArtistRow> =
        match sqlx::query_as("SELECT * FROM artists WHERE refreshed_at IS NULL OR (mbid LIKE 'local:%' AND refreshed_at < ?) ORDER BY name COLLATE NOCASE")
            .bind(&retry)
            .fetch_all(&state.db)
            .await
        {
            Ok(t) => t,
            Err(e) => return (format!("linking: {e}"), false),
        };
    if todo.is_empty() {
        return ("all artists linked".into(), true);
    }
    tracing::info!("music: linking {} artists with MusicBrainz", todo.len());
    let (mut linked, mut unknown) = (0, 0);
    for a in &todo {
        let started = std::time::Instant::now();
        match link_artist(state, a).await {
            Ok(true) => linked += 1,
            Ok(false) => unknown += 1,
            Err(e) if is_busy(&e) => {
                retry_soon(state);
                return (format!("{linked} artists linked; MusicBrainz is busy, the other {} in two minutes", todo.len() - linked - unknown), false);
            }
            Err(e) => {
                tracing::warn!(artist = %a.name, "linking: {e:#}");
                unknown += 1;
                let _ = sqlx::query("UPDATE artists SET refreshed_at = ? WHERE id = ?").bind(db::now()).bind(a.id).execute(&state.db).await;
            }
        }
        tracing::info!(artist = %a.name, "music: linked ({:.0}s)", started.elapsed().as_secs_f64());
    }
    (format!("{linked} artists linked, {unknown} not found on MusicBrainz"), true)
}

/// Ok(false): MusicBrainz doesn't know the artist (it stays as found on disk).
async fn link_artist(state: &AppState, a: &ArtistRow) -> anyhow::Result<bool> {
    let mut artist = a.clone();
    if is_local(&a.mbid) {
        if a.name.eq_ignore_ascii_case("various artists") {
            sqlx::query("UPDATE artists SET refreshed_at = ? WHERE id = ?").bind(db::now()).bind(a.id).execute(&state.db).await?;
            return Ok(false);
        }
        let Some(mbid) = find_artist(state, a).await? else {
            sqlx::query("UPDATE artists SET refreshed_at = ? WHERE id = ?").bind(db::now()).bind(a.id).execute(&state.db).await?;
            return Ok(false);
        };
        artist = adopt_mbid(state, a, &mbid).await?;
    }
    music::refresh_artist(state, artist.id).await.map_err(|e| anyhow!("{e}"))?;
    music::adopt_albums(state, artist.id).await.map_err(|e| anyhow!("{e}"))?;
    Ok(true)
}

/// The MusicBrainz id of an artist found on disk: from its files' tags, else by name (several of
/// one name told apart by which has these albums).
async fn find_artist(state: &AppState, a: &ArtistRow) -> anyhow::Result<Option<String>> {
    let tagged: Option<String> = sqlx::query_scalar(
        "SELECT mf.artist_mbid FROM music_files mf JOIN tracks t ON t.id = mf.track_id JOIN albums al ON al.id = t.album_id
         WHERE al.artist_id = ? AND mf.artist_mbid IS NOT NULL GROUP BY mf.artist_mbid ORDER BY COUNT(*) DESC LIMIT 1",
    )
    .bind(a.id)
    .fetch_optional(&state.db)
    .await?;
    if tagged.is_some() {
        return Ok(tagged);
    }
    let mb = music::mb(state);
    let hits = mb.search_artists(&a.name).await?;
    let same: Vec<_> = hits.into_iter().filter(|h| same_name(&h.name, &a.name)).take(3).collect();
    match same.len() {
        0 => Ok(None),
        1 => Ok(Some(same[0].id.clone())),
        _ => {
            let titles: Vec<String> = music::albums(&state.db, a.id).await?.into_iter().map(|x| x.title).collect();
            let mut best: Option<(usize, String)> = None;
            for h in &same {
                let groups = mb.release_groups(&h.id).await?;
                let n = titles.iter().filter(|t| groups.iter().any(|g| music_release::album_matches(t, &g.title, &h.name))).count();
                if n > 0 && best.as_ref().is_none_or(|(b, _)| n > *b) {
                    best = Some((n, h.id.clone()));
                }
            }
            Ok(best.map(|(_, id)| id))
        }
    }
}

/// Give an artist found on disk its MusicBrainz id. When the library has that artist already
/// (added by hand, or found twice under two spellings), the albums move over to it.
async fn adopt_mbid(state: &AppState, a: &ArtistRow, mbid: &str) -> anyhow::Result<ArtistRow> {
    let other: Option<ArtistRow> = sqlx::query_as("SELECT * FROM artists WHERE mbid = ? AND id != ?").bind(mbid).bind(a.id).fetch_optional(&state.db).await?;
    let Some(other) = other else {
        sqlx::query("UPDATE artists SET mbid = ? WHERE id = ?").bind(mbid).bind(a.id).execute(&state.db).await?;
        return music::artist_row(&state.db, a.id).await.map_err(|e| anyhow!("{e}"));
    };
    let mut tx = state.db.begin().await?;
    let theirs: Vec<(i64, String)> = sqlx::query_as("SELECT id, mbid FROM albums WHERE artist_id = ?").bind(other.id).fetch_all(&mut *tx).await?;
    for (id, album_mbid) in sqlx::query_as::<_, (i64, String)>("SELECT id, mbid FROM albums WHERE artist_id = ?").bind(a.id).fetch_all(&mut *tx).await? {
        // The same album on both: keep this one (it has the files) unless theirs has files too.
        if let Some((tid, _)) = theirs.iter().find(|(_, m)| *m == album_mbid) {
            let has_files: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM tracks WHERE album_id = ? AND file_path IS NOT NULL").bind(tid).fetch_one(&mut *tx).await?;
            if has_files > 0 {
                sqlx::query("UPDATE albums SET mbid = ? WHERE id = ?")
                    .bind(local_id(&[&a.name, &format!("{album_mbid}-{id}")]))
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
            } else {
                sqlx::query("DELETE FROM albums WHERE id = ?").bind(tid).execute(&mut *tx).await?;
            }
        }
        sqlx::query("UPDATE albums SET artist_id = ? WHERE id = ?").bind(other.id).bind(id).execute(&mut *tx).await?;
    }
    sqlx::query("UPDATE downloads SET artist_id = ? WHERE artist_id = ?").bind(other.id).bind(a.id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM artists WHERE id = ?").bind(a.id).execute(&mut *tx).await?;
    tx.commit().await?;
    music::artist_row(&state.db, other.id).await.map_err(|e| anyhow!("{e}"))
}

/// Tracks for files an album's track list has no place for: the file's own disc and number
/// when they're free, else after the last track of its disc.
async fn extra_tracks(state: &AppState, album_id: i64, infos: &[FileInfo]) -> anyhow::Result<()> {
    let mut taken: HashSet<(i64, i64)> =
        sqlx::query_as::<_, (i64, i64)>("SELECT disc, number FROM tracks WHERE album_id = ?").bind(album_id).fetch_all(&state.db).await?.into_iter().collect();
    let mut tx = state.db.begin().await?;
    for f in infos {
        let disc = f.disc.unwrap_or(1);
        let number = match f.number.filter(|n| !taken.contains(&(disc, *n))) {
            Some(n) => n,
            None => taken.iter().filter(|(d, _)| *d == disc).map(|(_, n)| *n).max().unwrap_or(0) + 1,
        };
        taken.insert((disc, number));
        let title = f.title.clone().unwrap_or_else(|| {
            let stem = f.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            stem.trim_start_matches(|c: char| c.is_ascii_digit() || " .-_".contains(c)).to_string()
        });
        sqlx::query("INSERT INTO tracks (album_id, disc, number, title) VALUES (?,?,?,?) ON CONFLICT(album_id, disc, number) DO NOTHING")
            .bind(album_id)
            .bind(disc)
            .bind(number)
            .bind(title)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// After linking: MusicBrainz's track lists for the albums still on the files' own, artist by
/// artist (a page of releases at a time where that's fewer requests). Stops when MusicBrainz is
/// busy; the next run carries on.
async fn fetch_track_lists(state: &AppState) -> String {
    let todo: Vec<(i64, i64)> = match sqlx::query_as(
        "SELECT a.artist_id, a.id FROM albums a WHERE a.tracks_refreshed_at IS NULL AND a.mbid NOT LIKE 'local:%'
           AND EXISTS (SELECT 1 FROM tracks t WHERE t.album_id = a.id AND t.file_path IS NOT NULL) ORDER BY a.artist_id",
    )
    .fetch_all(&state.db)
    .await
    {
        Ok(t) => t,
        Err(e) => return format!("track lists: {e}"),
    };
    if todo.is_empty() {
        return "track lists up to date".into();
    }
    let mut by_artist: Vec<(i64, Vec<i64>)> = Vec::new();
    for (artist, album) in todo {
        match by_artist.last_mut() {
            Some((a, list)) if *a == artist => list.push(album),
            _ => by_artist.push((artist, vec![album])),
        }
    }
    let total: usize = by_artist.iter().map(|(_, l)| l.len()).sum();
    let mut done = 0;
    for (artist, albums) in &by_artist {
        match music::refresh_track_lists(state, *artist, albums, usize::MAX).await {
            Ok(_) => {
                done += albums.len();
                // Files left over in these albums' folders (bonus tracks MusicBrainz's list has
                // and the files' own didn't): try them on the new list.
                for id in albums {
                    let _ = sqlx::query(
                        "UPDATE music_files SET status = 'new', reason = NULL WHERE status = 'unmatched' AND album_dir IN
                           (SELECT DISTINCT mf.album_dir FROM music_files mf JOIN tracks t ON t.id = mf.track_id WHERE t.album_id = ?)",
                    )
                    .bind(id)
                    .execute(&state.db)
                    .await;
                }
            }
            Err(e) if is_busy(&e) => {
                let st = state.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_secs(120)).await;
                    st.tasks.trigger("music_match");
                });
                break;
            }
            Err(e) => tracing::warn!(artist, "track lists: {e}"),
        }
    }
    format!("{done} of {total} MusicBrainz track lists fetched")
}

/// Give the album's tracks these files (tracks that already have a file keep it). Returns the
/// files attached, with their track.
async fn attach(state: &AppState, artist: &ArtistRow, album: &AlbumRow, infos: &[FileInfo]) -> anyhow::Result<Vec<(String, i64)>> {
    let tracks: Vec<music::TrackRow> = music::tracks(&state.db, album.id).await?.into_iter().filter(|t| t.file_path.is_none()).collect();
    if tracks.is_empty() {
        return Ok(vec![]);
    }
    let matched = music_import::match_tracks(&tracks, infos);
    let mut out = Vec::new();
    for (fi, ti) in &matched {
        let f = &infos[*fi];
        let q = music_import::pick_quality(quality::by_id("audio-unknown"), f.quality);
        let path = path_str(&f.path);
        sqlx::query("UPDATE tracks SET file_path = ?, file_size = ?, file_quality = ?, file_imported_at = ?, bit_depth = ?, sample_rate = ? WHERE id = ?")
            .bind(&path)
            .bind(f.size as i64)
            .bind(q.id)
            .bind(db::now())
            .bind(f.bit_depth)
            .bind(f.sample_rate)
            .bind(tracks[*ti].id)
            .execute(&state.db)
            .await?;
        out.push((path, tracks[*ti].id));
    }
    if !matched.is_empty() {
        // Found on disk for an artist the scan added: those albums are the ones to keep complete.
        if artist.source == "scan" {
            sqlx::query("UPDATE albums SET monitored = 1 WHERE id = ?").bind(album.id).execute(&state.db).await?;
        }
        let folder = infos[matched[0].0].path.parent().map(path_str).unwrap_or_default();
        history::add_music(
            &state.db,
            history::Entry {
                event: "found",
                media_type: Some("music"),
                title: format!("{} - {}", artist.name, album.display()),
                message: format!("{folder} ({} tracks)", matched.len()),
                ..Default::default()
            },
            Some(artist.id),
            Some(album.id),
        )
        .await;
        crate::music_requests::artist_changed(state, artist.id).await;
    }
    Ok(out)
}

// ------------------------------------------------------------------ progress

/// How far the catalog and linking are, for the music library page.
#[derive(Debug, Serialize)]
pub struct Progress {
    pub files: i64,
    /// Album folders on disk, and how many are in the library.
    pub albums: i64,
    pub matched_albums: i64,
    /// Album folders the library build hasn't got to yet.
    pub waiting_albums: i64,
    pub unmatched_albums: i64,
    /// Artists MusicBrainz hasn't been asked about yet.
    pub artists_to_link: i64,
    /// Albums still on their files' own track list.
    pub track_lists_to_fetch: i64,
    pub matching: bool,
}

pub async fn progress(state: &AppState) -> anyhow::Result<Progress> {
    let (files, albums, matched, waiting, unmatched): (i64, i64, i64, i64, i64) = sqlx::query_as(
        "SELECT COUNT(*), COUNT(DISTINCT album_dir),
                COUNT(DISTINCT CASE WHEN status = 'matched' THEN album_dir END),
                COUNT(DISTINCT CASE WHEN status = 'new' THEN album_dir END),
                COUNT(DISTINCT CASE WHEN status = 'unmatched' AND album_dir NOT IN (SELECT album_dir FROM music_files WHERE status = 'matched') THEN album_dir END)
         FROM music_files",
    )
    .fetch_one(&state.db)
    .await?;
    let artists_to_link: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM artists WHERE refreshed_at IS NULL").fetch_one(&state.db).await?;
    let track_lists_to_fetch: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM albums a WHERE a.tracks_refreshed_at IS NULL AND a.mbid NOT LIKE 'local:%'
           AND EXISTS (SELECT 1 FROM tracks t WHERE t.album_id = a.id AND t.file_path IS NOT NULL)",
    )
    .fetch_one(&state.db)
    .await?;
    let matching = state.tasks.list().iter().any(|t| t.name == "music_match" && t.running);
    Ok(Progress {
        files,
        albums,
        matched_albums: matched,
        waiting_albums: waiting,
        unmatched_albums: unmatched,
        artists_to_link,
        track_lists_to_fetch,
        matching,
    })
}

/// Album folders that couldn't go in the library (or files left over in one), for Settings →
/// Media management.
pub async fn unmatched(state: &AppState) -> anyhow::Result<Vec<Unmatched>> {
    let rows: Vec<(String, Option<String>, i64)> =
        sqlx::query_as("SELECT album_dir, MAX(reason), COUNT(*) FROM music_files WHERE status = 'unmatched' GROUP BY album_dir ORDER BY album_dir")
            .fetch_all(&state.db)
            .await?;
    Ok(rows
        .into_iter()
        .map(|(dir, why, n)| Unmatched {
            name: Path::new(&dir).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            path: dir,
            media_type: "music".into(),
            reason: format!("{} ({n} file{})", why.unwrap_or_default(), if n == 1 { "" } else { "s" }),
            duplicate_of: None,
        })
        .collect())
}
