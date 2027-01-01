// crates/blofish-server/src/rename.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Previews and applies renames so library files match the naming formats.

//! Bring files already in the library in line with the naming formats (see naming.rs):
//! preview what would change, then do exactly that.
//!
//! A movie's or series' folder is renamed to its folder format, and each video file (with the
//! subtitles and .nfo next to it that share its name) to its file format, when renaming is on.
//! A loose movie file in the root folder moves into a folder of its own. An artist's folder is
//! renamed to the artist folder format, each album's folder (with its cover and anything else
//! in it) to the album folder format inside it, and each track to the track format. An
//! audiobook author's folder is renamed to the author folder format, each book's folder (with its
//! cover and anything else in it) moves into it under the book folder format, and a book that is
//! one file gets the book file format. Nothing is ever overwritten: a name already taken is
//! reported and skipped.
//!
//! Audiobooks are often saved twice (two tools, two spellings: "Title_ Sub.m4b" and
//! "Title꞉ Sub.m4b"). The extra copies are part of the plan, listed apart, and deleted with it:
//! a second file of the same recording in a book's folder, and a second folder of a book the
//! library has (the same Audible book, its files the same sizes).

use crate::db;
use crate::history;
use crate::library::{self, EpisodeRow, MovieRow, SeriesRow};
use crate::naming;
use crate::quality;
use crate::state::AppState;
use anyhow::{Context, anyhow, bail};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Files that travel with a video when they share its name ("Movie.en.srt", "Movie.nfo").
pub(crate) const SIDECAR_EXT: &[&str] = &["srt", "ass", "ssa", "sub", "idx", "sup", "vtt", "nfo", "lrc"];

#[derive(Debug, Serialize, Clone)]
pub struct Change {
    pub from: String,
    pub to: String,
    /// A folder that moves with all that's in it (an album's, a book's).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub folder: bool,
}

/// Something the rename deletes: an extra copy of a book.
#[derive(Debug, Serialize, Clone)]
pub struct Removal {
    pub path: String,
    /// "The same recording as …", "Another copy of …".
    pub why: String,
    /// The book it is a copy within, or (`whole`) the copy itself, whose library entry goes with it.
    #[serde(skip)]
    pub book_id: i64,
    #[serde(skip)]
    pub whole: bool,
}

/// What renaming one movie or series would do.
#[derive(Debug, Serialize)]
pub struct Plan {
    pub media_type: &'static str,
    pub id: i64,
    pub title: String,
    /// The folder as it is, and as it will be (the same when it stays).
    pub path: String,
    pub new_path: String,
    /// Files, as they are now → where they end up.
    pub files: Vec<Change>,
    /// Extra copies deleted (audiobooks).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removals: Vec<Removal>,
    /// Why something won't be renamed.
    pub problems: Vec<String>,
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.path == self.new_path && self.files.is_empty() && self.removals.is_empty()
    }
}

#[derive(Debug, Serialize, Default)]
pub struct Outcome {
    pub renamed: usize,
    pub failed: Vec<Failure>,
}

#[derive(Debug, Serialize)]
pub struct Failure {
    pub title: String,
    pub error: String,
}

// ------------------------------------------------------------------ planning

pub async fn plan_movie(state: &AppState, m: &MovieRow) -> anyhow::Result<Plan> {
    let set = state.settings().await;
    let mut plan = Plan {
        media_type: "movie",
        id: m.id,
        title: m.display(),
        path: m.path.clone(),
        new_path: m.path.clone(),
        files: vec![],
        removals: vec![],
        problems: vec![],
    };
    // A video that isn't on TMDB keeps the name it came with.
    if m.tmdb_id.is_none() {
        return Ok(plan);
    }
    let parent = Path::new(&m.path).parent().map(Path::to_path_buf).unwrap_or_default();
    let nm = naming::Movie { title: &m.title, year: m.year, imdb_id: m.imdb_id.as_deref(), tmdb_id: m.tmdb_id };
    let wanted = parent.join(naming::movie_folder(&set, &nm)).to_string_lossy().into_owned();
    let folder_exists = is_dir(&m.path).await;
    if wanted != m.path {
        if let Some(why) = folder_blocked(state, "movie", m.id, &m.path, &wanted, folder_exists).await? {
            plan.problems.push(why);
        } else {
            plan.new_path = wanted;
        }
    }
    let Some(fp) = m.file_path.as_deref() else { return Ok(plan) };
    if !is_file(fp).await {
        return Ok(plan);
    }
    let video = Path::new(fp);
    let name = if set.rename_movies {
        let q = quality::by_id(m.file_quality.as_deref().unwrap_or("unknown"));
        format!("{}{}", naming::movie_file(&set, &nm, q.name), dot_ext(video))
    } else {
        file_name(video)
    };
    // A loose file (not inside the movie's folder) moves into the folder.
    let dest = Path::new(&plan.new_path).join(&name);
    add_with_sidecars(&mut plan, video, &dest).await;
    Ok(plan)
}

