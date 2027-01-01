// crates/blofish-server/src/book_scan.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Scans root folders for books and audiobooks and catalogs their files.

//! Books and audiobooks in the root folders, local first (as music_scan.rs does for music):
//!
//! 1. **Catalog** (part of the library scan): every book file is listed in `book_files`. An
//!    audiobook is a folder holding audio files right inside it (or only disc/part folders), at
//!    any depth: "Audible/Author - Series 1 - Title (2017)/", "Purchased/Asimov, Isaac/Foundation/".
//!    An ebook is one file. Only one file per audiobook has its tags read.
//! 2. **Library** (quick, in the database): each book unit becomes a book of its author, from its
//!    tags, else its name ("Author - Series 1 - Title (2017) [ASIN]", "Title by Author").
//! 3. **Linking** (books.rs, in the background): Audible and OpenLibrary details.

use crate::books::{self, AuthorRow, BookRow, local_key, same_name};
use crate::db;
use crate::library::{self, RootFolder};
use crate::quality;
use crate::scan::{self, DirEntry, Report};
use crate::state::AppState;
use anyhow::anyhow;
use futures::stream::{self, StreamExt};
use once_cell::sync::Lazy;
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub(crate) const AUDIO_EXT: &[&str] = &["m4b", "m4a", "mp3", "flac", "ogg", "oga", "opus", "aac", "wma"];
const EBOOK_EXT: &[&str] = &["epub", "mobi", "azw3", "azw", "pdf"];
/// How deep book folders may sit under a root ("Audible/…", "Purchased/Author/Series/Book/").
const MAX_DEPTH: usize = 5;
/// Folders catalogued at the same time (a NAS answers many requests at once quickly).
const AT_ONCE: usize = 16;

fn ext(p: &Path) -> String {
    p.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).unwrap_or_default()
}

fn hidden(p: &Path) -> bool {
    p.file_name().is_some_and(|n| scan::skip_name(&n.to_string_lossy()))
}

/// The quality a book file has, by its type.
pub fn file_quality(p: &Path) -> &'static str {
    match ext(p).as_str() {
        "epub" => "epub",
        "azw3" | "azw" => "azw3",
        "mobi" => "mobi",
        "pdf" => "pdf",
        "m4b" | "m4a" | "aac" => "audiobook-m4b",
        "mp3" | "wma" | "ogg" | "oga" | "opus" => "audiobook-mp3",
        "flac" => "audiobook-flac",
        _ => "ebook-unknown",
    }
}

fn is_disc_folder(name: &str) -> bool {
    let n = name.trim().to_lowercase();
    ["cd", "disc", "disk", "part"]
        .iter()
        .any(|p| n.strip_prefix(p).is_some_and(|rest| rest.trim_start_matches([' ', '-', '_', '.']).chars().next().is_some_and(|c| c.is_ascii_digit())))
}

/// A file on disk: path, size, modification time.
type DiskFile = (PathBuf, u64, i64);

fn disk_file(p: &Path) -> Option<DiskFile> {
    let meta = std::fs::metadata(p).ok()?;
    let mtime = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0);
    Some((p.to_path_buf(), meta.len(), mtime))
}

/// One book on disk: its folder (or, for an ebook, its file) and its files.
struct Unit {
    dir: PathBuf,
    files: Vec<DiskFile>,
}

