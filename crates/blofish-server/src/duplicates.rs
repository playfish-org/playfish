// crates/blofish-server/src/duplicates.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Finds and removes extra copies of movies and series found in other folders.

//! Copies of movies and series that are already in the library: what the library scan found in
//! a root folder but could not add, because the library has that title in another folder (see
//! `scan::AnotherCopy`). Listing them shows both copies side by side; deleting removes the
//! extra copy from disk.
//!
//! Only paths on the current list can be deleted, never anything the library uses, and only
//! inside a root folder.
//!
//! For a movie, the extra copy can also be kept instead (`keep`): its video moves into the
//! movie's folder under the naming format, the old file is deleted, and the rest of the copy goes.
//!
//! Videos that aren't on TMDB (each its own library entry, matched by nothing) can be copies of
//! each other too: the library scan finds the identical ones ([`find_identical`]: the same size,
//! the same first and last MiB). Deleting such a copy deletes its file and its library entry, but
//! only while the copy kept is still on disk at the same size; keeping it deletes the other one.

use crate::history;
use crate::import::is_video;
use crate::library::{self, RootFolder};
use crate::naming;
use crate::parser;
use crate::quality;
use crate::rename::SIDECAR_EXT;
use crate::scan;
use crate::state::AppState;
use anyhow::{Context, anyhow, bail};
use once_cell::sync::Lazy;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Debug, Serialize)]
pub struct Duplicate {
    pub path: String,
    pub name: String,
    pub media_type: String,
    pub is_dir: bool,
    /// Bytes on disk (the whole folder for a folder).
    pub size: u64,
    pub videos: usize,
    /// Read from the largest video's name.
    pub quality: Option<String>,
    pub kept: Kept,
    /// This copy is of a higher quality than the one in the library.
    pub better: bool,
    /// The same file as the one kept, byte for byte (two videos not on TMDB): it is a library
    /// entry of its own, which goes with it.
    pub identical: bool,
    /// That entry.
    #[serde(skip)]
    pub copy_id: Option<i64>,
}

/// The copy the library uses.
#[derive(Debug, Serialize)]
pub struct Kept {
    pub id: i64,
    pub title: String,
    pub path: String,
    pub file_path: Option<String>,
    pub size: Option<i64>,
    pub quality: Option<String>,
    /// The kept video's file name (for a series: its folder's name), for showing.
    pub file_name: Option<String>,
}

#[derive(Debug, Serialize, Default)]
pub struct Outcome {
    pub deleted: usize,
    pub freed: u64,
    pub failed: Vec<Failure>,
}

#[derive(Debug, Serialize)]
pub struct Failure {
    pub path: String,
    pub error: String,
}

/// The duplicates the last library scan found that are still on disk.
pub async fn list(state: &AppState) -> anyhow::Result<Vec<Duplicate>> {
    let mut out = Vec::new();
    for u in scan::unmatched() {
        let Some(id) = u.duplicate_of else { continue };
        let Some(kept) = kept(state, &u.media_type, id).await? else { continue };
        let path = PathBuf::from(&u.path);
        let Ok(meta) = tokio::fs::metadata(&path).await else { continue };
        let (size, videos) = tokio::task::spawn_blocking({
            let path = path.clone();
            move || measure(&path)
        })
        .await?;
        let quality = videos.iter().max_by_key(|v| v.1).map(|v| parser::parse(&file_name(&v.0)).quality).filter(|q| q.id != "unknown");
        let kept = with_disk_facts(kept).await;
        let kept_rank = kept.quality.as_deref().map(|q| quality::by_id(q).rank);
        let better = matches!((&quality, kept_rank), (Some(q), Some(k)) if q.rank > k);
        out.push(Duplicate {
            name: u.name,
            media_type: u.media_type,
            is_dir: meta.is_dir(),
            size,
            videos: videos.len(),
            quality: quality.map(|q| q.name.to_string()),
            better,
            kept: Kept { quality: kept.quality.map(|q| quality::by_id(&q).name.to_string()), ..kept },
            path: u.path,
            identical: false,
            copy_id: None,
        });
    }
    let identical = IDENTICAL.lock().unwrap().clone();
    for (copy_id, kept_id) in identical {
        let row: Option<(Option<String>, Option<i64>)> =
            sqlx::query_as("SELECT file_path, file_size FROM movies WHERE id = ?").bind(copy_id).fetch_optional(&state.db).await?;
        let Some((Some(file), Some(size))) = row else { continue };
        let Some(kept) = kept(state, "movie", kept_id).await? else { continue };
        if !exists(Path::new(&file)).await {
            continue;
        }
        let quality = Some(parser::parse(&file_name(Path::new(&file))).quality).filter(|q| q.id != "unknown");
        out.push(Duplicate {
            name: file_name(Path::new(&file)),
            media_type: "movie".into(),
            is_dir: false,
            size: size as u64,
            videos: 1,
            quality: quality.map(|q| q.name.to_string()),
            better: false,
            kept: Kept { quality: kept.quality.as_deref().map(|q| quality::by_id(q).name.to_string()), ..kept },
            path: file,
            identical: true,
            copy_id: Some(copy_id),
        });
    }
    out.sort_by(|a, b| a.kept.title.to_lowercase().cmp(&b.kept.title.to_lowercase()).then(a.name.cmp(&b.name)));
    Ok(out)
}

