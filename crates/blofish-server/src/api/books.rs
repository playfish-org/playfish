// crates/blofish-server/src/api/books.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// API routes for authors, books and audiobooks, covers and scan progress.

//! Books and audiobooks: authors, books, covers and how far the scan and linking are.

use crate::auth::{Admin, CurrentUser};
use crate::books::{self, Author, AuthorDetail, Book, BookEntry, BookFile};
use crate::error::{AppError, AppResult, bad};
use crate::library;
use crate::state::AppState;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/authors", get(list).post(add))
        .route("/authors/lookup", get(lookup))
        .route("/authors/{id}/search", post(search_author))
        .route("/books/{id}/search", post(search_book))
        .route("/books/{id}/releases", get(book_releases))
        .route("/authors/{id}", get(detail).put(update).delete(remove))
        .route("/authors/{id}/refresh", post(refresh))
        .route("/authors/{id}/rename", get(rename_preview).post(rename))
        .route("/books", get(on_disk))
        .route("/books/progress", get(progress))
        .route("/books/{id}", get(book).put(update_book))
        .route("/books/{id}/cover", get(cover))
}

#[derive(Deserialize)]
struct LookupQ {
    kind: String,
    q: String,
}

#[derive(Serialize)]
struct LookupItem {
    key: String,
    name: String,
    /// What they're known for (OpenLibrary's top work), when there is that.
    known_for: Option<String>,
    author_id: Option<i64>,
}

/// Authors on Audible (audiobooks) or OpenLibrary (books) with this name.
async fn lookup(State(s): State<AppState>, _a: Admin, Query(q): Query<LookupQ>) -> AppResult<Json<Vec<LookupItem>>> {
    let up = |e: anyhow::Error| AppError::Upstream(format!("{e:#}"));
    let found: Vec<(String, String, Option<String>)> = if q.kind == "audiobook" {
        crate::audible::Audible::new(s.http.clone()).find_authors(q.q.trim()).await.map_err(up)?.into_iter().map(|(k, n)| (k, n, None)).collect()
    } else {
        crate::openlibrary::OpenLibrary::new(s.http.clone())
            .find_authors(q.q.trim())
            .await
            .map_err(up)?
            .into_iter()
            .map(|a| {
                (
                    a.key,
                    a.name,
                    a.top_work.map(|w| match a.birth_date {
                        Some(b) => format!("{w} · born {b}"),
                        None => w,
                    }),
                )
            })
            .collect()
    };
    let known: Vec<(String, i64)> = sqlx::query_as("SELECT key, id FROM authors WHERE kind = ?").bind(&q.kind).fetch_all(&s.db).await?;
    Ok(Json(
        found
            .into_iter()
            .map(|(key, name, known_for)| LookupItem { author_id: known.iter().find(|(k, _)| *k == key).map(|(_, id)| *id), key, name, known_for })
            .collect(),
    ))
}

#[derive(Deserialize)]
struct NewAuthorBody {
    kind: String,
    key: String,
    name: String,
    quality_profile_id: i64,
    root_folder_id: i64,
    #[serde(default = "yes")]
    monitored: bool,
    #[serde(default)]
    monitor: books::BookMonitor,
    #[serde(default)]
    search_now: bool,
}
fn yes() -> bool {
    true
}

async fn add(State(s): State<AppState>, _a: Admin, Json(b): Json<NewAuthorBody>) -> AppResult<Json<Author>> {
    let row = books::add_author(
        &s,
        &books::NewAuthor {
            kind: b.kind,
            key: b.key,
            name: b.name,
            quality_profile_id: b.quality_profile_id,
            root_folder_id: b.root_folder_id,
            monitored: b.monitored,
            monitor: b.monitor,
            source: "user",
        },
    )
    .await?;
    if b.search_now {
        let st = s.clone();
        let id = row.id;
        tokio::spawn(async move {
            if let Err(e) = search_wanted(&st, id, crate::search::Source::Auto).await {
                tracing::warn!("search after add: {e}");
            }
        });
    }
    Ok(Json(books::author(&s.db, row.id).await?))
}

/// Search for an author's wanted books (monitored, out, missing or below the cutoff), at most 10.
async fn search_wanted(s: &AppState, author_id: i64, source: crate::search::Source) -> AppResult<(usize, String)> {
    let wanted: Vec<i64> = books::wanted_books(&s.db, false)
        .await?
        .into_iter()
        .chain(books::wanted_books(&s.db, true).await?)
        .filter(|(_, a)| a.id == author_id)
        .map(|(b, _)| b.id)
        .collect();
    if wanted.is_empty() {
        return Ok((0, "nothing wanted".into()));
    }
    let mut grabbed = 0;
    for id in wanted.iter().take(10) {
        if let Ok((Some(_), _)) = crate::search::search_book(s, *id, source).await {
            grabbed += 1;
        }
    }
    Ok((grabbed, format!("searched {} book(s), grabbed {grabbed}", wanted.len().min(10))))
}