/// The books under `dir`: audiobook folders (audio right inside, disc folders included), or
/// ebook files.
fn units(dir: &Path, kind: &str, depth: usize, out: &mut Vec<Unit>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut files = Vec::new();
    let mut subdirs = Vec::new();
    for e in rd.flatten() {
        let p = e.path();
        if hidden(&p) {
            continue;
        }
        if p.is_dir() {
            subdirs.push(p);
        } else {
            files.push(p);
        }
    }
    if kind == "book" {
        for f in files.iter().filter(|f| EBOOK_EXT.contains(&ext(f).as_str())) {
            if let Some(d) = disk_file(f) {
                out.push(Unit { dir: f.clone(), files: vec![d] });
            }
        }
    } else {
        let audio: Vec<&PathBuf> = files.iter().filter(|f| AUDIO_EXT.contains(&ext(f).as_str())).collect();
        let discs: Vec<PathBuf> = subdirs.iter().filter(|d| d.file_name().is_some_and(|n| is_disc_folder(&n.to_string_lossy()))).cloned().collect();
        if !audio.is_empty() || (!discs.is_empty() && discs.len() == subdirs.len()) {
            let mut all: Vec<DiskFile> = audio.iter().filter_map(|f| disk_file(f)).collect();
            for d in &discs {
                if let Ok(rd) = std::fs::read_dir(d) {
                    all.extend(rd.flatten().map(|e| e.path()).filter(|p| !hidden(p) && AUDIO_EXT.contains(&ext(p).as_str())).filter_map(|p| disk_file(&p)));
                }
            }
            if !all.is_empty() {
                all.sort();
                out.push(Unit { dir: dir.to_path_buf(), files: all });
            }
            subdirs.retain(|d| !discs.contains(d));
        }
    }
    if depth > 0 {
        for d in subdirs {
            units(&d, kind, depth - 1, out);
        }
    }
}

/// What an audiobook file's tags say: (title, author, narrator).
fn read_tags(path: &Path) -> (Option<String>, Option<String>, Option<String>) {
    use lofty::prelude::*;
    let opts = lofty::config::ParseOptions::new().read_cover_art(false).read_properties(false);
    let Ok(f) = lofty::probe::Probe::open(path).and_then(|p| p.options(opts).read()) else { return (None, None, None) };
    let Some(tag) = f.primary_tag().or_else(|| f.first_tag()) else { return (None, None, None) };
    let text = |k: ItemKey| tag.get_string(k).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    (text(ItemKey::AlbumTitle), text(ItemKey::AlbumArtist).or_else(|| text(ItemKey::TrackArtist)), text(ItemKey::Composer))
}

// ------------------------------------------------------------------ 1. catalog

