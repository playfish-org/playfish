// crates/blofish-server/src/api/activity.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// API routes for the queue, history, blocklist and torrent control.

//! Queue, history, blocklist and direct torrent control.

use super::{Page, PageQuery};
use crate::auth::Admin;
use crate::downloads::{self, DownloadRow, QueueItem};
use crate::error::{AppError, AppResult, bad};
use crate::searches::SearchItem;
use crate::state::AppState;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use torrent_api::{AddTorrent, TorrentInfo, TorrentSource, TorrentState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/activity", get(activity))
        .route("/queue", get(queue))
        .route("/queue/{id}", delete(remove_queue))
        .route("/history", get(history))
        .route("/blocklist", get(blocklist))
        .route("/blocklist/{id}", delete(remove_blocklist))
        .route("/torrents", get(torrents).post(add_torrent))
        .route("/torrents/{hash}", delete(remove_torrent))
        .route("/torrents/{hash}/pause", post(pause))
        .route("/torrents/{hash}/resume", post(resume))
}

async fn queue(State(s): State<AppState>, _a: Admin) -> AppResult<Json<Vec<QueueItem>>> {
    // The queue should still render if the daemon is down.
    let torrents = match s.torrent().await.list(None).await {
        Ok(v) => v,
        Err(e) => {
            tracing::debug!("queue: torrent daemon unavailable: {e}");
            Vec::new()
        }
    };
    Ok(Json(queue_items(&s, &torrents).await?))
}

async fn queue_items(s: &AppState, torrents: &[TorrentInfo]) -> AppResult<Vec<QueueItem>> {
    let rows: Vec<DownloadRow> =
        sqlx::query_as("SELECT * FROM downloads WHERE status IN ('queued','downloading','importing','failed') ORDER BY id DESC").fetch_all(&s.db).await?;
    let by_hash: HashMap<&str, &TorrentInfo> = torrents.iter().map(|t| (t.info_hash.as_str(), t)).collect();
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let title = downloads::media_title(s, &r).await;
        let t = by_hash.get(r.info_hash.as_str()).copied();
        out.push(downloads::queue_item(r, t, title));
    }
    Ok(out)
}

/// Everything Blofish is busy with: searches, downloads, seeding and running tasks.
#[derive(Serialize)]
struct Activity {
    searches: Vec<SearchItem>,
    recent_searches: Vec<SearchItem>,
    downloads: Vec<QueueItem>,
    seeding: Vec<SeedItem>,
    tasks: Vec<crate::tasks::Task>,
    /// Why the torrent client couldn't be asked.
    torrent_error: Option<String>,
}

#[derive(Serialize)]
struct SeedItem {
    info_hash: String,
    name: String,
    /// What it was downloaded for, when Blofish grabbed it.
    media_title: Option<String>,
    movie_id: Option<i64>,
    series_id: Option<i64>,
    size: u64,
    uploaded: u64,
    ratio: f64,
    upload_rate: u64,
    peers: u32,
    /// Unix seconds.
    seeding_since: i64,
    /// Towards the nearest seeding limit (0..1), for torrents Blofish removes when done.
    goal_progress: Option<f64>,
    goal: Option<String>,
}