pub async fn plan_series(state: &AppState, s: &SeriesRow) -> anyhow::Result<Plan> {
    let set = state.settings().await;
    let mut plan = Plan {
        media_type: "tv",
        id: s.id,
        title: s.title.clone(),
        path: s.path.clone(),
        new_path: s.path.clone(),
        files: vec![],
        removals: vec![],
        problems: vec![],
    };
    let parent = Path::new(&s.path).parent().map(Path::to_path_buf).unwrap_or_default();
    let nx = naming::Series { title: &s.title, year: s.year, imdb_id: s.imdb_id.as_deref(), tvdb_id: s.tvdb_id, tmdb_id: s.tmdb_id };
    let wanted = parent.join(naming::series_folder(&set, &nx)).to_string_lossy().into_owned();
    let folder_exists = is_dir(&s.path).await;
    if wanted != s.path {
        if !folder_exists {
            // Nothing on disk yet: the next import creates it under the new name.
            plan.new_path = wanted;
        } else if let Some(why) = folder_blocked(state, "tv", s.id, &s.path, &wanted, true).await? {
            plan.problems.push(why);
        } else {
            plan.new_path = wanted;
        }
    }
    let anime = crate::libraries::of_root(&state.db, s.root_folder_id).await?.is_some_and(|l| l.anime);
    // One file can hold several episodes.
    let mut files: BTreeMap<String, Vec<EpisodeRow>> = BTreeMap::new();
    for e in library::episodes(&state.db, s.id).await? {
        if let Some(fp) = e.file_path.clone() {
            files.entry(fp).or_default().push(e);
        }
    }
    for (fp, mut eps) in files {
        if !is_file(&fp).await {
            continue;
        }
        eps.sort_by_key(|e| (e.season, e.episode));
        let season = eps[0].season;
        let video = Path::new(&fp);
        let name = if set.rename_episodes && eps.iter().all(|e| e.season == season) {
            let q = quality::by_id(eps[0].file_quality.as_deref().unwrap_or("unknown"));
            let list: Vec<naming::Episode> = eps
                .iter()
                .map(|e| naming::Episode { episode: e.episode, absolute: e.absolute_number, title: &e.title, air_date: e.air_date.as_deref() })
                .collect();
            format!("{}{}", naming::episode_file(&set, &nx, season, &list, q.name, anime), dot_ext(video))
        } else {
            file_name(video)
        };
        let dest = Path::new(&plan.new_path).join(naming::season_folder(&set, season)).join(name);
        add_with_sidecars(&mut plan, video, &dest).await;
    }
    Ok(plan)
}

pub async fn plan_artist(state: &AppState, a: &crate::music::ArtistRow) -> anyhow::Result<Plan> {
    let set = state.settings().await;
    let mut plan = Plan {
        media_type: "music",
        id: a.id,
        title: a.name.clone(),
        path: a.path.clone(),
        new_path: a.path.clone(),
        files: vec![],
        removals: vec![],
        problems: vec![],
    };
    let parent = Path::new(&a.path).parent().map(Path::to_path_buf).unwrap_or_default();
    let na = naming::Artist { name: &a.name, mbid: &a.mbid };
    let wanted = parent.join(naming::artist_folder(&set, &na)).to_string_lossy().into_owned();
    let folder_exists = is_dir(&a.path).await;
    if wanted != a.path {
        if !folder_exists {
            plan.new_path = wanted;
        } else if let Some(why) = folder_blocked(state, "music", a.id, &a.path, &wanted, true).await? {
            plan.problems.push(why);
        } else {
            plan.new_path = wanted;
        }
    }
    for album in crate::music::albums(&state.db, a.id).await? {
        let mut tracks: Vec<crate::music::TrackRow> = Vec::new();
        for t in crate::music::tracks(&state.db, album.id).await? {
            if let Some(fp) = &t.file_path
                && is_file(fp).await
            {
                tracks.push(t);
            }
        }
        if tracks.is_empty() {
            continue;
        }
        let media = album_media(state, &tracks).await;
        let nb = naming::Album { title: &album.title, year: album.year(), album_type: &album.album_type, mbid: &album.mbid, media };
        let album_dir = Path::new(&plan.new_path).join(naming::album_folder(&set, &na, &nb));
        let discs = tracks
            .iter()
            .map(|t| t.disc)
            .max()
            .unwrap_or(1)
            .max(sqlx::query_scalar::<_, i64>("SELECT COALESCE(MAX(disc), 1) FROM tracks WHERE album_id = ?").bind(album.id).fetch_one(&state.db).await?);
        // Where the files are now; the album's folder moves as a whole when it holds just them.
        let dirs: std::collections::BTreeSet<PathBuf> =
            tracks.iter().filter_map(|t| Path::new(t.file_path.as_deref().unwrap_or_default()).parent().map(Path::to_path_buf)).collect();
        let mut base: Option<PathBuf> = None; // the album's folder after its move, if it moves
        if dirs.len() == 1 {
            let dir = dirs.iter().next().cloned().unwrap_or_default();
            let dir_s = dir.to_string_lossy().into_owned();
            let now = PathBuf::from(moved(&dir_s, &plan.path, &plan.new_path));
            let ours = tracks.iter().filter_map(|t| t.file_path.clone()).collect::<std::collections::HashSet<_>>();
            let only_ours = audio_in(&dir).await.iter().all(|f| ours.contains(f));
            if now != album_dir && Path::new(&dir_s) != Path::new(&a.path) && only_ours {
                let target = album_dir.to_string_lossy().into_owned();
                if is_dir(&target).await && !same_ignoring_case(&now.to_string_lossy(), &target) {
                    plan.problems.push(format!("{target} already exists, so {} keeps its folder", album.title));
                } else {
                    plan.files.push(Change { from: dir_s.clone(), to: target, folder: true });
                    base = Some(album_dir.clone());
                }
            } else if now == album_dir {
                base = Some(album_dir.clone());
            }
        }
        for t in &tracks {
            let fp = t.file_path.clone().unwrap_or_default();
            let file = Path::new(&fp);
            let name = if set.rename_tracks {
                let q = quality::by_id(t.file_quality.as_deref().unwrap_or("audio-unknown"));
                format!(
                    "{}{}",
                    naming::track_file(&set, &na, &nb, &naming::Track { disc: t.disc, number: t.number, title: &t.title }, discs, q.name),
                    dot_ext(file)
                )
            } else {
                file_name(file)
            };
            // From where the folder moves put it.
            let (from, to) = match &base {
                Some(b) => (b.join(file_name(file)), b.join(&name)),
                None => (file.to_path_buf(), album_dir.join(&name)),
            };
            if from != to {
                add_with_sidecars(&mut plan, &from, &to).await;
            }
        }
    }
    Ok(plan)
}

