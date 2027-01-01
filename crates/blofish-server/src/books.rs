// crates/blofish-server/src/books.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Book and audiobook library data: authors, books and metadata linking.

//! Books and audiobooks: authors and their books, one kind per library ("audiobook" or "book").
//!
//! The library is built from the files first (book_scan.rs); this links it afterwards: an
//! audiobook with an Audible id (in its file name) gets that book's details, others are found by
//! title and author, ebooks on OpenLibrary. Authors get a bio and photo, and the books of theirs
//! that aren't on disk (unmonitored unless asked for).

use crate::audible::{self, Audible};
use crate::db;
use crate::error::{AppError, AppResult};
use crate::music_release::words;
use crate::openlibrary::OpenLibrary;
use crate::quality;
use crate::state::AppState;

use sqlx::SqlitePool;
use std::collections::HashMap;

pub use libfish_model::{Author, AuthorDetail, Book, BookEntry, BookFile, BookStatus};

pub fn is_local(key: &str) -> bool {
    key.starts_with("local:")
}

pub fn local_key(parts: &[&str]) -> String {
    format!("local:{}", parts.iter().map(|p| words(p).concat()).collect::<Vec<_>>().join("/"))
}

pub fn same_name(a: &str, b: &str) -> bool {
    let (x, y) = (words(a).concat(), words(b).concat());
    !x.is_empty() && x == y
}

/// Audible's word for the books' language.
const LANGUAGE: &str = "english";

// ------------------------------------------------------------------ rows

#[derive(Debug, Clone, sqlx::FromRow)]
#[allow(dead_code)] // full DB row
pub struct AuthorRow {
    pub id: i64,
    pub kind: String,
    pub key: String,
    pub name: String,
    pub sort_name: String,
    pub overview: String,
    pub image_url: Option<String>,
    pub monitored: bool,
    pub monitor_new: String,
    pub quality_profile_id: i64,
    pub root_folder_id: i64,
    pub path: String,
    pub source: String,
    pub refreshed_at: Option<String>,
    pub added_at: String,
}

#[derive(Debug, Clone, sqlx::FromRow)]
#[allow(dead_code)] // full DB row
pub struct BookRow {
    pub id: i64,
    pub author_id: i64,
    pub key: String,
    pub title: String,
    pub subtitle: String,
    pub series: Option<String>,
    pub series_position: Option<String>,
    pub release_date: Option<String>,
    pub cover_url: Option<String>,
    pub overview: String,
    pub narrators: String,
    pub language: Option<String>,
    pub runtime_min: Option<i64>,
    pub monitored: bool,
    pub file_path: Option<String>,
    pub file_size: Option<i64>,
    pub file_count: Option<i64>,
    pub file_quality: Option<String>,
    pub file_imported_at: Option<String>,
    pub last_search_at: Option<String>,
    pub linked_at: Option<String>,
    pub added_at: String,
}

impl BookRow {
    pub fn year(&self) -> Option<i64> {
        self.release_date.as_deref().and_then(|d| d.get(..4)).and_then(|y| y.parse().ok())
    }
    pub fn released(&self) -> bool {
        let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
        self.release_date.as_deref().is_none_or(|d| d.is_empty() || d <= today.as_str())
    }
}

pub async fn author_row(db: &SqlitePool, id: i64) -> AppResult<AuthorRow> {
    Ok(sqlx::query_as("SELECT * FROM authors WHERE id = ?").bind(id).fetch_one(db).await?)
}

pub async fn book_row(db: &SqlitePool, id: i64) -> AppResult<BookRow> {
    Ok(sqlx::query_as("SELECT * FROM books WHERE id = ?").bind(id).fetch_one(db).await?)
}

pub async fn books_of(db: &SqlitePool, author_id: i64) -> AppResult<Vec<BookRow>> {
    Ok(sqlx::query_as("SELECT * FROM books WHERE author_id = ? ORDER BY series IS NULL, series, CAST(series_position AS REAL), release_date")
        .bind(author_id)
        .fetch_all(db)
        .await?)
}

// ------------------------------------------------------------------ what the API returns

