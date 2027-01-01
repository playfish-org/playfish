// crates/blofish-server/src/scan.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Library scan that keeps the database in step with the media folders on disk.

//! Library scan: keeps the database in step with the media folders on disk, so Blofish knows
//! what you already have and never downloads it again.
//!
//! Network shares (NFS/SMB) don't report changes made from other machines, so instead of
//! waiting for file events the scan runs on a timer (Settings → Media Management), at start-up
//! and when a root folder is added. Each run:
//! - forgets files the database lists that are gone from disk,
//! - attaches video files in a library item's folder that the database doesn't know about,
//! - adds folders it doesn't know to the library, matched on TMDB by folder name
//!   ("Title (Year)", optionally with a "{tmdb-123}" tag).
//!
//! A root folder that can't be read, or is empty while the library says it holds files, is
//! skipped: an unmounted share must never empty the library.

use crate::db;
use crate::history;
use crate::library::{self, AddOptions, AddSeriesOptions, EpisodeRow, MonitorMode, MovieRow, RootFolder, SeriesRow};
use crate::parser;
use crate::requests;
use crate::state::AppState;
use anyhow::anyhow;
use libfish_scan::names::{self, Guess, identify};
use libfish_scan::plexmatch;
use once_cell::sync::Lazy;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Folders that didn't match on TMDB are retried after this long, not on every scan.
const RETRY_UNMATCHED: Duration = Duration::from_secs(24 * 3600);
/// How deep to look for video files inside a movie / series folder.
const MOVIE_DEPTH: usize = 3;
const SERIES_DEPTH: usize = 4;
/// How deep to look in a folder of videos that aren't on TMDB (collections nest).
const LOCAL_DEPTH: usize = 8;

/// Folder path → (when it last failed to match, why).
/// When a path failed to match, why, and the library entry it copies (if it's a duplicate).
type Failed = (Instant, String, Option<i64>);
static UNMATCHED: Lazy<Mutex<HashMap<String, Failed>>> = Lazy::new(|| Mutex::new(HashMap::new()));
/// Held while the scan runs and while files are renamed (rename.rs), so neither sees the other's
/// half-done work: a file mid-rename looks deleted to the scan.
pub static LIBRARY_LOCK: Lazy<tokio::sync::Mutex<()>> = Lazy::new(|| tokio::sync::Mutex::new(()));
/// What the last finished scan could not add.
static LAST_UNMATCHED: Lazy<Mutex<Vec<Unmatched>>> = Lazy::new(|| Mutex::new(Vec::new()));

/// A folder or file in a root folder that the scan could not add to the library.
#[derive(Debug, Clone, Serialize)]
pub struct Unmatched {
    pub path: String,
    pub name: String,
    pub media_type: String,
    pub reason: String,
    /// The library entry this is another copy of (see duplicates.rs).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duplicate_of: Option<i64>,
}

/// A folder or file that is another copy of something already in the library.
#[derive(Debug)]
struct AnotherCopy {
    what: &'static str,
    id: i64,
    path: String,
}

impl std::fmt::Display for AnotherCopy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "another copy of the {} in {}", self.what, self.path)
    }
}

impl std::error::Error for AnotherCopy {}

/// Forget a folder or file the scan could not add (it was deleted).
pub fn forget_unmatched(path: &str) {
    UNMATCHED.lock().unwrap().remove(path);
    LAST_UNMATCHED.lock().unwrap().retain(|u| u.path != path);
}

/// The folders and files the last scan could not add, sorted by name.
pub fn unmatched() -> Vec<Unmatched> {
    LAST_UNMATCHED.lock().unwrap().clone()
}

#[derive(Default)]
pub(crate) struct Report {
    pub added: usize,
    pub found: usize,
    pub missing: usize,
    pub removed: usize,
    /// Music files whose tags were (re)read into the catalog.
    pub catalogued: usize,
    /// Book and audiobook files whose tags were (re)read.
    pub book_files: usize,
    /// Books placed in the library from disk this scan.
    pub books_added: usize,
    pub unmatched: Vec<Unmatched>,
    /// Videos not on TMDB that are identical copies of another.
    pub identical: usize,
    pub problems: Vec<String>,
}