async fn activity(State(s): State<AppState>, _a: Admin) -> AppResult<Json<Activity>> {
    let (torrents, torrent_error) = match s.torrent().await.list(None).await {
        Ok(v) => (v, None),
        Err(e) => (Vec::new(), Some(e.to_string())),
    };
    let downloads = queue_items(&s, &torrents).await?;
    let settings = s.settings().await;
    let now = chrono::Utc::now().timestamp();
    let mut seeding = Vec::new();
    for t in torrents.iter().filter(|t| t.state == TorrentState::Seeding) {
        let dl: Option<DownloadRow> =
            sqlx::query_as("SELECT * FROM downloads WHERE info_hash = ? ORDER BY id DESC LIMIT 1").bind(&t.info_hash).fetch_optional(&s.db).await?;
        let since = t.completed_at.unwrap_or(t.added_at);
        // Only imported downloads are removed at a limit (see seeding.rs).
        let goal = dl.as_ref().filter(|d| d.status == "imported").and_then(|_| crate::seeding::progress(&settings, t.ratio, t.uploaded, now - since));
        let media_title = match &dl {
            Some(d) => Some(downloads::media_title(&s, d).await),
            None => None,
        };
        seeding.push(SeedItem {
            info_hash: t.info_hash.clone(),
            name: t.name.clone(),
            media_title,
            movie_id: dl.as_ref().and_then(|d| d.movie_id),
            series_id: dl.as_ref().and_then(|d| d.series_id),
            size: t.total_size,
            uploaded: t.uploaded,
            ratio: t.ratio,
            upload_rate: t.upload_rate,
            peers: t.peers,
            seeding_since: since,
            goal_progress: goal.as_ref().map(|g| g.0),
            goal: goal.map(|g| g.1),
        });
    }
    // Busiest first.
    seeding.sort_by(|a, b| b.upload_rate.cmp(&a.upload_rate).then(b.seeding_since.cmp(&a.seeding_since)));
    let (searches, recent_searches) = s.searches.snapshot();
    let tasks = s.tasks.list().into_iter().filter(|t| t.running).collect();
    Ok(Json(Activity { searches, recent_searches, downloads, seeding, tasks, torrent_error }))
}

#[derive(Deserialize)]
struct RemoveQ {
    blocklist: Option<bool>,
    delete_files: Option<bool>,
}