pub fn book_api(b: BookRow, downloading: bool) -> Book {
    let status = if b.file_path.is_some() {
        BookStatus::Downloaded
    } else if downloading {
        BookStatus::Downloading
    } else if !b.released() {
        BookStatus::Unreleased
    } else {
        BookStatus::Missing
    };
    Book {
        status,
        year: b.year(),
        narrators: serde_json::from_str(&b.narrators).unwrap_or_default(),
        quality: b.file_quality.as_deref().filter(|_| b.file_path.is_some()).map(|q| quality::by_id(q).into()),
        id: b.id,
        author_id: b.author_id,
        key: b.key,
        title: b.title,
        subtitle: b.subtitle,
        series: b.series,
        series_position: b.series_position,
        release_date: b.release_date,
        cover_url: b.cover_url,
        overview: b.overview,
        runtime_min: b.runtime_min,
        monitored: b.monitored,
        file_path: b.file_path,
        file_size: b.file_size,
        file_count: b.file_count,
    }
}

/// Per author: (books on disk, books known that count, bytes on disk).
async fn counts(db: &SqlitePool) -> AppResult<HashMap<i64, (i64, i64, i64)>> {
    let rows: Vec<(i64, i64, i64, i64)> = sqlx::query_as(
        "SELECT author_id, COUNT(file_path), SUM(CASE WHEN file_path IS NOT NULL OR monitored = 1 THEN 1 ELSE 0 END), COALESCE(SUM(file_size), 0)
         FROM books GROUP BY author_id",
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|(a, f, n, s)| (a, (f, n, s))).collect())
}

fn author_api(a: AuthorRow, c: (i64, i64, i64)) -> Author {
    Author {
        book_file_count: c.0,
        book_count: c.1,
        size_on_disk: c.2,
        linked: !is_local(&a.key),
        sort_name: if a.sort_name.is_empty() { a.name.clone() } else { a.sort_name },
        id: a.id,
        kind: a.kind,
        key: a.key,
        name: a.name,
        overview: a.overview,
        image_url: a.image_url,
        monitored: a.monitored,
        monitor_new: a.monitor_new,
        quality_profile_id: a.quality_profile_id,
        root_folder_id: a.root_folder_id,
        path: a.path,
        added_at: a.added_at,
    }
}

pub async fn authors(db: &SqlitePool, kind: Option<&str>) -> AppResult<Vec<Author>> {
    let rows: Vec<AuthorRow> =
        sqlx::query_as("SELECT * FROM authors WHERE ?1 IS NULL OR kind = ?1 ORDER BY CASE WHEN sort_name = '' THEN name ELSE sort_name END COLLATE NOCASE")
            .bind(kind)
            .fetch_all(db)
            .await?;
    let c = counts(db).await?;
    Ok(rows
        .into_iter()
        .map(|a| {
            let n = c.get(&a.id).copied().unwrap_or_default();
            author_api(a, n)
        })
        .collect())
}

pub async fn author(db: &SqlitePool, id: i64) -> AppResult<Author> {
    let a = author_row(db, id).await?;
    let c = counts(db).await?.get(&id).copied().unwrap_or_default();
    Ok(author_api(a, c))
}

/// Every book on disk of a kind ("audiobook", "book"; None: both), with its author, by title.
pub async fn on_disk(db: &SqlitePool, kind: Option<&str>) -> AppResult<Vec<BookEntry>> {
    let rows: Vec<BookRow> = sqlx::query_as(
        "SELECT b.* FROM books b JOIN authors a ON a.id = b.author_id WHERE b.file_path IS NOT NULL AND (?1 IS NULL OR a.kind = ?1) ORDER BY b.title COLLATE NOCASE",
    )
    .bind(kind)
    .fetch_all(db)
    .await?;
    let authors: HashMap<i64, AuthorRow> =
        sqlx::query_as::<_, AuthorRow>("SELECT * FROM authors").fetch_all(db).await?.into_iter().map(|a| (a.id, a)).collect();
    Ok(rows
        .into_iter()
        .filter_map(|b| {
            let a = authors.get(&b.author_id)?;
            let author_sort_name = if a.sort_name.is_empty() { a.name.clone() } else { a.sort_name.clone() };
            Some(BookEntry { author_name: a.name.clone(), author_sort_name, root_folder_id: a.root_folder_id, book: book_api(b, false) })
        })
        .collect())
}