impl Report {
    fn summary(&self) -> String {
        let mut parts = vec![format!("{} added, {} files found, {} files gone", self.added, self.found, self.missing)];
        if self.removed > 0 {
            parts.push(format!("{} removed (folder deleted, not requested)", self.removed));
        }
        if self.identical > 0 {
            parts.push(format!("{} identical copies of videos (listed under the library's duplicates)", self.identical));
        }
        if !self.unmatched.is_empty() {
            parts.push(format!("{} could not be added (listed under Settings → Media Management)", self.unmatched.len()));
        }
        if self.catalogued > 0 {
            parts.push(format!("{} music files catalogued (matched with MusicBrainz in the background)", self.catalogued));
        }
        if self.books_added > 0 {
            parts.push(format!("{} books added from {} files (matched with Audible and OpenLibrary in the background)", self.books_added, self.book_files));
        } else if self.book_files > 0 {
            parts.push(format!("{} book files checked", self.book_files));
        }
        if !self.problems.is_empty() {
            parts.push(format!("skipped: {}", self.problems.join("; ")));
        }
        parts.join(". ")
    }
}

pub async fn run(state: &AppState) -> anyhow::Result<String> {
    let _lock = LIBRARY_LOCK.lock().await;
    let roots: Vec<RootFolder> = sqlx::query_as("SELECT id, path, media_type FROM root_folders ORDER BY id").fetch_all(&state.db).await?;
    if roots.is_empty() {
        return Ok("no root folders".into());
    }
    let add_new = state.settings().await.library_scan_add_new;
    let mut r = Report::default();
    let mut books_seen = false;
    for root in &roots {
        let entries = match list_dir(&root.path).await {
            Ok(e) => e,
            Err(e) => {
                r.problems.push(format!("{} ({e})", root.path));
                continue;
            }
        };
        let res = if root.media_type == "audiobook" || root.media_type == "book" {
            crate::book_scan::catalog(state, root, &entries, &mut r).await.map(|n| {
                r.book_files += n;
                books_seen = true;
            })
        } else if root.media_type == "music" {
            crate::music_scan::catalog(state, root, &entries, &mut r).await.map(|n| r.catalogued += n)
        } else if root.media_type == "movie" {
            scan_movies(state, root, &entries, add_new, &mut r).await
        } else {
            scan_series(state, root, &entries, add_new, &mut r).await
        };
        if let Err(e) = res {
            r.problems.push(format!("{} ({e:#})", root.path));
        }
    }
    // Videos not on TMDB that are the same file as another (see duplicates.rs).
    if roots.iter().any(|r| r.media_type == "movie") {
        match crate::duplicates::find_identical(state).await {
            Ok(n) => r.identical = n,
            Err(e) => r.problems.push(format!("comparing videos: {e:#}")),
        }
    }
    // New books: into the library now (quick, local), then linked with Audible / OpenLibrary.
    if books_seen || has_new_books(state).await {
        match crate::book_scan::build_local(state).await {
            Ok((books, files)) if files > 0 => {
                r.books_added += books;
                tracing::info!("books: {books} books ({files} files) added to the library from disk");
            }
            Ok(_) => {}
            Err(e) => tracing::warn!("book library: {e:#}"),
        }
        state.tasks.trigger("book_match");
    }
    // New music in the catalog: into the library now (quick, local), then linked with
    // MusicBrainz in the background.
    if r.catalogued > 0 || has_new_music(state).await {
        match crate::music_scan::build_local(state).await {
            Ok((albums, files)) if files > 0 => tracing::info!("music: {albums} albums ({files} files) added to the library from disk"),
            Ok(_) => {}
            Err(e) => tracing::warn!("music library: {e:#}"),
        }
        state.tasks.trigger("music_match");
    }
    let msg = r.summary();
    r.unmatched.sort_by_key(|u| u.name.to_lowercase());
    *LAST_UNMATCHED.lock().unwrap() = r.unmatched;
    if r.added + r.found + r.missing + r.removed + r.catalogued + r.book_files > 0 {
        tracing::info!("library scan: {msg}");
    }
    Ok(msg)
}

async fn has_new_books(state: &AppState) -> bool {
    sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM book_files WHERE status = 'new'").fetch_one(&state.db).await.is_ok_and(|n| n > 0)
}

async fn has_new_music(state: &AppState) -> bool {
    sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM music_files WHERE status = 'new'").fetch_one(&state.db).await.is_ok_and(|n| n > 0)
}

// ------------------------------------------------------------------ disk

pub(crate) use libfish_scan::disk::{
    DirEntry, Video, file_name, gone, is_extra, is_video, list_dir, norm, quality_of, skip_name, top_entry, under, videos_in, videos_under,
};

/// Is the root folder still there and not empty? Checked again right before forgetting files,
/// in case the share dropped out during the scan.
pub(crate) async fn root_ok(root: &RootFolder) -> bool {
    libfish_scan::disk::folder_ok(&root.path).await
}