/// Bytes two copies of one recording may differ by (their tags: "Title: Sub" against "Title_ Sub").
const COPY_SLACK: i64 = 64 * 1024;

/// A file's name as letters and digits only, to know copies saved under other spellings
/// ("Title_ Sub [B0…].m4b", "Title꞉ Sub [B0…].m4b").
fn copy_key(path: &str) -> String {
    Path::new(path).file_stem().map(|s| s.to_string_lossy().chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()).unwrap_or_default()
}

/// A file and its size in bytes.
type Sized = (String, i64);

/// A book's audio files without the extra copies, and those apart: (copy, the file it copies).
fn split_copies(files: Vec<Sized>) -> (Vec<Sized>, Vec<(String, String)>) {
    let mut kept: Vec<Sized> = Vec::new();
    let mut copies = Vec::new();
    for (p, size) in files {
        let key = copy_key(&p);
        match kept.iter().find(|(k, s)| !key.is_empty() && copy_key(k) == key && (s - size).abs() <= COPY_SLACK) {
            Some((k, _)) => copies.push((p, k.clone())),
            None => kept.push((p, size)),
        }
    }
    (kept, copies)
}

/// Whether a book found on disk is another copy of one the library has: its files carry the
/// Audible id of another book on disk. `Ok`: why it can go; `Err`: why it stays (its files differ).
async fn copy_of(state: &AppState, b: &crate::books::BookRow, unit: &str, files: &[(String, i64)]) -> anyhow::Result<Option<Result<String, String>>> {
    if !crate::books::is_local(&b.key) {
        return Ok(None);
    }
    let asin: Option<String> = sqlx::query_scalar("SELECT MAX(asin) FROM book_files WHERE book_id = ?").bind(b.id).fetch_one(&state.db).await?;
    let Some(asin) = asin.filter(|a| !a.trim().is_empty()) else { return Ok(None) };
    let other: Option<(i64, String, String)> =
        sqlx::query_as("SELECT id, title, file_path FROM books WHERE key = ? AND id != ? AND file_path IS NOT NULL LIMIT 1")
            .bind(&asin)
            .bind(b.id)
            .fetch_optional(&state.db)
            .await?;
    let Some((other, title, at)) = other else { return Ok(None) };
    if !tokio::fs::try_exists(&at).await.unwrap_or(false) {
        return Ok(None);
    }
    let theirs: Vec<i64> = sqlx::query_scalar("SELECT size FROM book_files WHERE book_id = ?").bind(other).fetch_all(&state.db).await?;
    let same = files.iter().all(|(_, s)| theirs.iter().any(|t| (t - s).abs() <= COPY_SLACK));
    let (here, there) = (file_name(Path::new(unit)), file_name(Path::new(&at)));
    Ok(Some(if same {
        Ok(format!("Another copy of {title}, which stays in {there}"))
    } else {
        Err(format!("{here} is another copy of {title} ({there}) with different files, so it is left as it is"))
    }))
}

/// An audiobook author's folder, their books' folders inside it, the file of each book that is
/// one file, and the extra copies to delete.
pub async fn plan_author(state: &AppState, a: &crate::books::AuthorRow) -> anyhow::Result<Plan> {
    let set = state.settings().await;
    let root = library::root_folder(&state.db, a.root_folder_id).await.map_err(|e| anyhow!("{e}"))?;
    let mut plan = Plan {
        media_type: "audiobook",
        id: a.id,
        title: a.name.clone(),
        path: a.path.clone(),
        new_path: a.path.clone(),
        files: vec![],
        removals: vec![],
        problems: vec![],
    };
    let na = naming::Author { name: &a.name };
    let wanted = Path::new(&root.path).join(naming::author_folder(&set, &na)).to_string_lossy().into_owned();
    if wanted != a.path {
        let exists = is_dir(&a.path).await;
        let shared: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM authors WHERE id != ? AND path = ?").bind(a.id).bind(&wanted).fetch_one(&state.db).await?;
        if shared > 0 {
            plan.problems.push(format!("Another author's folder is {wanted}, so this one keeps its name"));
        } else if !exists {
            plan.new_path = wanted;
        } else if let Some(why) = folder_blocked(state, "audiobook", a.id, &a.path, &wanted, true).await? {
            plan.problems.push(why);
        } else {
            plan.new_path = wanted;
        }
    }
    let mut taken = std::collections::HashSet::new();
    for b in crate::books::books_of(&state.db, a.id).await? {
        let Some(unit) = b.file_path.clone() else { continue };
        let rows: Vec<(String, i64)> =
            sqlx::query_as("SELECT path, size FROM book_files WHERE book_id = ? ORDER BY path").bind(b.id).fetch_all(&state.db).await?;
        let mut on_disk = Vec::new();
        for (p, size) in rows {
            let ext = Path::new(&p).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            if crate::book_scan::AUDIO_EXT.contains(&ext.as_str()) && is_file(&p).await {
                on_disk.push((p, size));
            }
        }
        if on_disk.is_empty() {
            continue;
        }
        let (files, copies) = split_copies(on_disk);
        match copy_of(state, &b, &unit, &files).await? {
            Some(Ok(why)) => {
                plan.removals.push(Removal { path: unit.clone(), why, book_id: b.id, whole: true });
                continue;
            }
            Some(Err(why)) => {
                plan.problems.push(why);
                continue;
            }
            None => {}
        }
        for (copy, of) in copies {
            plan.removals.push(Removal { path: copy, why: format!("The same recording as {}", file_name(Path::new(&of))), book_id: b.id, whole: false });
        }
        let narrators: Vec<String> = serde_json::from_str(&b.narrators).unwrap_or_default();
        let nb = naming::Book {
            title: &b.title,
            subtitle: &b.subtitle,
            series: b.series.as_deref(),
            position: b.series_position.as_deref(),
            year: b.year(),
            narrator: narrators.first().map(String::as_str),
        };
        let dir = Path::new(&plan.new_path).join(naming::book_folder(&set, &na, &nb));
        let dir_s = dir.to_string_lossy().into_owned();
        if !taken.insert(dir_s.to_lowercase()) {
            plan.problems.push(format!("{} would have the same folder as another of the author's books, so it keeps its name", b.title));
            continue;
        }
        // One file: the book file format (when renaming books is on); several (parts): as they are.
        let single = files.len() == 1 && set.rename_books;
        let name_of = |p: &str| {
            if single {
                let q = quality::by_id(crate::book_scan::file_quality(Path::new(p)));
                format!("{}{}", naming::book_file(&set, &na, &nb, q.name), dot_ext(Path::new(p)))
            } else {
                file_name(Path::new(p))
            }
        };
        if is_dir(&unit).await {
            let now = moved(&unit, &plan.path, &plan.new_path);
            if now != dir_s {
                if is_dir(&dir_s).await && !same_ignoring_case(&now, &dir_s) {
                    plan.problems.push(format!("{dir_s} already exists, so {} keeps its folder", b.title));
                    continue;
                }
                let like = format!("{}/%", unit.trim_end_matches('/').replace('%', "\\%").replace('_', "\\_"));
                let others: i64 =
                    sqlx::query_scalar("SELECT COUNT(*) FROM book_files WHERE (book_dir = ? OR path LIKE ? ESCAPE '\\') AND (book_id IS NULL OR book_id != ?)")
                        .bind(&unit)
                        .bind(&like)
                        .bind(b.id)
                        .fetch_one(&state.db)
                        .await?;
                if others > 0 {
                    plan.problems.push(format!("{} also holds other books, so it keeps its name", file_name(Path::new(&unit))));
                    continue;
                }
                plan.files.push(Change { from: unit.clone(), to: dir_s.clone(), folder: true });
            }
            for (p, _) in &files {
                let rel = p.strip_prefix(&format!("{}/", unit.trim_end_matches('/'))).unwrap_or(p);
                let (from, to) = (dir.join(rel), dir.join(name_of(p)));
                if from != to {
                    plan.files.push(Change { from: from.to_string_lossy().into_owned(), to: to.to_string_lossy().into_owned(), folder: false });
                }
            }
        } else {
            // A book that is one file, loose: into a folder of its own.
            let to = dir.join(name_of(&unit)).to_string_lossy().into_owned();
            if to != unit {
                plan.files.push(Change { from: unit.clone(), to, folder: false });
            }
        }
    }
    Ok(plan)
}