pub async fn downloading_book_ids(db: &SqlitePool) -> AppResult<Vec<i64>> {
    Ok(sqlx::query_scalar("SELECT DISTINCT book_id FROM downloads WHERE book_id IS NOT NULL AND status IN ('queued','downloading','importing')")
        .fetch_all(db)
        .await?)
}

pub async fn author_detail(db: &SqlitePool, id: i64) -> AppResult<AuthorDetail> {
    let author = author(db, id).await?;
    let dl = downloading_book_ids(db).await?;
    let books = books_of(db, id)
        .await?
        .into_iter()
        .map(|b| {
            let busy = dl.contains(&b.id);
            book_api(b, busy)
        })
        .collect();
    Ok(AuthorDetail { author, books })
}

/// Monitored, released books of monitored authors that need a file (missing) or a better one
/// (upgrades), with their author.
pub async fn wanted_books(db: &SqlitePool, upgrades: bool) -> AppResult<Vec<(BookRow, AuthorRow)>> {
    let authors: Vec<AuthorRow> = sqlx::query_as("SELECT * FROM authors WHERE monitored = 1").fetch_all(db).await?;
    let profiles: HashMap<i64, crate::library::QualityProfile> = crate::library::profiles(db).await?.into_iter().map(|p| (p.id, p)).collect();
    let rows: Vec<BookRow> =
        sqlx::query_as("SELECT b.* FROM books b JOIN authors a ON a.id = b.author_id WHERE a.monitored = 1 AND b.monitored = 1 ORDER BY b.release_date DESC")
            .fetch_all(db)
            .await?;
    let mut out = Vec::new();
    for b in rows.into_iter().filter(|b| b.released()) {
        let Some(a) = authors.iter().find(|a| a.id == b.author_id) else { continue };
        let Some(p) = profiles.get(&a.quality_profile_id) else { continue };
        let include = match (&b.file_path, upgrades) {
            (None, false) => true,
            (Some(_), true) => p.wants_upgrade(b.file_quality.as_deref().unwrap_or("ebook-unknown")),
            _ => false,
        };
        if include {
            out.push((b, a.clone()));
        }
    }
    Ok(out)
}

// ------------------------------------------------------------------ linking

/// What a lookup found for one book.
struct Found {
    key: String,
    title: String,
    subtitle: String,
    series: Option<(String, Option<String>)>,
    release_date: Option<String>,
    cover: Option<String>,
    overview: String,
    narrators: Vec<String>,
    language: Option<String>,
    runtime: Option<i64>,
    /// The author: (key, name).
    author: Option<(String, String)>,
}

fn from_product(p: &audible::Product) -> Found {
    Found {
        key: p.asin.clone(),
        title: p.title.clone().unwrap_or_default(),
        subtitle: p.subtitle.clone().unwrap_or_default(),
        series: p.main_series(),
        release_date: p.release_date.clone(),
        cover: p.cover(),
        overview: p.summary(),
        narrators: p.narrators.iter().map(|n| n.name.clone()).collect(),
        language: p.language.clone(),
        runtime: p.runtime_length_min,
        author: p.real_authors().first().map(|a| (a.asin.clone().unwrap_or_else(|| local_key(&[&a.name])), a.name.clone())),
    }
}