pub async fn catalog(state: &AppState, root: &RootFolder, entries: &[DirEntry], r: &mut Report) -> anyhow::Result<usize> {
    let kind = root.media_type.clone();
    let known: HashMap<String, (i64, i64)> = sqlx::query_as::<_, (String, i64, i64)>("SELECT path, size, mtime FROM book_files WHERE root_folder_id = ?")
        .bind(root.id)
        .fetch_all(&state.db)
        .await?
        .into_iter()
        .map(|(p, s, m)| (p, (s, m)))
        .collect();
    if entries.is_empty() && !known.is_empty() {
        r.problems.push(format!("{} is empty: is the share mounted?", root.path));
        return Ok(0);
    }
    // Each top-level folder walked on its own, several at once; loose files at the top too.
    let mut tops: Vec<PathBuf> = entries.iter().filter(|e| e.is_dir).map(|e| e.path.clone()).collect();
    let loose: Vec<PathBuf> = entries.iter().filter(|e| !e.is_dir).map(|e| e.path.clone()).collect();
    let root_path = PathBuf::from(&root.path);
    let kind_ref = &kind;
    let mut found: Vec<Unit> = stream::iter(tops.drain(..))
        .map(|top| {
            let kind = kind_ref.clone();
            async move {
                tokio::task::spawn_blocking(move || {
                    let mut out = Vec::new();
                    units(&top, &kind, MAX_DEPTH, &mut out);
                    out
                })
                .await
                .unwrap_or_default()
            }
        })
        .buffer_unordered(AT_ONCE)
        .collect::<Vec<Vec<Unit>>>()
        .await
        .into_iter()
        .flatten()
        .collect();
    if !loose.is_empty() {
        let kind = kind.clone();
        let root_path = root_path.clone();
        let mut at_root = tokio::task::spawn_blocking(move || {
            let mut out = Vec::new();
            units(&root_path, &kind, 0, &mut out);
            out
        })
        .await?;
        found.append(&mut at_root);
    }
    let on_disk: HashSet<String> = found.iter().flat_map(|u| u.files.iter().map(|(p, ..)| p.to_string_lossy().into_owned())).collect();

    // New or changed files; the tags of one file per audiobook, read several at once.
    let changed: Vec<Unit> = found
        .into_iter()
        .filter_map(|u| {
            let files: Vec<DiskFile> = u
                .files
                .iter()
                .filter(|(p, s, m)| known.get(p.to_string_lossy().as_ref()).is_none_or(|(ks, km)| *ks != *s as i64 || *km != *m))
                .cloned()
                .collect();
            (!files.is_empty()).then_some(Unit { dir: u.dir, files })
        })
        .collect();
    let tagged: Vec<(Unit, (Option<String>, Option<String>, Option<String>))> = stream::iter(changed)
        .map(|u| {
            let audiobook = kind_ref == "audiobook";
            async move {
                let first = u.files[0].0.clone();
                let tags =
                    if audiobook { tokio::task::spawn_blocking(move || read_tags(&first)).await.unwrap_or((None, None, None)) } else { (None, None, None) };
                (u, tags)
            }
        })
        .buffer_unordered(AT_ONCE)
        .collect()
        .await;
    let now = db::now();
    let mut read = 0;
    for chunk in tagged.chunks(200) {
        let mut tx = state.db.begin().await?;
        for (u, (title, author, narrator)) in chunk {
            let dir = u.dir.to_string_lossy().into_owned();
            for (i, (p, size, mtime)) in u.files.iter().enumerate() {
                let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let first = i == 0;
                sqlx::query(
                    "INSERT INTO book_files (path, root_folder_id, book_dir, size, mtime, title, author, narrator, asin, quality, status, added_at)
                     VALUES (?,?,?,?,?,?,?,?,?,?,'new',?)
                     ON CONFLICT(path) DO UPDATE SET book_dir = excluded.book_dir, size = excluded.size, mtime = excluded.mtime,
                       title = COALESCE(excluded.title, title), author = COALESCE(excluded.author, author), narrator = COALESCE(excluded.narrator, narrator),
                       asin = excluded.asin, quality = excluded.quality, status = 'new', reason = NULL",
                )
                .bind(p.to_string_lossy().as_ref())
                .bind(root.id)
                .bind(&dir)
                .bind(*size as i64)
                .bind(*mtime)
                .bind(title.as_ref().filter(|_| first))
                .bind(author.as_ref().filter(|_| first))
                .bind(narrator.as_ref().filter(|_| first))
                .bind(crate::audible::asin_in(&name))
                .bind(file_quality(p))
                .bind(&now)
                .execute(&mut *tx)
                .await?;
                read += 1;
            }
        }
        tx.commit().await?;
    }

    // Gone from disk.
    let gone_paths: Vec<&String> = known.keys().filter(|p| !on_disk.contains(*p)).collect();
    let mut emptied: HashSet<i64> = HashSet::new();
    for p in gone_paths {
        if !scan::gone(p).await {
            continue;
        }
        if !scan::root_ok(root).await {
            return Ok(read);
        }
        if let Some(Some(book)) =
            sqlx::query_scalar::<_, Option<i64>>("SELECT book_id FROM book_files WHERE path = ?").bind(p).fetch_optional(&state.db).await?
        {
            emptied.insert(book);
        }
        sqlx::query("DELETE FROM book_files WHERE path = ?").bind(p).execute(&state.db).await?;
    }
    for book in emptied {
        refresh_files(state, book).await?;
        r.missing += 1;
    }
    Ok(read)
}