/// title, year, path, file_path, file_size, file_quality
type MovieFile = (String, Option<i64>, String, Option<String>, Option<i64>, Option<String>);

async fn kept(state: &AppState, media_type: &str, id: i64) -> anyhow::Result<Option<Kept>> {
    if media_type == "movie" {
        let row: Option<MovieFile> =
            sqlx::query_as("SELECT title, year, path, file_path, file_size, file_quality FROM movies WHERE id = ?").bind(id).fetch_optional(&state.db).await?;
        Ok(row.map(|(title, year, path, file_path, size, quality)| Kept {
            id,
            title: year.map(|y| format!("{title} ({y})")).unwrap_or(title),
            path,
            file_name: file_path.as_deref().map(|f| file_name(Path::new(f))),
            file_path,
            size,
            quality,
        }))
    } else {
        let row: Option<(String, String, Option<i64>)> = sqlx::query_as(
            "SELECT s.title, s.path, (SELECT SUM(file_size) FROM (SELECT DISTINCT file_path, file_size FROM episodes WHERE series_id = s.id AND file_path IS NOT NULL)) FROM series s WHERE s.id = ?",
        )
        .bind(id)
        .fetch_optional(&state.db)
        .await?;
        Ok(row.map(|(title, path, size)| Kept { id, title, file_name: Some(file_name(Path::new(&path))), path, file_path: None, size, quality: None }))
    }
}

/// Fill what the database doesn't know about the kept copy (no file on record, say, after a
/// share dropped out) from its folder on disk: the largest video's size, quality and name.
async fn with_disk_facts(mut k: Kept) -> Kept {
    if k.size.is_some() && (k.quality.is_some() || k.file_path.is_none()) {
        return k;
    }
    let path = PathBuf::from(&k.path);
    let Ok((total, videos)) = tokio::task::spawn_blocking(move || measure(&path)).await else { return k };
    let biggest = videos.iter().max_by_key(|v| v.1);
    // One main video (samples and extras aside): a movie folder. A series folder keeps its
    // folder name and total size.
    let all_video: u64 = videos.iter().map(|v| v.1).sum();
    let single = biggest.filter(|v| v.1 * 10 >= all_video * 8);
    if k.file_path.is_none()
        && let Some((v, size)) = single
    {
        k.file_name = Some(file_name(v));
        k.size = Some(*size as i64);
    }
    if k.size.is_none() && total > 0 {
        k.size = Some(total as i64);
    }
    if k.quality.is_none() {
        k.quality = single.map(|v| parser::parse(&file_name(&v.0)).quality).filter(|q| q.id != "unknown").map(|q| q.id.to_string());
    }
    k
}

/// Delete these duplicates from disk. Each must be on the current list.
pub async fn delete(state: &AppState, paths: &[String]) -> anyhow::Result<Outcome> {
    let current = list(state).await?;
    let roots: Vec<RootFolder> = sqlx::query_as("SELECT id, path, media_type FROM root_folders").fetch_all(&state.db).await?;
    let _lock = scan::LIBRARY_LOCK.lock().await;
    let mut out = Outcome::default();
    for p in paths {
        let Some(d) = current.iter().find(|d| &d.path == p) else {
            out.failed.push(Failure { path: p.clone(), error: "not a known duplicate (run a library scan first)".into() });
            continue;
        };
        match delete_one(state, &roots, d).await {
            Ok(()) => {
                out.deleted += 1;
                out.freed += d.size;
                scan::forget_unmatched(&d.path);
                history::add(
                    &state.db,
                    history::Entry {
                        event: "deleted",
                        media_type: Some(if d.media_type == "movie" { "movie" } else { "tv" }),
                        movie_id: (d.media_type == "movie").then_some(d.kept.id),
                        series_id: (d.media_type == "tv").then_some(d.kept.id),
                        episode_id: None,
                        title: d.kept.title.clone(),
                        message: format!("Deleted the duplicate copy {} (the library keeps {})", d.path, d.kept.file_path.as_deref().unwrap_or(&d.kept.path)),
                    },
                )
                .await;
            }
            Err(e) => out.failed.push(Failure { path: d.path.clone(), error: format!("{e:#}") }),
        }
    }
    Ok(out)
}