/// The album's audio details, from what import or scan stored; files from before that was
/// stored are read (one per album) and remembered.
async fn album_media(state: &AppState, tracks: &[crate::music::TrackRow]) -> naming::MediaInfo {
    if tracks.iter().all(|t| t.sample_rate.is_none())
        && let Some(fp) = tracks.iter().find_map(|t| t.file_path.clone())
    {
        let path = PathBuf::from(&fp);
        if let Ok(info) = tokio::task::spawn_blocking(move || crate::music_import::read_file(&path, 0)).await {
            for t in tracks {
                let _ = sqlx::query("UPDATE tracks SET bit_depth = ?, sample_rate = ? WHERE id = ?")
                    .bind(info.bit_depth)
                    .bind(info.sample_rate)
                    .bind(t.id)
                    .execute(&state.db)
                    .await;
            }
            return crate::music_import::album_media(tracks.iter().map(|t| (info.bit_depth, info.sample_rate, t.file_quality.as_deref())));
        }
    }
    crate::music_import::album_media(tracks.iter().map(|t| (t.bit_depth, t.sample_rate, t.file_quality.as_deref())))
}

/// Audio files right inside `dir`.
async fn audio_in(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let Ok(mut rd) = tokio::fs::read_dir(dir).await else { return out };
    while let Ok(Some(e)) = rd.next_entry().await {
        if crate::music_import::is_audio(&e.path()) {
            out.push(e.path().to_string_lossy().into_owned());
        }
    }
    out
}

/// Why the folder can't become `wanted`, if it can't.
async fn folder_blocked(state: &AppState, media_type: &str, id: i64, current: &str, wanted: &str, exists: bool) -> anyhow::Result<Option<String>> {
    if is_dir(wanted).await && !same_ignoring_case(current, wanted) {
        return Ok(Some(format!("{wanted} already exists")));
    }
    if !exists {
        return Ok(None);
    }
    // Another library entry keeps files in this folder: moving it would lose them.
    let prefix = format!("{}/%", current.trim_end_matches('/'));
    let others: i64 = if media_type == "movie" {
        sqlx::query_scalar("SELECT COUNT(*) FROM movies WHERE id != ? AND (path = ? OR path LIKE ? OR file_path LIKE ?)")
            .bind(id)
            .bind(current)
            .bind(&prefix)
            .bind(&prefix)
            .fetch_one(&state.db)
            .await?
    } else if media_type == "audiobook" {
        sqlx::query_scalar("SELECT COUNT(*) FROM authors WHERE id != ? AND (path = ? OR path LIKE ?)")
            .bind(id)
            .bind(current)
            .bind(&prefix)
            .fetch_one(&state.db)
            .await?
    } else if media_type == "music" {
        sqlx::query_scalar("SELECT COUNT(*) FROM artists WHERE id != ? AND (path = ? OR path LIKE ?)")
            .bind(id)
            .bind(current)
            .bind(&prefix)
            .fetch_one(&state.db)
            .await?
    } else {
        sqlx::query_scalar("SELECT COUNT(*) FROM series WHERE id != ? AND (path = ? OR path LIKE ?)")
            .bind(id)
            .bind(current)
            .bind(&prefix)
            .fetch_one(&state.db)
            .await?
    };
    Ok((others > 0).then(|| format!("{current} also holds another library entry, so it keeps its name")))
}