async fn remove_queue(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>, Query(q): Query<RemoveQ>) -> AppResult<StatusCode> {
    let row: DownloadRow = sqlx::query_as("SELECT * FROM downloads WHERE id = ?").bind(id).fetch_one(&s.db).await?;
    // Only touch the torrent if no other active download shares it (season packs are one torrent).
    let shared: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM downloads WHERE info_hash = ? AND id != ? AND status IN ('queued','downloading','importing')")
        .bind(&row.info_hash)
        .bind(id)
        .fetch_one(&s.db)
        .await?;
    if shared == 0 {
        match s.torrent().await.remove(&row.info_hash, q.delete_files.unwrap_or(false)).await {
            Ok(()) => {}
            Err(torrent_api::ClientError::Api { status: 404, .. }) => {}
            Err(e) => return Err(e.into()),
        }
    }
    sqlx::query("UPDATE downloads SET status = 'removed', updated_at = ? WHERE id = ?").bind(crate::db::now()).bind(id).execute(&s.db).await?;
    if q.blocklist.unwrap_or(false) {
        downloads::add_to_blocklist(&s, &row).await;
        downloads::retry_search(&s, &row);
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct HistoryQ {
    // Not `#[serde(flatten)] PageQuery`: flattening hands every query value over as a string,
    // so the numbers wouldn't parse.
    page: Option<i64>,
    page_size: Option<i64>,
    event: Option<String>,
}

#[derive(Serialize, sqlx::FromRow)]
struct HistoryItem {
    id: i64,
    event: String,
    media_type: Option<String>,
    movie_id: Option<i64>,
    series_id: Option<i64>,
    episode_id: Option<i64>,
    #[sqlx(default)]
    artist_id: Option<i64>,
    #[sqlx(default)]
    album_id: Option<i64>,
    title: String,
    message: String,
    created_at: String,
}

async fn history(State(s): State<AppState>, _a: Admin, Query(q): Query<HistoryQ>) -> AppResult<Json<Page<HistoryItem>>> {
    let (page, page_size) = PageQuery { page: q.page, page_size: q.page_size }.resolve();
    let event = q.event.filter(|e| !e.is_empty());
    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM history WHERE (?1 IS NULL OR event = ?1)").bind(&event).fetch_one(&s.db).await?;
    let items: Vec<HistoryItem> = sqlx::query_as("SELECT * FROM history WHERE (?1 IS NULL OR event = ?1) ORDER BY id DESC LIMIT ?2 OFFSET ?3")
        .bind(&event)
        .bind(page_size)
        .bind((page - 1) * page_size)
        .fetch_all(&s.db)
        .await?;
    Ok(Json(Page { items, total, page, page_size }))
}

#[derive(Serialize, sqlx::FromRow)]
struct BlockItem {
    id: i64,
    title: String,
    indexer: Option<String>,
    created_at: String,
}

async fn blocklist(State(s): State<AppState>, _a: Admin) -> AppResult<Json<Vec<BlockItem>>> {
    Ok(Json(sqlx::query_as("SELECT id, title, indexer, created_at FROM blocklist ORDER BY id DESC").fetch_all(&s.db).await?))
}

async fn remove_blocklist(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<StatusCode> {
    sqlx::query("DELETE FROM blocklist WHERE id = ?").bind(id).execute(&s.db).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ------------------------------------------------------------------ torrents

fn valid_hash(h: &str) -> AppResult<()> {
    if h.len() == 40 && h.chars().all(|c| c.is_ascii_hexdigit()) { Ok(()) } else { Err(bad("invalid info hash")) }
}

async fn torrents(State(s): State<AppState>, _a: Admin) -> AppResult<Json<Vec<TorrentInfo>>> {
    Ok(Json(s.torrent().await.list(None).await?))
}

#[derive(Deserialize)]
struct AddBody {
    magnet: Option<String>,
    url: Option<String>,
    category: Option<String>,
}

async fn add_torrent(State(s): State<AppState>, _a: Admin, Json(b): Json<AddBody>) -> AppResult<Json<TorrentInfo>> {
    let source = match (b.magnet.filter(|m| !m.trim().is_empty()), b.url.filter(|u| !u.trim().is_empty())) {
        (Some(m), _) if m.trim().starts_with("magnet:") => TorrentSource::Magnet { uri: m.trim().into() },
        (Some(_), _) => return Err(bad("magnet links start with magnet:")),
        (None, Some(u)) if u.starts_with("http://") || u.starts_with("https://") => TorrentSource::Url { url: u.trim().into() },
        (None, Some(u)) if u.trim().starts_with("magnet:") => TorrentSource::Magnet { uri: u.trim().into() },
        _ => return Err(bad("give a magnet link or an http(s) URL")),
    };
    let category = b.category.filter(|c| !c.trim().is_empty()).or(Some("manual".into()));
    Ok(Json(s.torrent().await.add(&AddTorrent { source, category, save_path: None, paused: false }).await?))
}

async fn pause(State(s): State<AppState>, _a: Admin, Path(h): Path<String>) -> AppResult<StatusCode> {
    valid_hash(&h)?;
    s.torrent().await.pause(&h).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn resume(State(s): State<AppState>, _a: Admin, Path(h): Path<String>) -> AppResult<StatusCode> {
    valid_hash(&h)?;
    s.torrent().await.resume(&h).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct DelQ {
    delete_files: Option<bool>,
}

async fn remove_torrent(State(s): State<AppState>, _a: Admin, Path(h): Path<String>, Query(q): Query<DelQ>) -> AppResult<StatusCode> {
    valid_hash(&h)?;
    match s.torrent().await.remove(&h, q.delete_files.unwrap_or(false)).await {
        Ok(()) => Ok(StatusCode::NO_CONTENT),
        Err(torrent_api::ClientError::Api { status: 404, .. }) => Err(AppError::NotFound),
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Uri;

    #[test]
    fn history_query_parses_numbers() {
        let uri: Uri = "/history?page=1&page_size=50&event=imported".parse().unwrap();
        let Query(q) = Query::<HistoryQ>::try_from_uri(&uri).unwrap();
        assert_eq!((q.page, q.page_size, q.event.as_deref()), (Some(1), Some(50), Some("imported")));
    }
}
