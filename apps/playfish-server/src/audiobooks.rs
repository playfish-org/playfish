// apps/playfish-server/src/audiobooks.rs
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Audiobooks: the list, one book's parts and chapters, its cover, and its files to listen to.

//! An audiobook is one file (often an .m4b with chapters) or a folder of them (one per part or
//! chapter, in order by name). The player plays the files one after another; a place in the
//! book is seconds from its start, across all its files, so it's saved as one number.

use crate::api::{CurrentUser, Guard};
use crate::error::{AppError, AppResult};
use crate::source::Source;
use crate::state::AppState;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderValue, header};
use axum::response::Response;
use axum::routing::get;
use axum::{Json, Router};
use futures::StreamExt;
use libfish_model::{BookEntry, BookFile};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/audiobooks", get(list))
        .route("/audiobooks/{id}", get(detail))
        .route("/books/{id}/cover", get(cover))
        .route("/stream/audiobook/{id}/{part}", get(stream))
}

/// One of the book's files.
#[derive(Debug, Serialize)]
struct Part {
    title: String,
    /// Seconds.
    duration: f64,
}

/// A chapter, from where it starts in the whole book (seconds).
#[derive(Debug, Serialize, PartialEq)]
struct Chapter {
    title: String,
    start: f64,
}

#[derive(Serialize)]
struct Detail {
    #[serde(flatten)]
    book: BookEntry,
    parts: Vec<Part>,
    chapters: Vec<Chapter>,
    /// The whole book, seconds.
    duration: f64,
}

async fn list(State(s): State<AppState>, CurrentUser(u): CurrentUser) -> AppResult<Json<Vec<BookEntry>>> {
    Ok(Json(Guard::of(&s, &u).await?.audiobooks()))
}

/// The book's files, in the order they're listened to.
async fn files(s: &AppState, id: i64) -> AppResult<Vec<BookFile>> {
    let Source::Blofish(c) = s.client().await? else { return Err(AppError::NotFound) };
    let mut files = c.book_files(id).await?;
    files.sort_by(|a, b| natural(&a.path, &b.path));
    Ok(files)
}

async fn detail(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path(id): Path<i64>) -> AppResult<Json<Detail>> {
    let book = Guard::of(&s, &u).await?.audiobook(id)?;
    let files = files(&s, id).await?;
    // (Probed a few at a time: a book can be a hundred files. Probes are kept, so it's quick after.)
    let paths: Vec<std::path::PathBuf> = files.iter().map(|f| s.local_path(&f.path)).collect();
    let probes: Vec<anyhow::Result<crate::transcode::Probe>> =
        futures::stream::iter(paths).map(|p| tokio::spawn(async move { crate::transcode::probe(&p).await })).buffered(6).map(|r| r.unwrap_or_else(|e| Err(e.into()))).collect().await;
    let mut parts = Vec::new();
    let mut chapters = Vec::new();
    let mut at = 0.0;
    for (f, probe) in files.iter().zip(probes) {
        let probe = probe.map_err(|e| {
            tracing::warn!("audiobook {id}: {}: {e:#}", f.path);
            AppError::NotFound
        })?;
        let title = part_title(&f.path);
        chapters.extend(chapters_of(&title, at, &probe.chapters));
        parts.push(Part { title, duration: probe.duration });
        at += probe.duration;
    }
    Ok(Json(Detail { book, parts, chapters, duration: at }))
}

/// A part's chapters in book time: its own (an .m4b's), else the part itself is one.
fn chapters_of(title: &str, at: f64, own: &[crate::transcode::Chapter]) -> Vec<Chapter> {
    if own.len() > 1 {
        own.iter()
            .enumerate()
            .map(|(i, c)| Chapter { title: if c.title.trim().is_empty() { format!("Chapter {}", i + 1) } else { c.title.trim().to_string() }, start: at + c.start })
            .collect()
    } else {
        vec![Chapter { title: title.to_string(), start: at }]
    }
}

/// A file's name without its folder and extension.
fn part_title(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.').map_or(name, |(stem, _)| stem).to_string()
}

/// Names in the order people mean: "Part 2" before "Part 10".
fn natural(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.as_bytes(), b.as_bytes());
    loop {
        match (a.first(), b.first()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let n = |s: &[u8]| s.iter().take_while(|c| c.is_ascii_digit()).count();
                let (na, nb) = (n(a), n(b));
                let (da, db) = (&a[..na], &b[..nb]);
                let trim = |d: &[u8]| -> usize { d.iter().take_while(|&&c| c == b'0').count() };
                let (ta, tb) = (&da[trim(da)..], &db[trim(db)..]);
                let o = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
                if o != Ordering::Equal {
                    return o;
                }
                a = &a[na..];
                b = &b[nb..];
            }
            (Some(x), Some(y)) => {
                let o = x.to_ascii_lowercase().cmp(&y.to_ascii_lowercase());
                if o != Ordering::Equal {
                    return o;
                }
                a = &a[1..];
                b = &b[1..];
            }
        }
    }
}

#[derive(Deserialize)]
struct WidthQ {
    #[serde(default)]
    w: u32,
}

/// The cover in the book's folder, through Blofish.
async fn cover(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path(id): Path<i64>, Query(q): Query<WidthQ>) -> AppResult<Response> {
    Guard::of(&s, &u).await?.audiobook(id)?;
    crate::api::blofish_picture(&s, &format!("/books/{id}/cover?w={}", q.w)).await
}

/// One of the book's files (`part` counts from 0).
async fn stream(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path((id, part)): Path<(i64, usize)>, req: Request) -> AppResult<Response> {
    Guard::of(&s, &u).await?.audiobook(id)?;
    let files = files(&s, id).await?;
    let f = files.get(part).ok_or(AppError::NotFound)?;
    let mut res = crate::stream::file(&s, &f.path, req).await?;
    // (Browsers don't know .m4b, and some won't play what they're told is a download.)
    let lower = f.path.to_ascii_lowercase();
    if lower.ends_with(".m4b") || lower.ends_with(".m4a") {
        res.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("audio/mp4"));
    }
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_in_the_order_people_mean() {
        let mut v = vec!["/b/Part 10.mp3", "/b/Part 2.mp3", "/b/part 1.mp3", "/b/Part 02b.mp3"];
        v.sort_by(|a, b| natural(a, b));
        assert_eq!(v, ["/b/part 1.mp3", "/b/Part 2.mp3", "/b/Part 02b.mp3", "/b/Part 10.mp3"]);
        assert_eq!(part_title("/a/b/01 - Opening.mp3"), "01 - Opening");
    }

    #[test]
    fn chapters_in_book_time() {
        let own = |t: &[(&str, f64)]| t.iter().map(|(title, start)| crate::transcode::Chapter { start: *start, end: 0.0, title: title.to_string() }).collect::<Vec<_>>();
        assert_eq!(chapters_of("Part 2", 100.0, &[]), [Chapter { title: "Part 2".into(), start: 100.0 }]);
        let c = chapters_of("Book", 0.0, &own(&[("Intro", 0.0), ("", 60.0)]));
        assert_eq!(c, [Chapter { title: "Intro".into(), start: 0.0 }, Chapter { title: "Chapter 2".into(), start: 60.0 }]);
    }
}
