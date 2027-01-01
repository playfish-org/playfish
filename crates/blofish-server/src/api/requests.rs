// crates/blofish-server/src/api/requests.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// API routes for listing, creating, approving and declining media requests.

use crate::auth::{Admin, CurrentUser};
use crate::error::{AppError, AppResult, bad};
use crate::requests::{self, Request, RequestRow};
use crate::state::AppState;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/requests", get(list).post(create))
        .route("/requests/downloads", get(downloads))
        .route("/requests/{id}", delete(remove))
        .route("/requests/{id}/approve", post(approve))
        .route("/requests/{id}/decline", post(decline))
}

#[derive(Deserialize)]
struct ListQ {
    status: Option<String>,
    /// Admins: only this user's requests.
    user_id: Option<i64>,
}

async fn list(State(s): State<AppState>, CurrentUser(u): CurrentUser, Query(q): Query<ListQ>) -> AppResult<Json<Vec<Request>>> {
    let rows: Vec<RequestRow> = sqlx::query_as("SELECT * FROM requests WHERE (?1 IS NULL OR status = ?1) AND user_id = COALESCE(?2, user_id) ORDER BY id DESC")
        .bind(q.status.filter(|s| !s.is_empty()))
        // Users only ever see their own.
        .bind(if u.is_admin() { q.user_id } else { Some(u.id) })
        .fetch_all(&s.db)
        .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(requests::to_api(&s, r).await?);
    }
    Ok(Json(out))
}

/// A request with how it's getting on: the title in the library once it's there, and its
/// downloads while they run.
#[derive(Serialize)]
struct RequestProgress {
    #[serde(flatten)]
    request: Request,
    /// The movie, series or artist in the library (its id), once it's there.
    movie_id: Option<i64>,
    series_id: Option<i64>,
    artist_id: Option<i64>,
    /// Its downloads that are queued, running, importing or failed (newest first).
    downloads: Vec<Download>,
}

#[derive(Serialize)]
struct Download {
    /// "The Matrix (1999)", "Severance S02E03"…
    media_title: String,
    /// queued | downloading | importing | failed
    status: String,
    /// 0..1
    progress: f64,
    /// Bytes a second.
    download_rate: u64,
    /// Seconds left, if the torrent client knows.
    eta: Option<u64>,
    size: i64,
    quality: String,
    error: Option<String>,
}

/// Requests (users: their own; admins: everyone's, or one user's) with their titles in the
/// library and their downloads' progress: what a player shows as "Downloads".
async fn downloads(State(s): State<AppState>, CurrentUser(u): CurrentUser, Query(q): Query<ListQ>) -> AppResult<Json<Vec<RequestProgress>>> {
    let Json(list) = list(State(s.clone()), CurrentUser(u), Query(q)).await?;
    let active: Vec<crate::downloads::DownloadRow> =
        sqlx::query_as("SELECT * FROM downloads WHERE status IN ('queued','downloading','importing','failed') ORDER BY id DESC").fetch_all(&s.db).await?;
    // (Without the torrent client there's no progress, but the list still shows.)
    let torrents = if active.is_empty() { vec![] } else { s.torrent().await.list(None).await.unwrap_or_default() };
    let mut out = Vec::with_capacity(list.len());
    for request in list {
        let id = |table: &str, col: &str, v: String| {
            let sql = format!("SELECT id FROM {table} WHERE {col} = ?");
            let db = s.db.clone();
            async move { sqlx::query_scalar::<_, i64>(&sql).bind(v).fetch_optional(&db).await }
        };
        let (movie_id, series_id, artist_id) = match request.media_type.as_str() {
            "movie" => (id("movies", "tmdb_id", request.tmdb_id.to_string()).await?, None, None),
            "tv" => (None, id("series", "tmdb_id", request.tmdb_id.to_string()).await?, None),
            "music" => match request.mbid.clone() {
                Some(m) => (None, None, id("artists", "mbid", m).await?),
                None => (None, None, None),
            },
            _ => (None, None, None),
        };
        let mut downloads = vec![];
        for dl in active.iter().filter(|d| {
            (movie_id.is_some() && d.movie_id == movie_id)
                || (series_id.is_some() && d.series_id == series_id)
                || (artist_id.is_some() && d.artist_id == artist_id)
        }) {
            let t = torrents.iter().find(|t| t.info_hash == dl.info_hash);
            let title = crate::downloads::media_title(&s, dl).await;
            let i = crate::downloads::queue_item(dl.clone(), t, title);
            downloads.push(Download {
                media_title: i.media_title,
                status: i.status,
                progress: i.progress,
                download_rate: i.download_rate,
                eta: i.eta,
                size: i.size,
                quality: i.quality.name.to_string(),
                error: i.error,
            });
        }
        out.push(RequestProgress { request, movie_id, series_id, artist_id, downloads });
    }
    Ok(Json(out))
}

#[derive(Deserialize)]
struct NewRequest {
    media_type: String,
    #[serde(default)]
    tmdb_id: i64,
    /// Music: the artist, and the albums (release-group ids; none = its studio albums).
    #[serde(default)]
    mbid: Option<String>,
    #[serde(default)]
    albums: Option<Vec<String>>,
    seasons: Option<Vec<i64>>,
    /// Admins only: the library it goes to (else routed by library rules).
    #[serde(default)]
    library_id: Option<i64>,
}

async fn create(State(s): State<AppState>, CurrentUser(u): CurrentUser, Json(b): Json<NewRequest>) -> AppResult<Json<Request>> {
    if b.media_type == "movie" && b.seasons.is_some() {
        return Err(bad("seasons only apply to series"));
    }
    if b.media_type == "music" {
        let mbid = b.mbid.ok_or_else(|| bad("a music request needs the artist's mbid"))?;
        let r = crate::music_requests::create(&s, &u, &mbid, b.albums).await?;
        return Ok(Json(requests::to_api(&s, r).await?));
    }
    let library = if u.is_admin() { b.library_id } else { None };
    let r = requests::create(&s, &u, &b.media_type, b.tmdb_id, b.seasons, library).await?;
    Ok(Json(requests::to_api(&s, r).await?))
}

#[derive(Deserialize, Default)]
struct ApproveBody {
    quality_profile_id: Option<i64>,
    root_folder_id: Option<i64>,
    library_id: Option<i64>,
}

async fn approve(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>, body: Option<Json<ApproveBody>>) -> AppResult<Json<Request>> {
    let b = body.map(|Json(b)| b).unwrap_or_default();
    let r = requests::approve(&s, id, b.quality_profile_id, b.root_folder_id, b.library_id).await?;
    Ok(Json(requests::to_api(&s, r).await?))
}

async fn decline(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<Json<Request>> {
    let r = requests::decline(&s, id).await?;
    Ok(Json(requests::to_api(&s, r).await?))
}

async fn remove(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path(id): Path<i64>) -> AppResult<StatusCode> {
    let r = requests::row(&s, id).await?;
    if !u.is_admin() && (r.user_id != u.id || r.status != "pending") {
        return Err(AppError::Forbidden);
    }
    sqlx::query("DELETE FROM requests WHERE id = ?").bind(id).execute(&s.db).await?;
    Ok(StatusCode::NO_CONTENT)
}