async fn delete_one(state: &AppState, roots: &[RootFolder], d: &Duplicate) -> anyhow::Result<()> {
    if let Some(copy_id) = d.copy_id {
        return delete_entry(state, roots, copy_id, d.kept.id).await;
    }
    check(state, roots, d).await?;
    let path = Path::new(&d.path);
    let meta = tokio::fs::symlink_metadata(path).await.with_context(|| format!("{} is gone", d.path))?;
    if meta.is_dir() { tokio::fs::remove_dir_all(path).await } else { tokio::fs::remove_file(path).await }.with_context(|| format!("delete {}", d.path))
}

/// May `d` be deleted: directly in a root folder, and nothing the library uses inside it.
async fn check(state: &AppState, roots: &[RootFolder], d: &Duplicate) -> anyhow::Result<()> {
    let path = Path::new(&d.path);
    // Directly inside a root folder: never a root itself, never somewhere else.
    let parent = path.parent().map(|p| p.to_string_lossy().trim_end_matches('/').to_string()).unwrap_or_default();
    if !roots.iter().any(|r| r.path.trim_end_matches('/') == parent) {
        bail!("not directly inside a root folder");
    }
    // Nothing in the library may live in it.
    let inside = format!("{}/%", d.path);
    let used: i64 = sqlx::query_scalar(
        "SELECT (SELECT COUNT(*) FROM movies WHERE path = ?1 OR path LIKE ?2 OR file_path = ?1 OR file_path LIKE ?2)
              + (SELECT COUNT(*) FROM series WHERE path = ?1 OR path LIKE ?2)
              + (SELECT COUNT(*) FROM episodes WHERE file_path = ?1 OR file_path LIKE ?2)",
    )
    .bind(&d.path)
    .bind(&inside)
    .fetch_one(&state.db)
    .await?;
    if used > 0 {
        bail!("the library uses files in it");
    }
    Ok(())
}

// ------------------------------------------------------------------ keeping the other copy

#[derive(Debug, Serialize)]
pub struct KeepOutcome {
    pub title: String,
    /// Where the kept video now is.
    pub file: String,
    pub quality: String,
}