#[derive(Serialize)]
struct SearchResult<T> {
    grabbed: T,
    message: String,
}

async fn search_author(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<Json<SearchResult<usize>>> {
    let (grabbed, message) = search_wanted(&s, id, crate::search::Source::Manual).await?;
    Ok(Json(SearchResult { grabbed, message }))
}

async fn search_book(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<Json<SearchResult<Option<crate::indexers::Release>>>> {
    let (grabbed, message) = crate::search::search_book(&s, id, crate::search::Source::Manual).await?;
    Ok(Json(SearchResult { grabbed, message }))
}

async fn book_releases(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<Json<Vec<crate::indexers::Release>>> {
    Ok(Json(crate::search::book_releases(&s, id, crate::search::Source::Manual).await?.2))
}

#[derive(Deserialize)]
struct KindQ {
    kind: Option<String>,
}

async fn list(State(s): State<AppState>, _a: Admin, Query(q): Query<KindQ>) -> AppResult<Json<Vec<Author>>> {
    Ok(Json(books::authors(&s.db, q.kind.as_deref()).await?))
}

/// Every book on disk of a kind (`?kind=audiobook`), with its author: for players.
async fn on_disk(State(s): State<AppState>, _a: Admin, Query(q): Query<KindQ>) -> AppResult<Json<Vec<BookEntry>>> {
    Ok(Json(books::on_disk(&s.db, q.kind.as_deref()).await?))
}

async fn detail(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<Json<AuthorDetail>> {
    Ok(Json(books::author_detail(&s.db, id).await?))
}

#[derive(Deserialize)]
struct AuthorUpdate {
    monitored: Option<bool>,
    quality_profile_id: Option<i64>,
    /// "all" (new books are wanted) or "none".
    monitor_new: Option<String>,
}

async fn update(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>, Json(b): Json<AuthorUpdate>) -> AppResult<Json<Author>> {
    let a = books::author_row(&s.db, id).await?;
    sqlx::query("UPDATE authors SET source = 'user' WHERE id = ? AND source = 'scan'").bind(id).execute(&s.db).await?;
    if let Some(m) = b.monitored {
        sqlx::query("UPDATE authors SET monitored = ? WHERE id = ?").bind(m).bind(id).execute(&s.db).await?;
    }
    if let Some(p) = b.quality_profile_id {
        let profile = library::profile(&s.db, p).await.map_err(|_| bad("unknown quality profile"))?;
        if profile.kind != crate::libraries::profile_kind(&a.kind) {
            return Err(bad(format!("{} isn't a {} profile", profile.name, crate::libraries::profile_kind(&a.kind))));
        }
        sqlx::query("UPDATE authors SET quality_profile_id = ? WHERE id = ?").bind(p).bind(id).execute(&s.db).await?;
    }
    if let Some(m) = b.monitor_new {
        if m != "all" && m != "none" {
            return Err(bad("monitor_new must be all or none"));
        }
        sqlx::query("UPDATE authors SET monitor_new = ? WHERE id = ?").bind(m).bind(id).execute(&s.db).await?;
    }
    Ok(Json(books::author(&s.db, id).await?))
}

/// Remove an author and their books from the library (files on disk stay).
async fn remove(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<StatusCode> {
    let a = books::author_row(&s.db, id).await?;
    sqlx::query("DELETE FROM authors WHERE id = ?").bind(id).execute(&s.db).await?;
    // Their files go back to the catalog as unplaced, so the next scan doesn't add them again.
    sqlx::query("UPDATE book_files SET status = 'unmatched', reason = 'author removed from the library' WHERE book_id IS NULL AND status = 'matched'")
        .execute(&s.db)
        .await?;
    crate::history::add(
        &s.db,
        crate::history::Entry { event: "deleted", media_type: Some(if a.kind == "book" { "book" } else { "audiobook" }), title: a.name, ..Default::default() },
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

/// Look the author and their books up again.
async fn refresh(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<Json<AuthorDetail>> {
    books::author_row(&s.db, id).await?;
    sqlx::query("UPDATE books SET linked_at = NULL WHERE author_id = ? AND file_path IS NOT NULL").bind(id).execute(&s.db).await?;
    sqlx::query("UPDATE authors SET refreshed_at = NULL WHERE id = ?").bind(id).execute(&s.db).await?;
    s.tasks.trigger("book_match");
    Ok(Json(books::author_detail(&s.db, id).await?))
}

#[derive(Serialize)]
struct BookDetail {
    #[serde(flatten)]
    book: Book,
    author_name: String,
    kind: String,
    files: Vec<BookFile>,
}


async fn book(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<Json<BookDetail>> {
    let b = books::book_row(&s.db, id).await?;
    let a = books::author_row(&s.db, b.author_id).await?;
    let files: Vec<BookFile> = sqlx::query_as::<_, (String, i64, Option<String>)>("SELECT path, size, quality FROM book_files WHERE book_id = ? ORDER BY path")
        .bind(id)
        .fetch_all(&s.db)
        .await?
        .into_iter()
        .map(|(path, size, quality)| BookFile { path, size, quality })
        .collect();
    let busy = books::downloading_book_ids(&s.db).await?.contains(&id);
    Ok(Json(BookDetail { book: books::book_api(b, busy), author_name: a.name, kind: a.kind, files }))
}

#[derive(Deserialize)]
struct Monitored {
    monitored: bool,
}

async fn update_book(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>, Json(b): Json<Monitored>) -> AppResult<Json<Book>> {
    sqlx::query("UPDATE books SET monitored = ? WHERE id = ?").bind(b.monitored).bind(id).execute(&s.db).await?;
    let row = books::book_row(&s.db, id).await?;
    Ok(Json(books::book_api(row, false)))
}

/// The cover picture in an audiobook's folder (cover/folder/front .jpg/.png, else any image).
async fn cover(State(s): State<AppState>, _u: CurrentUser, Path(id): Path<i64>, Query(q): Query<crate::images::WidthQ>) -> AppResult<axum::response::Response> {
    let b = books::book_row(&s.db, id).await?;
    let kind: String = sqlx::query_scalar("SELECT kind FROM authors WHERE id = ?").bind(b.author_id).fetch_one(&s.db).await?;
    let w = s.settings().await.caches_images(&kind).then_some(q.w);
    crate::images::folder_cover_response(std::path::PathBuf::from(b.file_path.ok_or(AppError::NotFound)?), w).await
}

#[derive(Serialize)]
struct Progress {
    files: i64,
    books_on_disk: i64,
    /// Books on disk not looked up on Audible / OpenLibrary yet.
    books_to_link: i64,
    unmatched_files: i64,
    matching: bool,
}

async fn progress(State(s): State<AppState>, _a: Admin, Query(q): Query<KindQ>) -> AppResult<Json<Progress>> {
    let kind = q.kind;
    let (files, unmatched): (i64, i64) = sqlx::query_as(
        "SELECT COUNT(*), SUM(CASE WHEN bf.status = 'unmatched' THEN 1 ELSE 0 END) FROM book_files bf JOIN root_folders r ON r.id = bf.root_folder_id
         WHERE ?1 IS NULL OR r.media_type = ?1",
    )
    .bind(&kind)
    .fetch_one(&s.db)
    .await
    .map(|(f, u): (i64, Option<i64>)| (f, u.unwrap_or(0)))?;
    let (on_disk, to_link): (i64, Option<i64>) = sqlx::query_as(
        "SELECT COUNT(*), SUM(CASE WHEN b.linked_at IS NULL THEN 1 ELSE 0 END) FROM books b JOIN authors a ON a.id = b.author_id
         WHERE b.file_path IS NOT NULL AND (?1 IS NULL OR a.kind = ?1)",
    )
    .bind(&kind)
    .fetch_one(&s.db)
    .await?;
    let matching = s.tasks.list().iter().any(|t| t.name == "book_match" && t.running);
    Ok(Json(Progress { files, books_on_disk: on_disk, books_to_link: to_link.unwrap_or(0), unmatched_files: unmatched, matching }))
}

// ------------------------------------------------------------------ renaming (see rename.rs)

/// What renaming an audiobook author's folders and files would do.
async fn rename_preview(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<Json<crate::rename::Plan>> {
    let a = books::author_row(&s.db, id).await?;
    if a.kind != "audiobook" {
        return Err(bad("only audiobooks are renamed"));
    }
    Ok(Json(crate::rename::plan_author(&s, &a).await?))
}

/// Rename them. The plan is made afresh, never taken from the client.
async fn rename(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<Json<crate::rename::Outcome>> {
    let a = books::author_row(&s.db, id).await?;
    if a.kind != "audiobook" {
        return Err(bad("only audiobooks are renamed"));
    }
    let plan = crate::rename::plan_author(&s, &a).await?;
    Ok(Json(crate::rename::apply_all(&s, &[plan]).await))
}