/// The video and its sidecars, where their names change (a file that only moves along with its
/// folder isn't listed). `from` is where they are now.
async fn add_with_sidecars(plan: &mut Plan, video: &Path, dest: &Path) {
    let mut push = |from: String, to: String| {
        if moved(&from, &plan.path, &plan.new_path) != to {
            plan.files.push(Change { from, to, folder: false });
        }
    };
    push(video.to_string_lossy().into_owned(), dest.to_string_lossy().into_owned());
    let (Some(dir), Some(stem), Some(new_stem)) = (video.parent(), video.file_stem(), dest.file_stem()) else { return };
    let (stem, new_stem) = (stem.to_string_lossy().into_owned(), new_stem.to_string_lossy().into_owned());
    let Ok(mut rd) = tokio::fs::read_dir(dir).await else { return };
    while let Ok(Some(entry)) = rd.next_entry().await {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(rest) = name.strip_prefix(&stem) else { continue };
        let ext = Path::new(&name).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if !rest.starts_with('.') || !SIDECAR_EXT.contains(&ext.as_str()) {
            continue;
        }
        push(entry.path().to_string_lossy().into_owned(), dest.with_file_name(format!("{new_stem}{rest}")).to_string_lossy().into_owned());
    }
}

// ------------------------------------------------------------------ doing

/// Carry out a plan made just now. Holds the library lock so a scan doesn't see the files
/// half-moved and mark them gone.
pub async fn apply(state: &AppState, plan: &Plan) -> anyhow::Result<()> {
    if plan.is_empty() {
        return Ok(());
    }
    let _lock = crate::scan::LIBRARY_LOCK.lock().await;
    let _attach = crate::music_scan::ATTACH_LOCK.lock().await;
    let busy: i64 = sqlx::query_scalar(&format!(
        "SELECT COUNT(*) FROM downloads WHERE {} = ? AND status = 'importing'",
        match plan.media_type {
            "movie" => "movie_id",
            "music" => "artist_id",
            "audiobook" => "author_id",
            _ => "series_id",
        }
    ))
    .bind(plan.id)
    .fetch_one(&state.db)
    .await?;
    if busy > 0 {
        bail!("a download is being imported into it right now; try again in a minute");
    }

    // 0. Extra copies (audiobooks), from where they are now.
    for r in &plan.removals {
        remove_copy(state, r).await?;
    }

    // 1. The folder.
    if plan.new_path != plan.path {
        if is_dir(&plan.path).await {
            rename(Path::new(&plan.path), Path::new(&plan.new_path)).await?;
        }
        let table = match plan.media_type {
            "movie" => "movies",
            "music" => "artists",
            "audiobook" => "authors",
            _ => "series",
        };
        sqlx::query(&format!("UPDATE {table} SET path = ? WHERE id = ?")).bind(&plan.new_path).bind(plan.id).execute(&state.db).await?;
        // Paths in the database that pointed into the old folder.
        if plan.media_type == "movie" {
            let fp: Option<String> = sqlx::query_scalar("SELECT file_path FROM movies WHERE id = ?").bind(plan.id).fetch_one(&state.db).await?;
            if let Some(fp) = fp {
                sqlx::query("UPDATE movies SET file_path = ? WHERE id = ?")
                    .bind(moved(&fp, &plan.path, &plan.new_path))
                    .bind(plan.id)
                    .execute(&state.db)
                    .await?;
            }
        } else if plan.media_type == "music" {
            move_track_paths(state, &plan.path, &plan.new_path).await?;
        } else if plan.media_type == "audiobook" {
            move_book_paths(state, &plan.path, &plan.new_path).await?;
        } else {
            for (id, fp) in sqlx::query_as::<_, (i64, String)>("SELECT id, file_path FROM episodes WHERE series_id = ? AND file_path IS NOT NULL")
                .bind(plan.id)
                .fetch_all(&state.db)
                .await?
            {
                sqlx::query("UPDATE episodes SET file_path = ? WHERE id = ?").bind(moved(&fp, &plan.path, &plan.new_path)).bind(id).execute(&state.db).await?;
            }
        }
    }

    // 2. The files, from wherever the folder rename left them.
    let mut emptied: Vec<PathBuf> = Vec::new();
    for c in &plan.files {
        let from = moved(&c.from, &plan.path, &plan.new_path);
        if from == c.to {
            continue;
        }
        if is_file(&c.to).await && !same_ignoring_case(&from, &c.to) {
            bail!("{} already exists", c.to);
        }
        if let Some(dir) = Path::new(&c.to).parent() {
            tokio::fs::create_dir_all(dir).await.with_context(|| format!("create {}", dir.display()))?;
        }
        let is_folder = is_dir(&from).await;
        if is_folder && is_dir(&c.to).await && !same_ignoring_case(&from, &c.to) {
            bail!("{} already exists", c.to);
        }
        rename(Path::new(&from), Path::new(&c.to)).await?;
        if is_folder {
            // An album's or a book's folder: what's in it moves along.
            if plan.media_type == "audiobook" {
                move_book_paths(state, &from, &c.to).await?;
            } else {
                move_track_paths(state, &from, &c.to).await?;
            }
            continue;
        }
        if let Some(dir) = Path::new(&from).parent() {
            emptied.push(dir.to_path_buf());
        }
        if plan.media_type == "audiobook" {
            // A book's file; a loose one moved into a folder of its own, which is now the book.
            let dir = Path::new(&c.to).parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
            sqlx::query("UPDATE book_files SET path = ?, book_dir = CASE WHEN book_dir = ? THEN ? ELSE book_dir END WHERE path = ?")
                .bind(&c.to)
                .bind(&from)
                .bind(&dir)
                .bind(&from)
                .execute(&state.db)
                .await?;
            sqlx::query("UPDATE books SET file_path = ? WHERE file_path = ?").bind(&dir).bind(&from).execute(&state.db).await?;
            continue;
        }
        let table = match plan.media_type {
            "movie" => "movies",
            "music" => "tracks",
            _ => "episodes",
        };
        sqlx::query(&format!("UPDATE {table} SET file_path = ? WHERE file_path = ?")).bind(&c.to).bind(&from).execute(&state.db).await?;
    }

    // 3. Season folders left empty ("Season 1" when files now go in "Season 01"). Never the
    //    item's own folder or anything outside it.
    emptied.sort();
    emptied.dedup();
    for dir in emptied {
        let d = dir.to_string_lossy();
        if d.len() > plan.new_path.len() && d.starts_with(&format!("{}/", plan.new_path)) {
            let _ = tokio::fs::remove_dir(&dir).await; // fails unless empty
        }
    }

    // An author made up from a folder name whose only books were copies: nothing left of them.
    if plan.removals.iter().any(|r| r.whole) {
        sqlx::query("DELETE FROM authors WHERE id = ? AND key LIKE 'local:%' AND NOT EXISTS (SELECT 1 FROM books WHERE author_id = authors.id)")
            .bind(plan.id)
            .execute(&state.db)
            .await?;
    }

    history::add_music(
        &state.db,
        history::Entry {
            event: "renamed",
            media_type: Some(plan.media_type),
            movie_id: (plan.media_type == "movie").then_some(plan.id),
            series_id: (plan.media_type == "tv").then_some(plan.id),
            episode_id: None,
            title: plan.title.clone(),
            message: summary(plan),
        },
        (plan.media_type == "music").then_some(plan.id),
        None,
    )
    .await;
    Ok(())
}