/// Look a book up: an audiobook by its Audible id, or by title and author; an ebook on
/// OpenLibrary. None: not found.
async fn look_up(state: &AppState, kind: &str, book: &BookRow, author: &AuthorRow) -> anyhow::Result<Option<Found>> {
    if kind == "audiobook" {
        let audible = Audible::new(state.http.clone());
        if !is_local(&book.key) {
            return Ok(Some(from_product(&audible.product(&book.key).await?)));
        }
        let by_author = |p: &&audible::Product| p.authors.iter().any(|a| same_name(&a.name, &author.name));
        let mut hits = audible.search(&book.title, Some(&author.name)).await?;
        // Audible spells authors its own way ("Raymond E. Feist"): by title alone, then the author.
        if !hits.iter().any(|p| p.title.as_deref().is_some_and(|t| same_name(t, &book.title))) {
            hits = audible.search(&book.title, None).await?.into_iter().filter(|p| by_author(&p)).collect();
        }
        let Some(hit) = hits.iter().find(|p| p.title.as_deref().is_some_and(|t| same_name(t, &book.title))) else { return Ok(None) };
        // The search leaves out the description: the book itself has it.
        return Ok(Some(from_product(&audible.product(&hit.asin).await.unwrap_or_else(|_| hit.clone()))));
    }
    let ol = OpenLibrary::new(state.http.clone());
    let hits = ol.search(&book.title, Some(&author.name)).await?;
    let Some(w) = hits.iter().find(|w| same_name(&w.title, &book.title)) else { return Ok(None) };
    Ok(Some(Found {
        key: w.id(),
        title: w.title.clone(),
        subtitle: w.subtitle.clone().unwrap_or_default(),
        series: None,
        release_date: w.first_publish_year.map(|y| y.to_string()),
        cover: w.cover(),
        overview: String::new(),
        narrators: vec![],
        language: None,
        runtime: None,
        author: w.author_key.first().zip(w.author_name.first()).map(|(k, n)| (k.clone(), n.clone())),
    }))
}

/// Link one book (and through it its author). Returns whether it was found.
pub async fn link_book(state: &AppState, book_id: i64) -> AppResult<bool> {
    let book = book_row(&state.db, book_id).await?;
    let author = author_row(&state.db, book.author_id).await?;
    let found = look_up(state, &author.kind, &book, &author).await.map_err(|e| AppError::Upstream(format!("{e:#}")))?;
    let Some(f) = found else {
        sqlx::query("UPDATE books SET linked_at = ? WHERE id = ?").bind(db::now()).bind(book_id).execute(&state.db).await?;
        return Ok(false);
    };
    // The author first: a book can only take an id its author doesn't have on another book.
    let author = match &f.author {
        Some((key, name)) if is_local(&author.key) && !is_local(key) => adopt_author_key(state, &author, key, name).await?,
        _ => author,
    };
    let taken: Option<i64> = sqlx::query_scalar("SELECT id FROM books WHERE author_id = ? AND key = ? AND id != ?")
        .bind(author.id)
        .bind(&f.key)
        .bind(book_id)
        .fetch_optional(&state.db)
        .await?;
    let key = match taken {
        // The same book twice on disk, or a placeholder for it from the author's list.
        Some(other) => {
            let other_row = book_row(&state.db, other).await?;
            if other_row.file_path.is_none() {
                sqlx::query("DELETE FROM books WHERE id = ?").bind(other).execute(&state.db).await?;
                f.key.clone()
            } else {
                book.key.clone()
            }
        }
        None => f.key.clone(),
    };
    sqlx::query(
        "UPDATE books SET author_id = ?, key = ?, title = ?, subtitle = ?, series = ?, series_position = ?, release_date = COALESCE(?, release_date),
           cover_url = COALESCE(?, cover_url), overview = CASE WHEN ? = '' THEN overview ELSE ? END, narrators = ?, language = COALESCE(?, language),
           runtime_min = COALESCE(?, runtime_min), linked_at = ? WHERE id = ?",
    )
    .bind(author.id)
    .bind(&key)
    .bind(if f.title.is_empty() { &book.title } else { &f.title })
    .bind(&f.subtitle)
    // (A series' name and place go together: not Audible's name with the folder's number.)
    .bind(f.series.as_ref().map_or(book.series.clone(), |s| Some(s.0.clone())))
    .bind(f.series.as_ref().map_or(book.series_position.clone(), |s| s.1.clone()))
    .bind(&f.release_date)
    .bind(&f.cover)
    .bind(&f.overview)
    .bind(&f.overview)
    .bind(serde_json::to_string(&f.narrators).unwrap())
    .bind(&f.language)
    .bind(f.runtime)
    .bind(db::now())
    .bind(book_id)
    .execute(&state.db)
    .await?;
    Ok(true)
}