/// A book's file fields from the catalog: the files still matched to it.
async fn refresh_files(state: &AppState, book_id: i64) -> anyhow::Result<()> {
    let (count, size, quality): (i64, Option<i64>, Option<String>) =
        sqlx::query_as("SELECT COUNT(*), SUM(size), MAX(quality) FROM book_files WHERE book_id = ?").bind(book_id).fetch_one(&state.db).await?;
    if count == 0 {
        sqlx::query("UPDATE books SET file_path = NULL, file_size = NULL, file_count = NULL, file_quality = NULL, file_imported_at = NULL WHERE id = ?")
            .bind(book_id)
            .execute(&state.db)
            .await?;
    } else {
        sqlx::query("UPDATE books SET file_size = ?, file_count = ?, file_quality = COALESCE(?, file_quality) WHERE id = ?")
            .bind(size)
            .bind(count)
            .bind(quality)
            .bind(book_id)
            .execute(&state.db)
            .await?;
    }
    Ok(())
}

// ------------------------------------------------------------------ 2. the library, locally

static ASIN_TAG: Lazy<Regex> = Lazy::new(|| Regex::new(r"\s*\[(B0[0-9A-Z]{8}|\d{9}[0-9X])\]").unwrap());
static YEAR_END: Lazy<Regex> = Lazy::new(|| Regex::new(r"\s*[\(\[]((?:19|20)\d{2})[\)\]]\s*$").unwrap());
static NOISE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\s*[\(\[](unabridged|abridged|audiobook|audio book|retail|epub|mobi|pdf|azw3|m4b|mp3|\d+k(bps)?)[\)\]]").unwrap());
static SERIES_NUM: Lazy<Regex> = Lazy::new(|| Regex::new(r"^(.*?)[\s,]*(?:#|book\s*|vol\.?\s*|volume\s*)?(\d+(?:\.\d+)?)$").unwrap());

/// What a book's folder or file name says: (author, title, series, position, year).
#[derive(Debug, Default, PartialEq)]
pub struct NameInfo {
    pub author: Option<String>,
    pub title: String,
    pub series: Option<String>,
    pub position: Option<String>,
    pub year: Option<i64>,
}

/// "Adrian Tchaikovsky - Children of Time 1 - Children of Time (2017)", "Power Moves [B07H4XVBBW]",
/// "Japanese in Plain English by Boye De Mente PDF". `author_first`: "Author - Title" rather than
/// "Title - Author" when a name has two parts (audiobook folders are named author first).
pub fn parse_name(name: &str, author_first: bool) -> NameInfo {
    let mut s = ASIN_TAG.replace_all(name, "").into_owned();
    s = NOISE.replace_all(&s, "").into_owned();
    s = s.trim_end_matches(|c: char| c.is_whitespace() || c == '-' || c == '_').to_string();
    for suffix in [" PDF", " EPUB", " MOBI"] {
        if let Some(rest) = s.strip_suffix(suffix) {
            s = rest.to_string();
        }
    }
    let mut info = NameInfo::default();
    if let Some(c) = YEAR_END.captures(&s) {
        info.year = c[1].parse().ok();
        s = s[..c.get(0).map_or(s.len(), |m| m.start())].trim().to_string();
    }
    if let Some((title, author)) = s.rsplit_once(" by ")
        && !author.trim().is_empty()
    {
        info.author = Some(author.trim().to_string());
        info.title = title.trim().to_string();
        return info;
    }
    let parts: Vec<&str> = s.split(" - ").map(str::trim).filter(|p| !p.is_empty()).collect();
    match parts.as_slice() {
        [] => info.title = name.trim().to_string(),
        [one] => info.title = one.to_string(),
        [a, b] => {
            let (author, title) = if author_first { (a, b) } else { (b, a) };
            info.author = Some(author.to_string());
            info.title = title.to_string();
        }
        [a, series, rest @ ..] => {
            info.author = Some(a.to_string());
            info.title = rest.join(" - ");
            if let Some(c) = SERIES_NUM.captures(series)
                && !c[1].trim().is_empty()
            {
                info.series = Some(c[1].trim().to_string());
                info.position = Some(c[2].to_string());
            } else {
                info.title = format!("{series} - {}", info.title);
            }
        }
    }
    info
}