/// Rename and report, item by item. Plex is told once per folder at the end.
pub async fn apply_all(state: &AppState, plans: &[Plan]) -> Outcome {
    let mut out = Outcome::default();
    for p in plans.iter().filter(|p| !p.is_empty()) {
        match apply(state, p).await {
            Ok(()) => {
                out.renamed += 1;
                if p.media_type == "audiobook" {
                    let set = state.settings().await;
                    if !set.audiobookshelf_url.is_empty()
                        && let Err(e) = crate::audiobookshelf::rescan(&state.http, &set.audiobookshelf_url, &set.audiobookshelf_token, &p.new_path).await
                    {
                        tracing::warn!("Audiobookshelf rescan failed: {e:#}");
                    }
                } else {
                    crate::import::after_import(state, p.media_type, &p.new_path).await;
                }
            }
            Err(e) => out.failed.push(Failure { title: p.title.clone(), error: format!("{e:#}") }),
        }
    }
    out
}

fn summary(p: &Plan) -> String {
    let mut parts = Vec::new();
    if p.path != p.new_path {
        parts.push(format!("{} → {}", p.path, p.new_path));
    }
    if !p.files.is_empty() {
        parts.push(format!("{} file(s) renamed", p.files.len()));
    }
    if !p.removals.is_empty() {
        parts.push(format!("{} extra cop{} deleted", p.removals.len(), if p.removals.len() == 1 { "y" } else { "ies" }));
    }
    parts.join("; ")
}

/// Track paths inside folder `old` now under `new`.
async fn move_track_paths(state: &AppState, old: &str, new: &str) -> anyhow::Result<()> {
    let like = format!("{}/%", old.trim_end_matches('/').replace('%', "\\%").replace('_', "\\_"));
    for (id, fp) in
        sqlx::query_as::<_, (i64, String)>("SELECT id, file_path FROM tracks WHERE file_path LIKE ? ESCAPE '\\'").bind(&like).fetch_all(&state.db).await?
    {
        sqlx::query("UPDATE tracks SET file_path = ? WHERE id = ?").bind(moved(&fp, old, new)).bind(id).execute(&state.db).await?;
    }
    Ok(())
}

/// Book paths inside folder `old` now under `new` (or the folder itself, a book's).
async fn move_book_paths(state: &AppState, old: &str, new: &str) -> anyhow::Result<()> {
    let like = format!("{}/%", old.trim_end_matches('/').replace('%', "\\%").replace('_', "\\_"));
    for (id, fp) in sqlx::query_as::<_, (i64, String)>("SELECT id, file_path FROM books WHERE file_path = ? OR file_path LIKE ? ESCAPE '\\'")
        .bind(old)
        .bind(&like)
        .fetch_all(&state.db)
        .await?
    {
        let to = if fp == old { new.to_string() } else { moved(&fp, old, new) };
        sqlx::query("UPDATE books SET file_path = ? WHERE id = ?").bind(to).bind(id).execute(&state.db).await?;
    }
    for (path, dir) in
        sqlx::query_as::<_, (String, String)>("SELECT path, book_dir FROM book_files WHERE path LIKE ? ESCAPE '\\'").bind(&like).fetch_all(&state.db).await?
    {
        let dir_to = if dir == old { new.to_string() } else { moved(&dir, old, new) };
        sqlx::query("UPDATE book_files SET path = ?, book_dir = ? WHERE path = ?")
            .bind(moved(&path, old, new))
            .bind(dir_to)
            .bind(&path)
            .execute(&state.db)
            .await?;
    }
    Ok(())
}