/// Give an author found on disk its Audible / OpenLibrary key. When the library has that
/// author already, the books move over to it.
async fn adopt_author_key(state: &AppState, a: &AuthorRow, key: &str, name: &str) -> AppResult<AuthorRow> {
    let other: Option<AuthorRow> =
        sqlx::query_as("SELECT * FROM authors WHERE kind = ? AND key = ? AND id != ?").bind(&a.kind).bind(key).bind(a.id).fetch_optional(&state.db).await?;
    match other {
        None => {
            sqlx::query("UPDATE authors SET key = ?, name = ? WHERE id = ?").bind(key).bind(name).bind(a.id).execute(&state.db).await?;
            author_row(&state.db, a.id).await
        }
        Some(other) => {
            let mut tx = state.db.begin().await?;
            for (id, book_key) in sqlx::query_as::<_, (i64, String)>("SELECT id, key FROM books WHERE author_id = ?").bind(a.id).fetch_all(&mut *tx).await? {
                let clash: i64 =
                    sqlx::query_scalar("SELECT COUNT(*) FROM books WHERE author_id = ? AND key = ?").bind(other.id).bind(&book_key).fetch_one(&mut *tx).await?;
                if clash > 0 {
                    sqlx::query("UPDATE books SET key = ? WHERE id = ?")
                        .bind(local_key(&[name, &format!("{book_key}-{id}")]))
                        .bind(id)
                        .execute(&mut *tx)
                        .await?;
                }
                sqlx::query("UPDATE books SET author_id = ? WHERE id = ?").bind(other.id).bind(id).execute(&mut *tx).await?;
            }
            sqlx::query("UPDATE downloads SET author_id = ? WHERE author_id = ?").bind(other.id).bind(a.id).execute(&mut *tx).await?;
            sqlx::query("DELETE FROM authors WHERE id = ?").bind(a.id).execute(&mut *tx).await?;
            tx.commit().await?;
            author_row(&state.db, other.id).await
        }
    }
}

/// An author's bio and photo, and the books of theirs not on disk (monitored when the author
/// is and wants new books). Audiobook authors only for now: OpenLibrary's lists are too noisy.
pub async fn refresh_author(state: &AppState, author_id: i64) -> AppResult<()> {
    let a = author_row(&state.db, author_id).await?;
    if is_local(&a.key) {
        sqlx::query("UPDATE authors SET refreshed_at = ? WHERE id = ?").bind(db::now()).bind(author_id).execute(&state.db).await?;
        return Ok(());
    }
    if a.kind == "book" {
        return refresh_ebook_author(state, &a).await;
    }
    let audible = Audible::new(state.http.clone());
    let up = |e: anyhow::Error| AppError::Upstream(format!("{e:#}"));
    if let Ok(info) = audible.author(&a.key).await {
        sqlx::query("UPDATE authors SET overview = COALESCE(?, overview), image_url = COALESCE(?, image_url) WHERE id = ?")
            .bind(info.description)
            .bind(info.image)
            .bind(author_id)
            .execute(&state.db)
            .await?;
    }
    let products = audible.author_books(&a.name, LANGUAGE).await.map_err(up)?;
    let existing = books_of(&state.db, author_id).await?;
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    for p in products.iter().filter(|p| p.real_authors().iter().any(|x| x.asin.as_deref() == Some(a.key.as_str()) || same_name(&x.name, &a.name))) {
        let title = p.title.clone().unwrap_or_default();
        if let Some(b) = existing.iter().find(|b| b.key == p.asin && b.file_path.is_none()) {
            // (A book not on disk takes the series Audible gives it now.)
            let (series, position) = p.main_series().map_or((None, None), |(s, q)| (Some(s), q));
            if (&b.series, &b.series_position) != (&series, &position) {
                sqlx::query("UPDATE books SET series = ?, series_position = ? WHERE id = ?").bind(series).bind(position).bind(b.id).execute(&state.db).await?;
            }
        }
        if title.is_empty() || existing.iter().any(|b| b.key == p.asin || same_name(&b.title, &title)) {
            continue;
        }
        let f = from_product(p);
        let upcoming = f.release_date.as_deref().is_none_or(|d| d > today.as_str());
        let monitored = a.monitored && a.monitor_new == "all" && (upcoming || a.refreshed_at.is_some());
        sqlx::query(
            "INSERT INTO books (author_id, key, title, subtitle, series, series_position, release_date, cover_url, overview, narrators, language, runtime_min,
               monitored, linked_at, added_at) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?) ON CONFLICT(author_id, key) DO NOTHING",
        )
        .bind(author_id)
        .bind(&f.key)
        .bind(&title)
        .bind(&f.subtitle)
        .bind(f.series.as_ref().map(|s| s.0.clone()))
        .bind(f.series.as_ref().and_then(|s| s.1.clone()))
        .bind(&f.release_date)
        .bind(&f.cover)
        .bind(&f.overview)
        .bind(serde_json::to_string(&f.narrators).unwrap())
        .bind(&f.language)
        .bind(f.runtime)
        .bind(monitored)
        .bind(db::now())
        .bind(db::now())
        .execute(&state.db)
        .await?;
    }
    sqlx::query("UPDATE authors SET refreshed_at = ? WHERE id = ?").bind(db::now()).bind(author_id).execute(&state.db).await?;
    Ok(())
}