/// "Asimov, Isaac" → "Isaac Asimov".
pub fn first_last(name: &str) -> String {
    match name.split_once(", ") {
        Some((last, first)) if !first.contains(' ') || first.len() < 20 => format!("{} {}", first.trim(), last.trim()),
        _ => name.to_string(),
    }
}

#[derive(sqlx::FromRow)]
struct FileRow {
    root_folder_id: i64,
    book_dir: String,
    size: i64,
    title: Option<String>,
    author: Option<String>,
    asin: Option<String>,
    quality: Option<String>,
}

/// Put the catalog's new files in the library: each book folder (or ebook file) a book of its
/// author. Returns (books added, files placed).
pub async fn build_local(state: &AppState) -> anyhow::Result<(usize, usize)> {
    let rows: Vec<FileRow> =
        sqlx::query_as("SELECT root_folder_id, book_dir, size, title, author, asin, quality FROM book_files WHERE status = 'new' ORDER BY book_dir, path")
            .fetch_all(&state.db)
            .await?;
    let mut units: Vec<Vec<FileRow>> = Vec::new();
    for row in rows {
        match units.last_mut() {
            Some(u) if u[0].book_dir == row.book_dir => u.push(row),
            _ => units.push(vec![row]),
        }
    }
    let (mut added, mut files) = (0, 0);
    for u in units {
        match place(state, &u).await {
            Ok(new) => {
                added += new as usize;
                files += u.len();
            }
            Err(e) => {
                tracing::warn!(folder = %u[0].book_dir, "book library: {e:#}");
                sqlx::query("UPDATE book_files SET status = 'unmatched', reason = ? WHERE book_dir = ?")
                    .bind(format!("{e:#}"))
                    .bind(&u[0].book_dir)
                    .execute(&state.db)
                    .await?;
            }
        }
    }
    Ok((added, files))
}

/// One book on disk into the library. Returns whether it made a new book.
async fn place(state: &AppState, u: &[FileRow]) -> anyhow::Result<bool> {
    let first = &u[0];
    let root = library::root_folder(&state.db, first.root_folder_id).await.map_err(|e| anyhow!("{e}"))?;
    let kind = root.media_type.clone();
    // Already a book (files added to it later).
    if let Some(id) = sqlx::query_scalar::<_, i64>("SELECT id FROM books WHERE file_path = ?").bind(&first.book_dir).fetch_optional(&state.db).await? {
        attach(state, id, &first.book_dir).await?;
        return Ok(false);
    }
    let dir = Path::new(&first.book_dir);
    let name = if kind == "book" { dir.file_stem() } else { dir.file_name() }.map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let parsed = parse_name(&name, kind == "audiobook");
    // The folder above, when it isn't the root or a plain grouping folder: often the author.
    let parent = dir.parent().filter(|p| p.to_string_lossy() != root.path).and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
    let tag_title = u.iter().find_map(|f| f.title.clone());
    let tag_author = u.iter().find_map(|f| f.author.clone());
    let author_name = tag_author
        .or(parsed.author.clone())
        .or_else(|| parent.filter(|p| p.contains(", ") || p.split_whitespace().count() <= 4).map(|p| first_last(&p)))
        .unwrap_or_else(|| "Unknown author".into());
    let title = tag_title.filter(|t| !t.is_empty()).unwrap_or(parsed.title.clone());
    let author = local_author(state, &root, &kind, &author_name).await?;
    let asin = u.iter().find_map(|f| f.asin.clone()).filter(|_| kind == "audiobook");
    let quality = u
        .iter()
        .filter_map(|f| f.quality.as_deref())
        .max_by_key(|q| quality::by_id(q).rank)
        .unwrap_or(if kind == "book" { "ebook-unknown" } else { "audiobook-unknown" })
        .to_string();
    let size: i64 = u.iter().map(|f| f.size).sum();
    let mut key = asin.unwrap_or_else(|| local_key(&[&author.name, &title]));
    let taken: Option<BookRow> =
        sqlx::query_as("SELECT * FROM books WHERE author_id = ? AND key = ?").bind(author.id).bind(&key).fetch_optional(&state.db).await?;
    if let Some(t) = &taken {
        if t.file_path.is_none() {
            // A wanted book from the author's list: this is it.
            sqlx::query("UPDATE books SET file_path = ?, file_size = ?, file_count = ?, file_quality = ?, file_imported_at = ? WHERE id = ?")
                .bind(&first.book_dir)
                .bind(size)
                .bind(u.len() as i64)
                .bind(&quality)
                .bind(db::now())
                .bind(t.id)
                .execute(&state.db)
                .await?;
            attach(state, t.id, &first.book_dir).await?;
            return Ok(false);
        }
        // Another copy of a book on disk already: a book of its own (the duplicates show).
        key = local_key(&[&author.name, &title, &first.book_dir]);
    }
    let cover = (kind == "audiobook").then_some(());
    let id = sqlx::query(
        "INSERT INTO books (author_id, key, title, series, series_position, release_date, monitored, file_path, file_size, file_count, file_quality, file_imported_at, added_at)
         VALUES (?,?,?,?,?,?,1,?,?,?,?,?,?)",
    )
    .bind(author.id)
    .bind(&key)
    .bind(&title)
    .bind(&parsed.series)
    .bind(&parsed.position)
    .bind(parsed.year.map(|y| y.to_string()))
    .bind(&first.book_dir)
    .bind(size)
    .bind(u.len() as i64)
    .bind(&quality)
    .bind(db::now())
    .bind(db::now())
    .execute(&state.db)
    .await?
    .last_insert_rowid();
    if cover.is_some() {
        // The folder's own cover picture (served by /api/books/{id}/cover) until linking finds one.
        sqlx::query("UPDATE books SET cover_url = ? WHERE id = ?").bind(format!("/api/books/{id}/cover")).bind(id).execute(&state.db).await?;
    }
    attach(state, id, &first.book_dir).await?;
    Ok(true)
}