/// Delete an extra copy of a book: never outside a root folder, never a root folder itself.
async fn remove_copy(state: &AppState, r: &Removal) -> anyhow::Result<()> {
    let roots: Vec<String> = sqlx::query_scalar("SELECT path FROM root_folders").fetch_all(&state.db).await?;
    if !roots.iter().any(|root| r.path.starts_with(&format!("{}/", root.trim_end_matches('/')))) {
        bail!("{} is not inside a root folder", r.path);
    }
    if is_dir(&r.path).await {
        tokio::fs::remove_dir_all(&r.path).await.with_context(|| format!("delete {}", r.path))?;
    } else if is_file(&r.path).await {
        tokio::fs::remove_file(&r.path).await.with_context(|| format!("delete {}", r.path))?;
    }
    if r.whole {
        sqlx::query("DELETE FROM book_files WHERE book_id = ?").bind(r.book_id).execute(&state.db).await?;
        sqlx::query("DELETE FROM books WHERE id = ?").bind(r.book_id).execute(&state.db).await?;
    } else {
        sqlx::query("DELETE FROM book_files WHERE path = ?").bind(&r.path).execute(&state.db).await?;
        sqlx::query(
            "UPDATE books SET file_count = (SELECT COUNT(*) FROM book_files WHERE book_id = books.id),
               file_size = (SELECT COALESCE(SUM(size), 0) FROM book_files WHERE book_id = books.id) WHERE id = ?",
        )
        .bind(r.book_id)
        .execute(&state.db)
        .await?;
    }
    history::add(
        &state.db,
        history::Entry {
            event: "deleted",
            media_type: Some("audiobook"),
            title: r.why.clone(),
            message: format!("{} (an extra copy)", r.path),
            ..Default::default()
        },
    )
    .await;
    Ok(())
}

/// Rename, also when only the case changes on a share that ignores case (via a temporary name).
async fn rename(from: &Path, to: &Path) -> anyhow::Result<()> {
    let ctx = || format!("rename {} → {}", from.display(), to.display());
    if same_ignoring_case(&from.to_string_lossy(), &to.to_string_lossy()) {
        let tmp = to.with_file_name(format!(".blofish-rename-{}", db::now().replace([':', '.'], "")));
        tokio::fs::rename(from, &tmp).await.with_context(ctx)?;
        return tokio::fs::rename(&tmp, to).await.with_context(ctx);
    }
    if tokio::fs::try_exists(to).await.unwrap_or(false) {
        return Err(anyhow!("{} already exists", to.display()));
    }
    tokio::fs::rename(from, to).await.with_context(ctx)
}

// ------------------------------------------------------------------ helpers

/// `p` with the folder `old` swapped for `new`, if it is inside it.
fn moved(p: &str, old: &str, new: &str) -> String {
    match p.strip_prefix(old) {
        Some(rest) if rest.starts_with('/') => format!("{new}{rest}"),
        _ => p.to_string(),
    }
}