/// An ebook author's works from OpenLibrary (the most published 100; only when the author was
/// added by hand or by a request: for authors found on disk the list is mostly noise).
async fn refresh_ebook_author(state: &AppState, a: &AuthorRow) -> AppResult<()> {
    if a.source != "scan" {
        let works = OpenLibrary::new(state.http.clone()).author_works(&a.key).await.map_err(|e| AppError::Upstream(format!("{e:#}")))?;
        let existing = books_of(&state.db, a.id).await?;
        for w in works {
            if existing.iter().any(|b| b.key == w.id() || same_name(&b.title, &w.title)) {
                continue;
            }
            sqlx::query(
                "INSERT INTO books (author_id, key, title, subtitle, release_date, cover_url, monitored, linked_at, added_at)
                 VALUES (?,?,?,?,?,?,?,?,?) ON CONFLICT(author_id, key) DO NOTHING",
            )
            .bind(a.id)
            .bind(w.id())
            .bind(&w.title)
            .bind(w.subtitle.clone().unwrap_or_default())
            .bind(w.first_publish_year.map(|y| y.to_string()))
            .bind(w.cover())
            .bind(a.monitored && a.monitor_new == "all" && a.refreshed_at.is_some())
            .bind(db::now())
            .bind(db::now())
            .execute(&state.db)
            .await?;
        }
    }
    sqlx::query("UPDATE authors SET refreshed_at = ? WHERE id = ?").bind(db::now()).bind(a.id).execute(&state.db).await?;
    Ok(())
}

/// Which of a new author's books to want: all of them, only those not out yet, or none.
#[derive(Debug, Clone, Copy, serde::Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum BookMonitor {
    All,
    #[default]
    Future,
    None,
}

pub struct NewAuthor {
    pub kind: String,
    pub key: String,
    pub name: String,
    pub quality_profile_id: i64,
    pub root_folder_id: i64,
    pub monitored: bool,
    pub monitor: BookMonitor,
    pub source: &'static str,
}