async fn attach(state: &AppState, book_id: i64, dir: &str) -> anyhow::Result<()> {
    sqlx::query("UPDATE book_files SET status = 'matched', book_id = ?, reason = NULL WHERE book_dir = ?").bind(book_id).bind(dir).execute(&state.db).await?;
    refresh_files(state, book_id).await
}

/// The author of this kind with this name, or a new one (local until linked).
async fn local_author(state: &AppState, root: &RootFolder, kind: &str, name: &str) -> anyhow::Result<AuthorRow> {
    let all: Vec<AuthorRow> = sqlx::query_as("SELECT * FROM authors WHERE kind = ?").bind(kind).fetch_all(&state.db).await?;
    if let Some(a) = all.iter().find(|a| same_name(&a.name, name)) {
        return Ok(a.clone());
    }
    let lib = crate::libraries::of_root(&state.db, root.id).await.map_err(|e| anyhow!("{e}"))?;
    let profile = match lib.and_then(|l| l.quality_profile_id) {
        Some(p) => p,
        None => library::profiles(&state.db)
            .await
            .map_err(|e| anyhow!("{e}"))?
            .into_iter()
            .find(|p| p.kind == crate::libraries::profile_kind(kind))
            .map(|p| p.id)
            .ok_or_else(|| anyhow!("create a {kind} quality profile first"))?,
    };
    let key = local_key(&[name]);
    sqlx::query(
        "INSERT INTO authors (kind, key, name, monitored, monitor_new, quality_profile_id, root_folder_id, path, source, added_at)
         VALUES (?, ?, ?, 0, 'none', ?, ?, ?, 'scan', ?) ON CONFLICT(kind, key) DO NOTHING",
    )
    .bind(kind)
    .bind(&key)
    .bind(name)
    .bind(profile)
    .bind(root.id)
    .bind(library::join(&root.path, name))
    .bind(db::now())
    .execute(&state.db)
    .await?;
    Ok(sqlx::query_as("SELECT * FROM authors WHERE kind = ? AND key = ?").bind(kind).bind(&key).fetch_one(&state.db).await?)
}