fn log_found(media_type: &'static str, movie_id: Option<i64>, series_id: Option<i64>, title: String, message: String) -> history::Entry<'static> {
    history::Entry { event: "found", media_type: Some(media_type), movie_id, series_id, episode_id: None, title, message }
}

// ------------------------------------------------------------------ names → TMDB

async fn find_on_tmdb(state: &AppState, g: &Guess, media_type: &str) -> anyhow::Result<Option<i64>> {
    names::find_on_tmdb(&state.tmdb().await, g, media_type).await
}

/// Skip a folder that recently failed to match; returns the remembered reason.
pub(crate) fn recently_unmatched(path: &str) -> Option<(String, Option<i64>)> {
    let map = UNMATCHED.lock().unwrap();
    map.get(path).filter(|(at, ..)| at.elapsed() < RETRY_UNMATCHED).map(|(_, why, dup)| (why.clone(), *dup))
}

pub(crate) fn remember_unmatched(path: &str, why: String, duplicate_of: Option<i64>) {
    UNMATCHED.lock().unwrap().insert(path.to_string(), (Instant::now(), why, duplicate_of));
}

/// The first video profile (music profiles can't hold movies or series).
async fn default_profile(state: &AppState) -> anyhow::Result<i64> {
    let profiles = library::profiles(&state.db).await.map_err(|e| anyhow!("{e}"))?;
    profiles.iter().find(|p| p.kind == "video").map(|p| p.id).ok_or_else(|| anyhow!("create a quality profile first"))
}

// ------------------------------------------------------------------ removing what's gone

/// An entry the scan added whose folder and files are gone, which nobody requested and nothing
/// is downloading for, is removed from the library: it was only there because it was on disk.
/// Entries added by hand or by a request, or that someone has since changed or searched for
/// (see `library::adopt`), are kept and simply show as missing.
#[allow(clippy::too_many_arguments)]
async fn forget_if_gone(
    state: &AppState,
    root: &RootFolder,
    media_type: &str,
    id: i64,
    tmdb_id: Option<i64>,
    title: &str,
    path: &str,
    files: &[&str],
) -> anyhow::Result<bool> {
    if !gone(path).await {
        return Ok(false);
    }
    for f in files {
        if !gone(f).await {
            return Ok(false);
        }
    }
    let requested: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM requests WHERE media_type = ? AND tmdb_id = ? AND status IN ('pending','approved','available')")
            .bind(media_type)
            .bind(tmdb_id)
            .fetch_one(&state.db)
            .await?;
    let column = if media_type == "movie" { "movie_id" } else { "series_id" };
    let downloading: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM downloads WHERE {column} = ? AND status IN ('queued','downloading','importing')"))
        .bind(id)
        .fetch_one(&state.db)
        .await?;
    // Last: is the share still there? A share that dropped out must not empty the library.
    if requested > 0 || downloading > 0 || !root_ok(root).await {
        return Ok(false);
    }
    let table = if media_type == "movie" { "movies" } else { "series" };
    sqlx::query(&format!("DELETE FROM {table} WHERE id = ?")).bind(id).execute(&state.db).await?;
    history::add(
        &state.db,
        history::Entry {
            event: "deleted",
            media_type: Some(if media_type == "movie" { "movie" } else { "tv" }),
            movie_id: None,
            series_id: None,
            episode_id: None,
            title: title.to_string(),
            message: format!("{path} was deleted from disk and nobody requested it"),
        },
    )
    .await;
    Ok(true)
}

// ------------------------------------------------------------------ movies

async fn scan_movies(state: &AppState, root: &RootFolder, entries: &[DirEntry], add_new: bool, r: &mut Report) -> anyhow::Result<()> {
    let all: Vec<MovieRow> = sqlx::query_as("SELECT * FROM movies").fetch_all(&state.db).await?;
    let mine: Vec<&MovieRow> = all.iter().filter(|m| m.root_folder_id == root.id || under(&m.path, &root.path)).collect();
    if entries.is_empty() && mine.iter().any(|m| m.file_path.is_some()) {
        r.problems.push(format!("{} is empty: is the share mounted?", root.path));
        return Ok(());
    }
    for m in &mine {
        let files: Vec<&str> = m.file_path.as_deref().into_iter().collect();
        if m.source == "scan" && forget_if_gone(state, root, "movie", m.id, m.tmdb_id, &m.display(), &m.path, &files).await? {
            r.removed += 1;
            continue;
        }
        check_movie(state, root, m, r).await?;
    }
    if !add_new {
        return Ok(());
    }
    let again = rematch_local(state, root, &mine).await?;
    let all: Vec<&MovieRow> = all.iter().filter(|m| !again.contains(&m.id)).collect();
    let known_dirs: HashSet<String> = all.iter().map(|m| norm(&m.path)).collect();
    let known_files: HashSet<&str> = all.iter().filter_map(|m| m.file_path.as_deref()).collect();
    // Folders here holding videos that aren't on TMDB: new videos in them are added the same way.
    let local_dirs: HashSet<String> =
        all.iter().filter(|m| m.tmdb_id.is_none()).filter_map(|m| m.file_path.as_deref()).filter_map(|f| top_entry(&root.path, f)).collect();
    for e in entries {
        let key = e.path.to_string_lossy().into_owned();
        if known_dirs.contains(&norm(&key)) || known_files.contains(key.as_str()) || (!e.is_dir && !is_video(&e.path)) {
            continue;
        }
        if e.is_dir && local_dirs.contains(&norm(&key)) {
            match add_local(state, root, e, &known_files).await {
                Ok(n) => r.added += n,
                Err(err) => r.problems.push(format!("{key} ({err:#})")),
            }
            continue;
        }
        if let Some((why, duplicate_of)) = recently_unmatched(&key) {
            r.unmatched.push(Unmatched { path: key, name: e.name.clone(), media_type: "movie".into(), reason: why, duplicate_of });
            continue;
        }
        match add_movie_from_disk(state, root, e, &known_files).await {
            Ok(n) => r.added += n,
            Err(err) => {
                let why = format!("{err:#}");
                let duplicate_of = err.downcast_ref::<AnotherCopy>().map(|c| c.id);
                remember_unmatched(&key, why.clone(), duplicate_of);
                r.unmatched.push(Unmatched { path: key, name: e.name.clone(), media_type: "movie".into(), reason: why, duplicate_of });
            }
        }
    }
    Ok(())
}

/// Videos added as not on TMDB already looked up again since Blofish started.
static RECHECKED: Lazy<Mutex<HashSet<i64>>> = Lazy::new(|| Mutex::new(HashSet::new()));

/// Videos the scan added as not on TMDB whose name has a year, looked up on TMDB again once each
/// time Blofish starts (the matching learns to forgive more, TMDB gains titles: "Avatar - 1he Way
/// of Water (2022)" didn't match at first). One that matches now is taken out of the library, so
/// the scan adds it again as that movie, or lists it as another copy of the one already there.
/// Only a video that is all of what's on disk there (a loose file, or the one video in its
/// folder): a folder of several is a collection of its own. The ids taken out.
async fn rematch_local(state: &AppState, root: &RootFolder, mine: &[&MovieRow]) -> anyhow::Result<HashSet<i64>> {
    let mut out = HashSet::new();
    let top_of = |m: &MovieRow| m.file_path.as_deref().and_then(|f| top_entry(&root.path, f));
    for m in mine.iter().filter(|m| m.tmdb_id.is_none() && m.year.is_some() && m.source == "scan") {
        let (Some(file), Some(top)) = (m.file_path.as_deref(), top_of(m)) else { continue };
        if mine.iter().any(|o| o.id != m.id && top_of(o).as_deref() == Some(top.as_str())) || !RECHECKED.lock().unwrap().insert(m.id) {
            continue;
        }
        let loose = norm(file) == top;
        let name = if loose { Path::new(file).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default() } else { file_name(Path::new(&top)) };
        match match_movie(state, &name, Path::new(file)).await {
            Ok(Some(_)) => {
                sqlx::query("DELETE FROM movies WHERE id = ?").bind(m.id).execute(&state.db).await?;
                history::add(
                    &state.db,
                    history::Entry {
                        event: "deleted",
                        media_type: Some("movie"),
                        movie_id: None,
                        series_id: None,
                        episode_id: None,
                        title: m.display(),
                        message: format!("{file} is on TMDB after all: added again as that movie"),
                    },
                )
                .await;
                out.insert(m.id);
            }
            Ok(None) => {}
            // (Tried again next scan.)
            Err(e) => {
                RECHECKED.lock().unwrap().remove(&m.id);
                tracing::warn!("{file}: can't look it up on TMDB again: {e:#}");
            }
        }
    }
    Ok(out)
}

async fn check_movie(state: &AppState, root: &RootFolder, m: &MovieRow, r: &mut Report) -> anyhow::Result<()> {
    let mut has_file = m.file_path.is_some();
    if let Some(fp) = &m.file_path
        && gone(fp).await
        && root_ok(root).await
    {
        sqlx::query("UPDATE movies SET file_path = NULL, file_size = NULL, file_quality = NULL, file_imported_at = NULL WHERE id = ?")
            .bind(m.id)
            .execute(&state.db)
            .await?;
        history::add(
            &state.db,
            history::Entry {
                event: "missing",
                media_type: Some("movie"),
                movie_id: Some(m.id),
                series_id: None,
                episode_id: None,
                title: m.display(),
                message: format!("{fp} is gone from disk"),
            },
        )
        .await;
        r.missing += 1;
        has_file = false;
        requests::refresh_availability(state, "movie", m.tmdb_id).await;
    }
    // An extra picked as the movie's file (older scans did, when the real file was out of
    // sight for a moment): pick again, if there's a real video.
    if has_file
        && let Some(fp) = &m.file_path
        && is_extra(&m.path, fp)
        && let Some(best) = videos_in(Path::new(&m.path), MOVIE_DEPTH).await.into_iter().max_by_key(|v| v.size)
    {
        history::add(
            &state.db,
            history::Entry {
                event: "missing",
                media_type: Some("movie"),
                movie_id: Some(m.id),
                series_id: None,
                episode_id: None,
                title: m.display(),
                message: format!("{fp} is an extra, not the movie"),
            },
        )
        .await;
        attach_movie(state, m, &best).await?;
        r.found += 1;
        return Ok(());
    }
    if !has_file && let Some(best) = videos_in(Path::new(&m.path), MOVIE_DEPTH).await.into_iter().max_by_key(|v| v.size) {
        attach_movie(state, m, &best).await?;
        r.found += 1;
    }
    Ok(())
}

async fn attach_movie(state: &AppState, m: &MovieRow, v: &Video) -> anyhow::Result<()> {
    let q = quality_of(&v.path);
    let path = v.path.to_string_lossy().into_owned();
    sqlx::query("UPDATE movies SET file_path = ?, file_size = ?, file_quality = ?, file_imported_at = ? WHERE id = ?")
        .bind(&path)
        .bind(v.size as i64)
        .bind(q.id)
        .bind(db::now())
        .bind(m.id)
        .execute(&state.db)
        .await?;
    history::add(&state.db, log_found("movie", Some(m.id), None, m.display(), format!("{path} ({})", q.name))).await;
    requests::refresh_availability(state, "movie", m.tmdb_id).await;
    Ok(())
}

async fn match_movie(state: &AppState, folder: &str, video: &Path) -> anyhow::Result<Option<i64>> {
    names::match_movie(&state.tmdb().await, folder, video).await
}

/// How many movies it added: none when there are no video files; one for a movie on TMDB; each
/// video when they aren't on TMDB. Err: could not be added.
async fn add_movie_from_disk(state: &AppState, root: &RootFolder, e: &DirEntry, known: &HashSet<&str>) -> anyhow::Result<usize> {
    let (name, best) = if e.is_dir {
        let Some(best) = videos_in(&e.path, MOVIE_DEPTH).await.into_iter().max_by_key(|v| v.size) else {
            // (Only extras-looking videos, e.g. "Scenes/…": those may be videos not on TMDB.)
            return add_local(state, root, e, known).await;
        };
        (e.name.clone(), best)
    } else {
        let size = tokio::fs::metadata(&e.path).await.map(|m| m.len()).unwrap_or(0);
        let stem = e.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        (stem, Video { path: e.path.clone(), size })
    };
    // (A failed search is an error, tried again later; only "not on TMDB" adds it as it is.)
    // (A folder's .plexmatch, naming the film by an id, before a guess from its name.)
    let named = if e.is_dir { plexmatch::tmdb_id(&state.tmdb().await, &e.path, "movie").await? } else { None };
    let found = match named {
        Some(id) => Some(id),
        None => match_movie(state, &name, &best.path).await?,
    };
    let Some(tmdb_id) = found else { return add_local(state, root, e, known).await };
    if let Some((id, path)) =
        sqlx::query_as::<_, (i64, String)>("SELECT id, path FROM movies WHERE tmdb_id = ?").bind(tmdb_id).fetch_optional(&state.db).await?
    {
        return Err(AnotherCopy { what: "movie", id, path }.into());
    }
    let opts = AddOptions {
        tmdb_id,
        quality_profile_id: default_profile(state).await?,
        root_folder_id: root.id,
        // Already on disk: don't go looking for upgrades unless asked to.
        monitored: false,
        // A loose file gets a folder of its own when it is next replaced.
        path: e.is_dir.then(|| e.path.to_string_lossy().into_owned()),
    };
    let m = library::add_movie(state, &opts).await.map_err(|e| anyhow!("{e}"))?;
    library::set_source(&state.db, "movie", m.id, "scan").await.map_err(|e| anyhow!("{e}"))?;
    attach_movie(state, &m, &best).await?;
    Ok(1)
}

/// Videos that aren't on TMDB, added as they are (named after their file, or after their folder
/// when it holds just the one; a frame from the video is the poster): a loose file, or each video
/// in a folder that isn't in the library yet. Unmonitored: there's nothing to search for.
async fn add_local(state: &AppState, root: &RootFolder, e: &DirEntry, known: &HashSet<&str>) -> anyhow::Result<usize> {
    let videos = if e.is_dir {
        videos_under(&e.path, LOCAL_DEPTH, true).await
    } else {
        let size = tokio::fs::metadata(&e.path).await.map(|m| m.len()).unwrap_or(0);
        vec![Video { path: e.path.clone(), size }]
    };
    let one_in_folder = e.is_dir && videos.len() == 1;
    let profile = default_profile(state).await?;
    let mut added = 0;
    for v in videos.iter().filter(|v| !known.contains(v.path.to_string_lossy().as_ref())) {
        let name = if one_in_folder { e.name.clone() } else { v.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default() };
        let g = identify(&name);
        let title = if g.title.is_empty() { name.trim().to_string() } else { g.title };
        let path = v.path.to_string_lossy().into_owned();
        let id = sqlx::query(
            "INSERT INTO movies (tmdb_id, title, year, overview, monitored, quality_profile_id, root_folder_id, path, added_at, source)
             VALUES (NULL, ?, ?, '', 0, ?, ?, ?, ?, 'scan')",
        )
        .bind(&title)
        .bind(g.year)
        .bind(profile)
        .bind(root.id)
        .bind(&path)
        .bind(db::now())
        .execute(&state.db)
        .await?
        .last_insert_rowid();
        // Its picture: a frame from the video (images::frame), made when it's first shown.
        let frame = format!("/api/movies/{id}/frame");
        sqlx::query("UPDATE movies SET poster_url = ?, backdrop_url = ? WHERE id = ?").bind(&frame).bind(&frame).bind(id).execute(&state.db).await?;
        let m = library::movie_row(&state.db, id).await.map_err(|e| anyhow!("{e}"))?;
        attach_movie(state, &m, v).await?;
        added += 1;
    }
    Ok(added)
}

// ------------------------------------------------------------------ series

async fn scan_series(state: &AppState, root: &RootFolder, entries: &[DirEntry], add_new: bool, r: &mut Report) -> anyhow::Result<()> {
    let all: Vec<SeriesRow> = sqlx::query_as("SELECT * FROM series").fetch_all(&state.db).await?;
    let mine: Vec<&SeriesRow> = all.iter().filter(|s| s.root_folder_id == root.id || under(&s.path, &root.path)).collect();
    if entries.is_empty() && !mine.is_empty() {
        let files: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM episodes e JOIN series s ON s.id = e.series_id WHERE s.root_folder_id = ? AND e.file_path IS NOT NULL")
                .bind(root.id)
                .fetch_one(&state.db)
                .await?;
        if files > 0 {
            r.problems.push(format!("{} is empty: is the share mounted?", root.path));
            return Ok(());
        }
    }
    for s in &mine {
        if s.source == "scan" {
            let files: Vec<String> = sqlx::query_scalar("SELECT DISTINCT file_path FROM episodes WHERE series_id = ? AND file_path IS NOT NULL")
                .bind(s.id)
                .fetch_all(&state.db)
                .await?;
            let files: Vec<&str> = files.iter().map(String::as_str).collect();
            if forget_if_gone(state, root, "tv", s.id, Some(s.tmdb_id), &s.title, &s.path, &files).await? {
                r.removed += 1;
                continue;
            }
        }
        match check_match(state, s).await {
            Ok(Some(again)) => sync_series(state, root, &again, r).await?,
            Ok(None) => sync_series(state, root, s, r).await?,
            Err(e) => {
                r.problems.push(format!("{}: checking its match: {e:#}", s.title));
                sync_series(state, root, s, r).await?;
            }
        }
    }
    if !add_new {
        return Ok(());
    }
    let known_dirs: HashSet<String> = all.iter().map(|s| norm(&s.path)).collect();
    for e in entries.iter().filter(|e| e.is_dir) {
        let key = e.path.to_string_lossy().into_owned();
        if known_dirs.contains(&norm(&key)) {
            continue;
        }
        if let Some((why, duplicate_of)) = recently_unmatched(&key) {
            r.unmatched.push(Unmatched { path: key, name: e.name.clone(), media_type: "tv".into(), reason: why, duplicate_of });
            continue;
        }
        match add_series_from_disk(state, root, e, r).await {
            Ok(true) => r.added += 1,
            Ok(false) => {}
            Err(err) => {
                let why = format!("{err:#}");
                let duplicate_of = err.downcast_ref::<AnotherCopy>().map(|c| c.id);
                remember_unmatched(&key, why.clone(), duplicate_of);
                r.unmatched.push(Unmatched { path: key, name: e.name.clone(), media_type: "tv".into(), reason: why, duplicate_of });
            }
        }
    }
    Ok(())
}

/// The show on TMDB a series' files fit best, of those its folder's .plexmatch and its name
/// point to (and `now`, the one it is): (TMDB id, how many of the files it has). A .plexmatch can
/// be wrong ("Vikings (2013)"'s named the 2012 documentary), and so can a name's year
/// ("Battlestar Galactica (2003)" is the miniseries' year; the files are the series').
async fn best_fit(state: &AppState, dir: &Path, now: Option<i64>, episodes: &HashSet<(i64, i64)>) -> anyhow::Result<Option<(i64, usize)>> {
    let tmdb = state.tmdb().await;
    let mut ids: Vec<i64> = now.into_iter().collect();
    if let Some(id) = plexmatch::tmdb_id(&tmdb, dir, "tv").await? {
        ids.push(id);
    }
    let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if let Some(id) = find_on_tmdb(state, &identify(&name), "tv").await? {
        ids.push(id);
    }
    let mut best: Option<(i64, usize)> = None;
    let mut seen = HashSet::new();
    for id in ids.into_iter().filter(|i| seen.insert(*i)) {
        let fit = names::fit(&tmdb.tv(id).await?.seasons, episodes);
        // (The one it is now wins a tie: it's first.)
        if best.is_none_or(|(_, b)| fit > b) {
            best = Some((id, fit));
        }
    }
    Ok(best)
}

/// A series the scan found, checked against its files: when another show fits them clearly better
/// (see `best_fit`), it becomes that one. Its episodes without a file go (the other show's), the
/// rest stay and are filled in again. Only series with a .plexmatch, or whose episodes don't fit
/// their files, are looked up; each once while Blofish runs. Series added by hand are left as they
/// are. Some(the series): it moved.
async fn check_match(state: &AppState, s: &SeriesRow) -> anyhow::Result<Option<SeriesRow>> {
    if s.source != "scan" {
        return Ok(None);
    }
    let dir = Path::new(&s.path);
    let episodes = names::episodes_in(&videos_in(dir, SERIES_DEPTH).await);
    if episodes.len() < 3 {
        return Ok(None);
    }
    let have: HashSet<(i64, i64)> = sqlx::query_as::<_, (i64, i64)>("SELECT season, episode FROM episodes WHERE series_id = ?")
        .bind(s.id)
        .fetch_all(&state.db)
        .await?
        .into_iter()
        .collect();
    let fits = episodes.iter().filter(|k| have.contains(k)).count() * 2 >= episodes.len();
    if fits && plexmatch::read(dir).await.is_none() {
        return Ok(None);
    }
    static CHECKED: Lazy<Mutex<HashMap<i64, String>>> = Lazy::new(Default::default);
    let seen = format!("{} {}", s.tmdb_id, episodes.len());
    if CHECKED.lock().unwrap().get(&s.id) == Some(&seen) {
        return Ok(None);
    }
    let best = best_fit(state, dir, Some(s.tmdb_id), &episodes).await?;
    CHECKED.lock().unwrap().insert(s.id, seen);
    let Some((to, fit)) = best.filter(|(to, fit)| *to != s.tmdb_id && fit * 2 >= episodes.len()) else { return Ok(None) };
    if let Some(other) =
        sqlx::query_scalar::<_, String>("SELECT path FROM series WHERE tmdb_id = ? AND id != ?").bind(to).bind(s.id).fetch_optional(&state.db).await?
    {
        anyhow::bail!("its files are TMDB {to}'s, which is the series at {other} already");
    }
    tracing::info!(series = s.id, "{}: its files are TMDB {to}'s ({fit} of {}), not {}'s", s.title, episodes.len(), s.tmdb_id);
    sqlx::query("UPDATE series SET tmdb_id = ?, tvdb_id = NULL, imdb_id = NULL WHERE id = ?").bind(to).bind(s.id).execute(&state.db).await?;
    sqlx::query("DELETE FROM episodes WHERE series_id = ? AND file_path IS NULL").bind(s.id).execute(&state.db).await?;
    library::refresh_series(state, s.id, None).await.map_err(|e| anyhow!("{e}"))?;
    let again = library::series_row(&state.db, s.id).await.map_err(|e| anyhow!("{e}"))?;
    let message = format!("Matched again: its files are TMDB {to}'s ({fit} of {}), not {}'s", episodes.len(), s.tmdb_id);
    history::add(&state.db, log_found("tv", None, Some(s.id), again.title.clone(), message)).await;
    Ok(Some(again))
}

async fn add_series_from_disk(state: &AppState, root: &RootFolder, e: &DirEntry, r: &mut Report) -> anyhow::Result<bool> {
    let videos = videos_in(&e.path, SERIES_DEPTH).await;
    if !names::looks_like_series(&videos) {
        return Ok(false);
    }
    // (Of what its .plexmatch and its name point to, the show its files fit best.)
    let episodes = names::episodes_in(&videos);
    let (tmdb_id, _) = best_fit(state, &e.path, None, &episodes).await?.ok_or_else(|| anyhow!("no match on TMDB"))?;
    if let Some((id, path)) =
        sqlx::query_as::<_, (i64, String)>("SELECT id, path FROM series WHERE tmdb_id = ?").bind(tmdb_id).fetch_optional(&state.db).await?
    {
        return Err(AnotherCopy { what: "series", id, path }.into());
    }
    let opts = AddSeriesOptions {
        base: AddOptions {
            tmdb_id,
            quality_profile_id: default_profile(state).await?,
            root_folder_id: root.id,
            monitored: true,
            path: Some(e.path.to_string_lossy().into_owned()),
        },
        // Get new episodes as they air; don't backfill or upgrade what's already there.
        monitor: MonitorMode::Future,
        seasons: vec![],
    };
    let s = library::add_series(state, &opts).await.map_err(|e| anyhow!("{e}"))?;
    library::set_source(&state.db, "tv", s.id, "scan").await.map_err(|e| anyhow!("{e}"))?;
    sync_series(state, root, &s, r).await?;
    Ok(true)
}

async fn sync_series(state: &AppState, root: &RootFolder, s: &SeriesRow, r: &mut Report) -> anyhow::Result<()> {
    let mut eps: Vec<EpisodeRow> = library::episodes(&state.db, s.id).await?;
    let mut changed = false;

    // Files that are gone. Several episodes can share one file (multi-episode files).
    let mut is_gone: HashMap<String, bool> = HashMap::new();
    for e in &eps {
        if let Some(fp) = &e.file_path
            && !is_gone.contains_key(fp)
        {
            is_gone.insert(fp.clone(), gone(fp).await);
        }
    }
    let gone_eps: Vec<i64> = eps.iter().filter(|e| e.file_path.as_ref().is_some_and(|f| is_gone[f])).map(|e| e.id).collect();
    if !gone_eps.is_empty() && root_ok(root).await {
        for id in &gone_eps {
            sqlx::query("UPDATE episodes SET file_path = NULL, file_size = NULL, file_quality = NULL, file_imported_at = NULL WHERE id = ?")
                .bind(id)
                .execute(&state.db)
                .await?;
        }
        for e in eps.iter_mut().filter(|e| gone_eps.contains(&e.id)) {
            e.file_path = None;
        }
        history::add(
            &state.db,
            history::Entry {
                event: "missing",
                media_type: Some("tv"),
                movie_id: None,
                series_id: Some(s.id),
                episode_id: (gone_eps.len() == 1).then_some(gone_eps[0]),
                title: s.title.clone(),
                message: format!("{} episode file(s) are gone from disk", gone_eps.len()),
            },
        )
        .await;
        r.missing += gone_eps.len();
        changed = true;
    }

    // Files on disk the database doesn't know.
    let known: HashSet<String> = eps.iter().filter_map(|e| e.file_path.clone()).collect();
    let mut found = Vec::new();
    for v in videos_in(Path::new(&s.path), SERIES_DEPTH).await {
        let path = v.path.to_string_lossy().into_owned();
        if known.contains(&path) {
            continue;
        }
        // Anime files named by absolute number ("Show - 1071.mkv") when nothing else fits.
        let anime = || {
            let p = parser::parse(&file_name(&v.path));
            library::map_absolute(&eps, &p.absolute).map(|(s, e)| (s as i64, e.into_iter().map(i64::from).collect::<Vec<_>>()))
        };
        let Some((season, numbers)) = names::episode_of(&v.path).or_else(anime) else { continue };
        let q = quality_of(&v.path);
        for e in eps.iter_mut().filter(|e| e.season == season && numbers.contains(&e.episode) && e.file_path.is_none()) {
            sqlx::query("UPDATE episodes SET file_path = ?, file_size = ?, file_quality = ?, file_imported_at = ? WHERE id = ?")
                .bind(&path)
                .bind(v.size as i64)
                .bind(q.id)
                .bind(db::now())
                .bind(e.id)
                .execute(&state.db)
                .await?;
            e.file_path = Some(path.clone());
            found.push(e.code());
        }
    }
    if !found.is_empty() {
        let shown = if found.len() > 6 { format!("{} … {}", found[..3].join(", "), found[found.len() - 1]) } else { found.join(", ") };
        history::add(&state.db, log_found("tv", None, Some(s.id), s.title.clone(), format!("{} episode file(s): {shown}", found.len()))).await;
        r.found += found.len();
        changed = true;
    }
    if changed {
        requests::refresh_availability(state, "tv", s.tmdb_id).await;
    }
    Ok(())
}