/// Add an author found on Audible / OpenLibrary, with their books.
pub async fn add_author(state: &AppState, n: &NewAuthor) -> AppResult<AuthorRow> {
    if let Some(id) =
        sqlx::query_scalar::<_, i64>("SELECT id FROM authors WHERE kind = ? AND key = ?").bind(&n.kind).bind(&n.key).fetch_optional(&state.db).await?
    {
        return Err(AppError::Conflict(format!("author is already in the library (id {id})")));
    }
    let profile = crate::library::profile(&state.db, n.quality_profile_id).await.map_err(|_| crate::error::bad("unknown quality profile"))?;
    if profile.kind != crate::libraries::profile_kind(&n.kind) {
        return Err(crate::error::bad(format!("{} isn't a {} profile", profile.name, crate::libraries::profile_kind(&n.kind))));
    }
    let root = crate::library::root_folder(&state.db, n.root_folder_id).await.map_err(|_| crate::error::bad("unknown root folder"))?;
    if root.media_type != n.kind {
        return Err(crate::error::bad(format!("that root folder isn't for {}s", n.kind)));
    }
    // A local author of that name (found on disk) becomes this one.
    let local: Option<AuthorRow> = sqlx::query_as("SELECT * FROM authors WHERE kind = ? AND key LIKE 'local:%'")
        .bind(&n.kind)
        .fetch_all(&state.db)
        .await?
        .into_iter()
        .find(|a: &AuthorRow| same_name(&a.name, &n.name));
    let set = state.settings().await;
    let id = match local {
        Some(l) => {
            sqlx::query("UPDATE authors SET key = ?, name = ?, monitored = ?, monitor_new = ?, quality_profile_id = ?, source = ?, refreshed_at = NULL WHERE id = ?")
                .bind(&n.key)
                .bind(&n.name)
                .bind(n.monitored)
                .bind(if n.monitor == BookMonitor::None { "none" } else { "all" })
                .bind(n.quality_profile_id)
                .bind(n.source)
                .bind(l.id)
                .execute(&state.db)
                .await?;
            l.id
        }
        None => sqlx::query(
            "INSERT INTO authors (kind, key, name, monitored, monitor_new, quality_profile_id, root_folder_id, path, source, added_at) VALUES (?,?,?,?,?,?,?,?,?,?)",
        )
        .bind(&n.kind)
        .bind(&n.key)
        .bind(&n.name)
        .bind(n.monitored)
        .bind(if n.monitor == BookMonitor::None { "none" } else { "all" })
        .bind(n.quality_profile_id)
        .bind(n.root_folder_id)
        .bind(crate::library::join(&root.path, &crate::naming::author_folder(&set, &crate::naming::Author { name: &n.name })))
        .bind(n.source)
        .bind(db::now())
        .execute(&state.db)
        .await?
        .last_insert_rowid(),
    };
    refresh_author(state, id).await?;
    // Monitor what was asked for (refresh_author only wants new releases on a first run).
    if n.monitor == BookMonitor::All {
        sqlx::query("UPDATE books SET monitored = 1 WHERE author_id = ?").bind(id).execute(&state.db).await?;
    }
    author_row(&state.db, id).await
}

/// A series' name for comparing: "The Children of Time Novels" and "Children of Time" are one.
fn series_key(name: &str) -> String {
    let lower = name.to_lowercase();
    let mut words: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    if words.len() > 1 && words[0] == "the" {
        words.remove(0);
    }
    while words.len() > 1 && matches!(words[words.len() - 1], "series" | "novels" | "novel" | "books" | "saga" | "trilogy") {
        words.pop();
    }
    words.concat()
}

/// One name for each of an author's series. A book named from its folder can say "The Children
/// of Time Novels" where Audible says "Children of Time", or list several ("The Mistborn Saga,
/// The Cosmere"): it takes the name Audible uses for the author's other books (else the most
/// used), so the series is one series in the library and on disk. Returns (book id, new name).
fn unified(books: &[(i64, String, String)]) -> Vec<(i64, String)> {
    use std::collections::HashMap;
    // Each name's books: (from Audible / OpenLibrary, all).
    let mut uses: HashMap<&str, (usize, usize)> = HashMap::new();
    for (_, key, series) in books {
        let u = uses.entry(series.as_str()).or_default();
        u.0 += usize::from(!is_local(key));
        u.1 += 1;
    }
    let mut best: HashMap<String, &str> = HashMap::new();
    for (&name, &(linked, all)) in &uses {
        let slot = best.entry(series_key(name)).or_insert(name);
        let (l, a) = uses[*slot];
        if (linked, all, std::cmp::Reverse(name.len()), std::cmp::Reverse(name)) > (l, a, std::cmp::Reverse(slot.len()), std::cmp::Reverse(*slot)) {
            *slot = name;
        }
    }
    let known = |name: &str| best.get(&series_key(name)).copied();
    let mut out = Vec::new();
    for (id, _, series) in books {
        let name = known(series).filter(|_| !series.contains(", ") || uses[series.as_str()].0 > 0).or_else(|| {
            // ("A, B": the one of them the author has, a numbered series before a reading order.)
            let parts: Vec<&str> = series.split(", ").map(str::trim).filter(|p| !p.is_empty()).collect();
            let mut found: Vec<&str> = parts.iter().filter_map(|p| known(p)).filter(|n| n != series).collect();
            found.sort_by_key(|n| n.contains('['));
            found.first().copied().or_else(|| known(series))
        });
        if let Some(name) = name.filter(|n| n != series) {
            out.push((*id, name.to_string()));
        }
    }
    out
}