/// Make the library use this copy of a movie instead of the one it has. Order matters: the new
/// video is in the movie's folder before the old file is deleted, so a failure part-way never
/// leaves the movie without a file.
pub async fn keep(state: &AppState, path: &str) -> anyhow::Result<KeepOutcome> {
    let d = list(state).await?.into_iter().find(|d| d.path == path).ok_or_else(|| anyhow!("not a known duplicate (run a library scan first)"))?;
    if let Some(copy_id) = d.copy_id {
        // An identical copy: keeping it is deleting the other one.
        let roots: Vec<RootFolder> = sqlx::query_as("SELECT id, path, media_type FROM root_folders").fetch_all(&state.db).await?;
        let _lock = scan::LIBRARY_LOCK.lock().await;
        delete_entry(state, &roots, d.kept.id, copy_id).await?;
        history::add(
            &state.db,
            history::Entry {
                event: "deleted",
                media_type: Some("movie"),
                movie_id: Some(copy_id),
                series_id: None,
                episode_id: None,
                title: d.kept.title.clone(),
                message: format!("Kept the identical copy {}; deleted {}", d.path, d.kept.file_path.as_deref().unwrap_or(&d.kept.path)),
            },
        )
        .await;
        return Ok(KeepOutcome { title: d.kept.title, file: d.path, quality: d.quality.unwrap_or_else(|| "Unknown".into()) });
    }
    if d.media_type != "movie" {
        bail!("only for movies: for a series, delete the copy you don't want");
    }
    let roots: Vec<RootFolder> = sqlx::query_as("SELECT id, path, media_type FROM root_folders").fetch_all(&state.db).await?;
    let _lock = scan::LIBRARY_LOCK.lock().await;
    check(state, &roots, &d).await?;
    let m = library::movie_row(&state.db, d.kept.id).await?;
    let importing: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM downloads WHERE movie_id = ? AND status = 'importing'").bind(m.id).fetch_one(&state.db).await?;
    if importing > 0 {
        bail!("a download is being imported into {} right now; try again in a minute", m.display());
    }

    let (_, videos) = tokio::task::spawn_blocking({
        let p = PathBuf::from(&d.path);
        move || measure(&p)
    })
    .await?;
    let (video, size) = videos.into_iter().max_by_key(|v| v.1).ok_or_else(|| anyhow!("no video file in {}", d.path))?;
    let q = parser::parse(&file_name(&video)).quality;
    let set = state.settings().await;
    let ext = video.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let name = if set.rename_movies {
        let nm = naming::Movie { title: &m.title, year: m.year, imdb_id: m.imdb_id.as_deref(), tmdb_id: m.tmdb_id };
        format!("{}{ext}", naming::movie_file(&set, &nm, q.name))
    } else {
        file_name(&video)
    };
    let folder = PathBuf::from(&m.path);
    tokio::fs::create_dir_all(&folder).await.with_context(|| format!("create {}", folder.display()))?;
    let dest = folder.join(&name);
    let old = m.file_path.as_deref().map(PathBuf::from);
    if exists(&dest).await && old.as_deref() != Some(dest.as_path()) {
        bail!(
            "{} already exists and isn't the file the library has for {}; run a library scan, then look at this duplicate again",
            dest.display(),
            m.display()
        );
    }

    // 1. The new video in, beside the old one when they'd have the same name.
    let staging = if old.as_deref() == Some(dest.as_path()) { folder.join(format!(".blofish-keep-{name}")) } else { dest.clone() };
    tokio::fs::rename(&video, &staging).await.with_context(|| format!("move {} → {}", video.display(), staging.display()))?;
    // 2. The old file and its subtitles out.
    if let Some(old) = &old {
        for side in sidecars(old).await {
            let _ = tokio::fs::remove_file(side).await;
        }
        if exists(old).await {
            tokio::fs::remove_file(old).await.with_context(|| format!("delete {}", old.display()))?;
        }
    }
    if staging != dest {
        tokio::fs::rename(&staging, &dest).await.with_context(|| format!("rename {} → {}", staging.display(), dest.display()))?;
    }
    // 3. The new video's subtitles follow it.
    let (old_stem, new_stem) = (stem(&video), stem(&dest));
    for side in sidecars(&video).await {
        let rest = file_name(&side)[old_stem.len()..].to_string();
        let to = folder.join(format!("{new_stem}{rest}"));
        if !exists(&to).await {
            let _ = tokio::fs::rename(&side, &to).await;
        }
    }
    let dest_s = dest.to_string_lossy().into_owned();
    sqlx::query("UPDATE movies SET file_path = ?, file_size = ?, file_quality = ?, file_imported_at = ? WHERE id = ?")
        .bind(&dest_s)
        .bind(size as i64)
        .bind(q.id)
        .bind(crate::db::now())
        .bind(m.id)
        .execute(&state.db)
        .await?;
    // 4. What's left of the copy (its folder, release junk).
    if d.is_dir
        && let Err(e) = tokio::fs::remove_dir_all(&d.path).await
    {
        tracing::warn!("could not remove {}: {e}", d.path);
    }
    scan::forget_unmatched(&d.path);
    history::add(
        &state.db,
        history::Entry {
            event: "imported",
            media_type: Some("movie"),
            movie_id: Some(m.id),
            series_id: None,
            episode_id: None,
            title: m.display(),
            message: format!(
                "Kept the other copy: {} → {dest_s} ({}); deleted {}",
                video.display(),
                q.name,
                m.file_path.as_deref().unwrap_or("nothing (no file)")
            ),
        },
    )
    .await;
    crate::requests::refresh_availability(state, "movie", m.tmdb_id).await;
    crate::import::after_import(state, "movie", &m.path).await;
    Ok(KeepOutcome { title: m.display(), file: dest_s, quality: q.name.to_string() })
}

// ------------------------------------------------------------------ identical copies