/// Books found on disk whose files are all gone, and authors left without books, that the scan added.
pub async fn tidy(state: &AppState) -> anyhow::Result<()> {
    sqlx::query("DELETE FROM books WHERE key LIKE 'local:%' AND file_path IS NULL").execute(&state.db).await?;
    sqlx::query("DELETE FROM authors WHERE source = 'scan' AND NOT EXISTS (SELECT 1 FROM books WHERE books.author_id = authors.id)").execute(&state.db).await?;
    Ok(())
}

/// Task: put new files in the library, then link with Audible / OpenLibrary.
pub async fn match_pending(state: &AppState) -> anyhow::Result<String> {
    let (added, files) = build_local(state).await?;
    tidy(state).await?;
    let linked = books::link_pending(state).await?;
    Ok(format!("{added} books ({files} files) added from disk; {linked}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        let p = |n: &str| parse_name(n, true);
        assert_eq!(
            p("Adrian Tchaikovsky - Children of Time 1 - Children of Time (2017)"),
            NameInfo {
                author: Some("Adrian Tchaikovsky".into()),
                title: "Children of Time".into(),
                series: Some("Children of Time".into()),
                position: Some("1".into()),
                year: Some(2017)
            }
        );
        assert_eq!(
            p("Adam Grant - Power Moves (2019)"),
            NameInfo { author: Some("Adam Grant".into()), title: "Power Moves".into(), year: Some(2019), ..Default::default() }
        );
        assert_eq!(p("Power Moves_ Lessons from Davos [B07H4XVBBW]").title, "Power Moves_ Lessons from Davos");
        let pdf = parse_name("Japanese in Plain English - The Easiest Way to Learn the Language by Boye De Mente PDF", false);
        assert_eq!((pdf.author.as_deref(), pdf.title.as_str()), (Some("Boye De Mente"), "Japanese in Plain English - The Easiest Way to Learn the Language"));
        assert_eq!(p("Foundation (Unabridged)").title, "Foundation");
        assert_eq!(first_last("Asimov, Isaac"), "Isaac Asimov");
        assert_eq!(first_last("Raymond E Feist"), "Raymond E Feist");
    }

    #[test]
    fn finds_book_folders() {
        let dir = std::env::temp_dir().join(format!("blofish-books-{}", std::process::id()));
        let mk = |p: &str| {
            let p = dir.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"x").unwrap();
        };
        mk("Audible/Adam Grant - Power Moves (2019)/Power Moves [B07H4XVBBW].m4b");
        mk("Audible/Adam Grant - Power Moves (2019)/Power Moves [B07H4XVBBW].jpg");
        mk("Purchased/Asimov, Isaac/Foundation/01.mp3");
        mk("Purchased/Asimov, Isaac/Foundation/02.mp3");
        mk("Purchased/Feist/Magician/CD1/01.mp3");
        mk("Purchased/Feist/Magician/CD2/01.mp3");
        mk("Books/Some Book by Someone.epub");
        let mut out = Vec::new();
        units(&dir, "audiobook", MAX_DEPTH, &mut out);
        let mut got: Vec<(String, usize)> = out.iter().map(|u| (u.dir.strip_prefix(&dir).unwrap().to_string_lossy().into_owned(), u.files.len())).collect();
        got.sort();
        assert_eq!(
            got,
            vec![
                ("Audible/Adam Grant - Power Moves (2019)".into(), 1),
                ("Purchased/Asimov, Isaac/Foundation".into(), 2),
                ("Purchased/Feist/Magician".into(), 2)
            ]
        );
        let mut ebooks = Vec::new();
        units(&dir, "book", MAX_DEPTH, &mut ebooks);
        assert_eq!(ebooks.len(), 1);
        std::fs::remove_dir_all(&dir).ok();
    }
}