/// Give each author's series one name (see `unified`).
pub async fn unify_series(db: &sqlx::SqlitePool) -> anyhow::Result<usize> {
    let rows: Vec<(i64, i64, String, String)> =
        sqlx::query_as("SELECT id, author_id, key, series FROM books WHERE series IS NOT NULL AND series != '' ORDER BY author_id, id").fetch_all(db).await?;
    let mut changed = 0;
    for chunk in rows.chunk_by(|a, b| a.1 == b.1) {
        let books: Vec<(i64, String, String)> = chunk.iter().map(|(id, _, key, series)| (*id, key.clone(), series.clone())).collect();
        for (id, name) in unified(&books) {
            sqlx::query("UPDATE books SET series = ? WHERE id = ?").bind(name).bind(id).execute(db).await?;
            changed += 1;
        }
    }
    Ok(changed)
}

/// Task part: link books not linked yet (a few at a time), then refresh their authors.
pub async fn link_pending(state: &AppState) -> anyhow::Result<String> {
    use futures::stream::{self, StreamExt};
    let todo: Vec<i64> = sqlx::query_scalar("SELECT id FROM books WHERE linked_at IS NULL AND file_path IS NOT NULL ORDER BY id").fetch_all(&state.db).await?;
    let results: Vec<AppResult<bool>> = stream::iter(todo.clone()).map(|id| async move { link_book(state, id).await }).buffer_unordered(4).collect().await;
    let found = results.iter().filter(|r| matches!(r, Ok(true))).count();
    let failed = results.iter().filter(|r| r.is_err()).count();
    for e in results.iter().filter_map(|r| r.as_ref().err()).take(3) {
        tracing::warn!("book linking: {e}");
    }
    let authors: Vec<i64> = sqlx::query_scalar("SELECT id FROM authors WHERE refreshed_at IS NULL ORDER BY id").fetch_all(&state.db).await?;
    let mut refreshed = 0;
    for id in &authors {
        match refresh_author(state, *id).await {
            Ok(()) => refreshed += 1,
            Err(e) => tracing::warn!(author = id, "author refresh: {e}"),
        }
    }
    let renamed = unify_series(&state.db).await?;
    Ok(format!("{found} of {} books linked ({failed} failed), {refreshed} authors refreshed, {renamed} series names made the same", todo.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_names() {
        assert_eq!(local_key(&["Adrian Tchaikovsky", "Children of Time"]), "local:adriantchaikovsky/childrenoftime");
        assert!(is_local("local:x") && !is_local("B071Y9TTHC"));
        assert!(same_name("Isaac Asimov", "isaac asimov") && !same_name("Isaac Asimov", "Asimov"));
    }

    #[test]
    fn one_name_for_each_series() {
        assert_eq!(series_key("The Children of Time Novels"), series_key("Children of Time"));
        assert_eq!(series_key("Sprawl Trilogy Series"), series_key("The Sprawl"));
        assert_ne!(series_key("Riftwar Saga"), series_key("Riftwar Cycle"));
        assert_eq!(series_key("The Series"), "series");
        let b = |id: i64, key: &str, series: &str| (id, key.to_string(), series.to_string());
        let local = "local:x";
        let books = [
            b(1, "B1", "Children of Time"),
            b(2, "B2", "Children of Time"),
            b(3, local, "The Children of Time Novels"),
            b(4, "B4", "The Mistborn Saga"),
            b(5, "B5", "The Cosmere"),
            b(6, local, "The Mistborn Saga, The Cosmere"),
            b(7, local, "Riftwar Cycle [Publication Order], Riftwar Cycle [Chronological Order], Riftwar Saga"),
            b(8, "B8", "Riftwar Saga"),
            b(9, "B9", "Riftwar Cycle [Publication Order]"),
            b(10, local, "Spells, Swords, & Stealth"),
            b(11, local, "the dark tower"),
            b(12, local, "The Dark Tower"),
            b(13, local, "The Dark Tower"),
        ];
        let mut got = unified(&books);
        got.sort();
        let want: Vec<(i64, String)> =
            [(3, "Children of Time"), (6, "The Mistborn Saga"), (7, "Riftwar Saga"), (11, "The Dark Tower")].iter().map(|(i, n)| (*i, n.to_string())).collect();
        assert_eq!(got, want);
    }
}