/// Identical videos not on TMDB, as the last scan found them: (the copy, the entry kept).
static IDENTICAL: Lazy<Mutex<Vec<(i64, i64)>>> = Lazy::new(|| Mutex::new(Vec::new()));
/// A file's fingerprint (see `print`).
type Print = [u8; 32];
/// A file as it is: its path, size and when it was modified.
type FileAsIs = (String, u64, i64);
/// What's been read of each file: its fingerprint while it stays as it is.
static PRINTS: Lazy<Mutex<HashMap<FileAsIs, Print>>> = Lazy::new(|| Mutex::new(HashMap::new()));
/// How much of each end of a file is read for its fingerprint.
const END: u64 = 1 << 20;

/// A file's fingerprint: its size and its first and last MiB, hashed. Two videos alike in that are
/// the same file. Read once while the file stays as it is (same size, same time modified).
fn print(path: &str) -> std::io::Result<Print> {
    let meta = std::fs::metadata(path)?;
    let size = meta.len();
    let modified = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0);
    let key = (path.to_string(), size, modified);
    if let Some(p) = PRINTS.lock().unwrap().get(&key) {
        return Ok(*p);
    }
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    h.update(size.to_le_bytes());
    let mut head = vec![0; END.min(size) as usize];
    f.read_exact(&mut head)?;
    h.update(&head);
    if size > END {
        let tail_len = END.min(size - END);
        f.seek(SeekFrom::Start(size - tail_len))?;
        let mut tail = vec![0; tail_len as usize];
        f.read_exact(&mut tail)?;
        h.update(&tail);
    }
    let p: Print = h.finalize().into();
    PRINTS.lock().unwrap().insert(key, p);
    Ok(p)
}

/// A file name that looks like a copy of another ("… (1)", "… - Copy"): the one to let go of.
fn looks_copied(path: &str) -> bool {
    static COPY: Lazy<regex::Regex> = Lazy::new(|| regex::Regex::new(r"(?i)(\(\d{1,2}\)|[ _-]copy( ?\d+)?)$").unwrap());
    COPY.is_match(&stem(Path::new(path)))
}

/// Finds the identical copies among the videos not on TMDB (for the scan): files of the same size
/// are read (each once while it stays as it is). Of each set of identical ones the library keeps
/// the one not named like a copy, else the oldest entry. How many copies there are.
pub async fn find_identical(state: &AppState) -> anyhow::Result<usize> {
    let rows: Vec<(i64, String)> = sqlx::query_as(
        "SELECT id, file_path FROM movies WHERE tmdb_id IS NULL AND file_path IS NOT NULL AND file_size IN
           (SELECT file_size FROM movies WHERE tmdb_id IS NULL AND file_path IS NOT NULL AND file_size > 0 GROUP BY file_size HAVING COUNT(*) > 1)
         ORDER BY id",
    )
    .fetch_all(&state.db)
    .await?;
    let printed = tokio::task::spawn_blocking(move || {
        rows.into_iter()
            .filter_map(|(id, path)| match print(&path) {
                Ok(p) => Some((id, path, p)),
                Err(e) => {
                    tracing::debug!("{path}: can't read it to compare: {e}");
                    None
                }
            })
            .collect::<Vec<_>>()
    })
    .await?;
    let mut sets: HashMap<Print, Vec<(i64, String)>> = HashMap::new();
    for (id, path, p) in printed {
        sets.entry(p).or_default().push((id, path));
    }
    let mut pairs = Vec::new();
    for mut set in sets.into_values().filter(|s| s.len() > 1) {
        set.sort_by_key(|(id, path)| (looks_copied(path), *id));
        let kept = set[0].0;
        pairs.extend(set[1..].iter().map(|(id, _)| (*id, kept)));
    }
    pairs.sort();
    let n = pairs.len();
    *IDENTICAL.lock().unwrap() = pairs;
    Ok(n)
}