fn same_ignoring_case(a: &str, b: &str) -> bool {
    a != b && a.to_lowercase() == b.to_lowercase()
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn dot_ext(p: &Path) -> String {
    p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default()
}

async fn is_dir(p: &str) -> bool {
    tokio::fs::metadata(p).await.is_ok_and(|m| m.is_dir())
}

async fn is_file(p: &str) -> bool {
    tokio::fs::metadata(p).await.is_ok_and(|m| m.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_paths_inside_a_folder_only() {
        assert_eq!(moved("/m/Old (2000)/a.mkv", "/m/Old (2000)", "/m/New (2000)"), "/m/New (2000)/a.mkv");
        assert_eq!(moved("/m/Old (2000) 2/a.mkv", "/m/Old (2000)", "/m/New (2000)"), "/m/Old (2000) 2/a.mkv");
        assert_eq!(moved("/m/loose.mkv", "/m/Old (2000)", "/m/New (2000)"), "/m/loose.mkv");
        assert!(same_ignoring_case("/m/the matrix", "/m/The Matrix"));
        assert!(!same_ignoring_case("/m/a", "/m/a"));
    }

    #[test]
    fn copies_of_one_recording() {
        let files = vec![
            ("/b/PHM/Project Hail Mary_ A Novel [B08G9PRS1K].m4b".to_string(), 1_000_000),
            ("/b/PHM/Project Hail Mary꞉ A Novel [B08G9PRS1K].m4b".to_string(), 1_000_020),
            ("/b/PHM/Part 2.m4b".to_string(), 1_000_000),
        ];
        let (kept, copies) = split_copies(files);
        assert_eq!(kept.iter().map(|k| k.0.as_str()).collect::<Vec<_>>(), ["/b/PHM/Project Hail Mary_ A Novel [B08G9PRS1K].m4b", "/b/PHM/Part 2.m4b"]);
        assert_eq!(
            copies,
            [("/b/PHM/Project Hail Mary꞉ A Novel [B08G9PRS1K].m4b".to_string(), "/b/PHM/Project Hail Mary_ A Novel [B08G9PRS1K].m4b".to_string())]
        );
        // The same name but another size: not a copy.
        let (kept, copies) = split_copies(vec![("/b/a_1.mp3".into(), 10), ("/b/a꞉1.mp3".into(), 10 + 2 * COPY_SLACK)]);
        assert_eq!((kept.len(), copies.len()), (2, 0));
    }

    /// Audiobooks: each into its author's folder under the formats, the extra copies deleted.
    #[tokio::test]
    async fn audiobooks_into_author_folders_without_copies() {
        let dir = std::env::temp_dir().join(format!("blofish-rename-books-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let lib = dir.join("Audible");
        let write = |rel: &str, len: usize| {
            let p = lib.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, vec![b'x'; len]).unwrap();
            p.to_string_lossy().into_owned()
        };
        let a1 = write("Andy Weir - Project Hail Mary (2021)/Project Hail Mary_ A Novel [B08G9PRS1K].m4b", 1000);
        let a2 = write("Andy Weir - Project Hail Mary (2021)/Project Hail Mary꞉ A Novel [B08G9PRS1K].m4b", 1020);
        write("Andy Weir - Project Hail Mary (2021)/cover.jpg", 10);
        let c1 = write("Andy Weir - Project Hail Mary Series 1 (2021)/Project Hail Mary (Unabridged).m4b", 1010);
        let m1 = write("The Martian.m4b", 500);
        let l = |p: &str| p.to_string();
        let (phm, copy, martian) = (
            l(&lib.join("Andy Weir - Project Hail Mary (2021)").to_string_lossy()),
            l(&lib.join("Andy Weir - Project Hail Mary Series 1 (2021)").to_string_lossy()),
            m1.clone(),
        );

        let db = db::connect(&dir.join("config")).await.unwrap();
        library::seed_defaults(&db).await.unwrap();
        let settings = crate::settings::Settings {
            book_folder_format: "{Series Title} {Series Position:00} - {Book Title} ({Release Year})".into(),
            ..Default::default()
        };
        let state = AppState::new(db, settings);
        let db = &state.db;
        let root = sqlx::query("INSERT INTO root_folders (path, media_type) VALUES (?, 'audiobook')")
            .bind(lib.to_string_lossy().as_ref())
            .execute(db)
            .await
            .unwrap()
            .last_insert_rowid();
        let profile: i64 = sqlx::query_scalar("SELECT id FROM quality_profiles WHERE name = 'Audiobooks'").fetch_one(db).await.unwrap();
        let author = sqlx::query("INSERT INTO authors (kind, key, name, sort_name, quality_profile_id, root_folder_id, path, source, added_at) VALUES ('audiobook', 'A1', 'Andy Weir', 'Weir, Andy', ?, ?, ?, 'scan', '')")
            .bind(profile)
            .bind(root)
            .bind(lib.join("Andy Weir").to_string_lossy().as_ref())
            .execute(db)
            .await
            .unwrap()
            .last_insert_rowid();
        let book = |key: &str, title: &str, date: &str, series: Option<(&str, &str)>, unit: &str| {
            sqlx::query("INSERT INTO books (author_id, key, title, release_date, series, series_position, narrators, file_path, added_at) VALUES (?, ?, ?, ?, ?, ?, '[]', ?, '')")
                .bind(author)
                .bind(key.to_string())
                .bind(title.to_string())
                .bind(date.to_string())
                .bind(series.map(|s| s.0.to_string()))
                .bind(series.map(|s| s.1.to_string()))
                .bind(unit.to_string())
        };
        let b1 = book("B08G9PRS1K", "Project Hail Mary", "2021-05-04", None, &phm).execute(db).await.unwrap().last_insert_rowid();
        let b2 = book("local:andyweir/projecthailmaryunabridged", "Project Hail Mary (Unabridged)", "2021-05-04", None, &copy)
            .execute(db)
            .await
            .unwrap()
            .last_insert_rowid();
        let b3 = book("B00B5HZGUG", "The Martian", "2013-03-22", Some(("Mars", "1")), &martian).execute(db).await.unwrap().last_insert_rowid();
        for (path, unit, size, id) in [(&a1, &phm, 1000, b1), (&a2, &phm, 1020, b1), (&c1, &copy, 1010, b2), (&m1, &martian, 500, b3)] {
            sqlx::query("INSERT INTO book_files (path, root_folder_id, book_dir, size, mtime, asin, book_id, status, added_at) VALUES (?, ?, ?, ?, 0, ?, ?, 'matched', '')")
                .bind(path)
                .bind(root)
                .bind(unit)
                .bind(size)
                .bind((id != b3).then_some("B08G9PRS1K"))
                .bind(id)
                .execute(db)
                .await
                .unwrap();
        }

        let a: crate::books::AuthorRow = sqlx::query_as("SELECT * FROM authors WHERE id = ?").bind(author).fetch_one(db).await.unwrap();
        let plan = plan_author(&state, &a).await.unwrap();
        assert!(plan.problems.is_empty(), "{:?}", plan.problems);
        let removed: Vec<(&str, bool)> = plan.removals.iter().map(|r| (r.path.as_str(), r.whole)).collect();
        assert_eq!(removed, [(a2.as_str(), false), (copy.as_str(), true)]);
        let out = apply_all(&state, &[plan]).await;
        assert!(out.failed.is_empty(), "{:?}", out.failed);

        let mut on_disk: Vec<String> = Vec::new();
        fn walk(base: &Path, d: &Path, out: &mut Vec<String>) {
            for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
                if e.path().is_dir() {
                    walk(base, &e.path(), out);
                } else {
                    out.push(e.path().strip_prefix(base).unwrap().to_string_lossy().into_owned());
                }
            }
        }
        walk(&lib, &lib, &mut on_disk);
        on_disk.sort();
        assert_eq!(
            on_disk,
            [
                "Andy Weir/Mars 01 - The Martian (2013)/The Martian - Andy Weir.m4b",
                "Andy Weir/Project Hail Mary (2021)/Project Hail Mary - Andy Weir.m4b",
                "Andy Weir/Project Hail Mary (2021)/cover.jpg",
            ]
        );
        // The library follows: paths, the copy's entry gone, one file left of the book.
        let rows: Vec<(i64, String, i64)> = sqlx::query_as("SELECT id, file_path, file_count FROM books ORDER BY id").fetch_all(db).await.unwrap();
        let at = |rel: &str| lib.join(rel).to_string_lossy().into_owned();
        assert_eq!(rows, [(b1, at("Andy Weir/Project Hail Mary (2021)"), 1), (b3, at("Andy Weir/Mars 01 - The Martian (2013)"), 0)]);
        let files: Vec<(String, String, i64)> = sqlx::query_as("SELECT path, book_dir, book_id FROM book_files ORDER BY path").fetch_all(db).await.unwrap();
        assert_eq!(
            files,
            [
                (at("Andy Weir/Mars 01 - The Martian (2013)/The Martian - Andy Weir.m4b"), at("Andy Weir/Mars 01 - The Martian (2013)"), b3),
                (at("Andy Weir/Project Hail Mary (2021)/Project Hail Mary - Andy Weir.m4b"), at("Andy Weir/Project Hail Mary (2021)"), b1),
            ]
        );
        // Done: nothing more to do.
        let a: crate::books::AuthorRow = sqlx::query_as("SELECT * FROM authors WHERE id = ?").bind(author).fetch_one(db).await.unwrap();
        assert!(plan_author(&state, &a).await.unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