/// Deletes an identical copy's file (and its subtitles) and its library entry, once the copy that
/// stays (`other`) is checked to be on disk and still the same file.
async fn delete_entry(state: &AppState, roots: &[RootFolder], id: i64, other: i64) -> anyhow::Result<()> {
    let file_of = |id: i64| async move {
        let f: Option<(Option<String>,)> =
            sqlx::query_as("SELECT file_path FROM movies WHERE id = ? AND tmdb_id IS NULL").bind(id).fetch_optional(&state.db).await?;
        match f {
            Some((Some(path),)) => Ok::<_, anyhow::Error>(path),
            _ => bail!("not a video in the library any more (run a library scan first)"),
        }
    };
    let (path, other_path) = (file_of(id).await?, file_of(other).await?);
    if path == other_path || !roots.iter().any(|r| scan::under(&path, &r.path)) {
        bail!("not a copy inside a root folder");
    }
    let same = tokio::task::spawn_blocking({
        let (a, b) = (path.clone(), other_path.clone());
        move || Ok::<_, std::io::Error>(print(&a)? == print(&b)?)
    })
    .await?
    .with_context(|| format!("compare {path} with {other_path}"))?;
    if !same {
        bail!("{path} and {other_path} aren't the same file any more: nothing deleted; run a library scan");
    }
    for side in sidecars(Path::new(&path)).await {
        let _ = tokio::fs::remove_file(side).await;
    }
    tokio::fs::remove_file(&path).await.with_context(|| format!("delete {path}"))?;
    sqlx::query("DELETE FROM movies WHERE id = ?").bind(id).execute(&state.db).await?;
    // The rest of its set now copies the one that stays.
    let mut pairs = IDENTICAL.lock().unwrap();
    pairs.retain(|(copy, kept)| *copy != id && !(*copy == other && *kept == id));
    for (_, kept) in pairs.iter_mut().filter(|(_, kept)| *kept == id) {
        *kept = other;
    }
    Ok(())
}

/// Subtitles and .nfo next to a video that share its name.
async fn sidecars(video: &Path) -> Vec<PathBuf> {
    let (Some(dir), stem) = (video.parent(), stem(video)) else { return vec![] };
    let mut out = Vec::new();
    let Ok(mut rd) = tokio::fs::read_dir(dir).await else { return out };
    while let Ok(Some(e)) = rd.next_entry().await {
        let name = e.file_name().to_string_lossy().into_owned();
        let ext = Path::new(&name).extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
        if name.strip_prefix(&stem).is_some_and(|rest| rest.starts_with('.')) && SIDECAR_EXT.contains(&ext.as_str()) {
            out.push(e.path());
        }
    }
    out
}

fn stem(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

async fn exists(p: &Path) -> bool {
    tokio::fs::try_exists(p).await.unwrap_or(false)
}

/// Total bytes, and the video files with their sizes.
fn measure(path: &Path) -> (u64, Vec<(PathBuf, u64)>) {
    fn walk(p: &Path, depth: usize, total: &mut u64, videos: &mut Vec<(PathBuf, u64)>) {
        let Ok(meta) = std::fs::symlink_metadata(p) else { return };
        if meta.is_file() {
            *total += meta.len();
            if is_video(p) {
                videos.push((p.to_path_buf(), meta.len()));
            }
        } else if meta.is_dir() && depth < 6 {
            for e in std::fs::read_dir(p).into_iter().flatten().flatten() {
                walk(&e.path(), depth + 1, total, videos);
            }
        }
    }
    let (mut total, mut videos) = (0, Vec::new());
    walk(path, 0, &mut total, &mut videos);
    (total, videos)
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_are_the_same_file() {
        let dir = std::env::temp_dir().join(format!("blofish-dups-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let write = |name: &str, bytes: &[u8]| {
            let p = dir.join(name);
            std::fs::write(&p, bytes).unwrap();
            p.to_string_lossy().into_owned()
        };
        // Bigger than both ends together, smaller than one end, and the same size but different in
        // the middle only (not told apart: the middle isn't read) or at the end (told apart).
        let big: Vec<u8> = (0..3 * END as usize).map(|i| (i % 251) as u8).collect();
        let (a, b) = (write("a.mp4", &big), write("b (1).mp4", &big));
        assert_eq!(print(&a).unwrap(), print(&b).unwrap());
        let mut end = big.clone();
        *end.last_mut().unwrap() ^= 1;
        assert_ne!(print(&a).unwrap(), print(&write("c.mp4", &end)).unwrap());
        let (s1, s2) = (write("s1.mp4", b"small"), write("s2.mp4", b"small"));
        assert_eq!(print(&s1).unwrap(), print(&s2).unwrap());
        assert_ne!(print(&s1).unwrap(), print(&write("s3.mp4", b"smalL")).unwrap());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn names_like_a_copy() {
        assert!(looks_copied("/x/Scene (1).mp4"));
        assert!(looks_copied("/x/Scene - Copy.mp4"));
        assert!(looks_copied("/x/Scene - copy 2.mp4"));
        assert!(!looks_copied("/x/Scene.mp4"));
        assert!(!looks_copied("/x/Copycat (2015).mp4"));
    }
}
