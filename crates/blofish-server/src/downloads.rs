// crates/blofish-server/src/downloads.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Tracks grabbed torrents, imports finished downloads and handles failures.

//! Track grabbed downloads in the torrent daemon, import them when finished, and handle failures.

use crate::db;
use crate::history;
use crate::import;
use crate::search::{self, Source, TvScope};
use crate::state::AppState;
use serde::Serialize;
use std::collections::HashMap;
use torrent_api::{TorrentInfo, TorrentState};

#[derive(Debug, Clone, sqlx::FromRow)]
#[allow(dead_code)] // full DB row
pub struct DownloadRow {
    pub id: i64,
    pub info_hash: String,
    pub title: String,
    pub guid: Option<String>,
    pub indexer: Option<String>,
    pub media_type: String,
    pub movie_id: Option<i64>,
    pub series_id: Option<i64>,
    pub episode_ids: String,
    pub quality: String,
    pub size: i64,
    pub status: String,
    pub error: Option<String>,
    pub added_at: String,
    pub updated_at: String,
    #[sqlx(default)]
    pub artist_id: Option<i64>,
    #[sqlx(default)]
    pub album_ids: String,
    #[sqlx(default)]
    pub author_id: Option<i64>,
    #[sqlx(default)]
    pub book_id: Option<i64>,
}

impl DownloadRow {
    pub fn episode_ids(&self) -> Vec<i64> {
        serde_json::from_str(&self.episode_ids).unwrap_or_default()
    }
    pub fn album_ids(&self) -> Vec<i64> {
        serde_json::from_str(&self.album_ids).unwrap_or_default()
    }
}

async fn set_status(state: &AppState, id: i64, status: &str, error: Option<&str>) {
    let r = sqlx::query("UPDATE downloads SET status = ?, error = ?, updated_at = ? WHERE id = ?")
        .bind(status)
        .bind(error)
        .bind(db::now())
        .bind(id)
        .execute(&state.db)
        .await;
    if let Err(e) = r {
        tracing::error!("update download {id}: {e}");
    }
}

/// One pass of the download monitor. Returns a short summary for the task list.
pub async fn process(state: &AppState) -> anyhow::Result<String> {
    let rows: Vec<DownloadRow> =
        sqlx::query_as("SELECT * FROM downloads WHERE status IN ('queued', 'downloading', 'importing') ORDER BY id").fetch_all(&state.db).await?;
    if rows.is_empty() {
        return Ok("nothing in queue".into());
    }
    let torrents: HashMap<String, TorrentInfo> = state.torrent().await.list(None).await?.into_iter().map(|t| (t.info_hash.clone(), t)).collect();
    let (mut imported, mut failed) = (0, 0);
    for dl in rows {
        let Some(t) = torrents.get(&dl.info_hash) else {
            set_status(state, dl.id, "removed", Some("removed from the torrent client")).await;
            continue;
        };
        if t.state == TorrentState::Error {
            let msg = t.error.clone().unwrap_or_else(|| "torrent error".into());
            fail(state, &dl, &msg, true).await;
            failed += 1;
            continue;
        }
        if !t.is_finished() {
            if dl.status != "downloading" {
                set_status(state, dl.id, "downloading", None).await;
            }
            continue;
        }
        // Finished: import. Lock so a grab or a concurrent pass can't interleave.
        let _guard = state.import_lock.lock().await;
        set_status(state, dl.id, "importing", None).await;
        match import::import(state, &dl, t).await {
            Ok(msg) => {
                tracing::info!(download = %dl.title, "{msg}");
                set_status(state, dl.id, "imported", None).await;
                imported += 1;
            }
            Err(e) => {
                tracing::warn!(download = %dl.title, "import failed: {e:#}");
                drop(_guard);
                fail(state, &dl, &format!("import failed: {e:#}"), false).await;
                failed += 1;
            }
        }
    }
    Ok(format!("imported {imported}, failed {failed}"))
}

async fn label(state: &AppState, dl: &DownloadRow) -> String {
    if let Some(id) = dl.movie_id
        && let Ok(m) = crate::library::movie_row(&state.db, id).await
    {
        return m.display();
    }
    if let Some(id) = dl.series_id
        && let Ok(s) = crate::library::series_row(&state.db, id).await
    {
        return s.title;
    }
    if let Some(id) = dl.artist_id
        && let Ok(a) = crate::music::artist_row(&state.db, id).await
    {
        return a.name;
    }
    if let Some(id) = dl.author_id
        && let Ok(a) = crate::books::author_row(&state.db, id).await
    {
        return a.name;
    }
    dl.title.clone()
}

/// Mark failed; optionally blocklist the release and look for another one.
pub async fn fail(state: &AppState, dl: &DownloadRow, msg: &str, blocklist_and_retry: bool) {
    set_status(state, dl.id, "failed", Some(msg)).await;
    history::add_music(
        &state.db,
        history::Entry {
            event: "download_failed",
            media_type: Some(&dl.media_type),
            movie_id: dl.movie_id,
            series_id: dl.series_id,
            episode_id: None,
            title: label(state, dl).await,
            message: format!("{}: {msg}", dl.title),
        },
        dl.artist_id,
        dl.album_ids().first().copied(),
    )
    .await;
    if blocklist_and_retry {
        add_to_blocklist(state, dl).await;
        retry_search(state, dl);
    }
}

pub async fn add_to_blocklist(state: &AppState, dl: &DownloadRow) {
    let r = sqlx::query("INSERT INTO blocklist (title, guid, info_hash, indexer, created_at) VALUES (?,?,?,?,?)")
        .bind(&dl.title)
        .bind(&dl.guid)
        .bind(&dl.info_hash)
        .bind(&dl.indexer)
        .bind(db::now())
        .execute(&state.db)
        .await;
    if let Err(e) = r {
        tracing::error!("blocklist insert: {e}");
    }
}

/// Search again for whatever this download was for (in the background).
pub fn retry_search(state: &AppState, dl: &DownloadRow) {
    let state = state.clone();
    let dl = dl.clone();
    tokio::spawn(async move {
        let res = if let Some(id) = dl.movie_id {
            search::search_movie(&state, id, Source::Auto).await.map(|(_, m)| m)
        } else if let Some(series_id) = dl.series_id {
            let eps = dl.episode_ids();
            let season = crate::parser::parse(&dl.title).season.map(|s| s as i64);
            let scope = if eps.len() == 1 { TvScope { season: None, episode_id: Some(eps[0]) } } else { TvScope { season, episode_id: None } };
            search::search_series(&state, series_id, scope, Source::Auto).await.map(|(_, m)| m)
        } else if let Some(album_id) = dl.album_ids().first().copied() {
            search::search_album(&state, album_id, Source::Auto).await.map(|(_, m)| m)
        } else if let Some(book_id) = dl.book_id {
            search::search_book(&state, book_id, Source::Auto).await.map(|(_, m)| m)
        } else {
            return;
        };
        match res {
            Ok(m) => tracing::info!(release = %dl.title, "re-search after failure: {m}"),
            Err(e) => tracing::warn!(release = %dl.title, "re-search after failure failed: {e}"),
        }
    });
}

// ------------------------------------------------------------------ queue view

#[derive(Debug, Serialize)]
pub struct QueueItem {
    pub id: i64,
    pub info_hash: String,
    pub title: String,
    pub media_type: String,
    pub movie_id: Option<i64>,
    pub series_id: Option<i64>,
    pub episode_ids: Vec<i64>,
    pub artist_id: Option<i64>,
    pub album_ids: Vec<i64>,
    pub author_id: Option<i64>,
    pub book_id: Option<i64>,
    pub media_title: String,
    pub quality: crate::quality::Quality,
    pub size: i64,
    pub indexer: Option<String>,
    pub status: String,
    pub progress: f64,
    pub download_rate: u64,
    pub eta: Option<u64>,
    pub torrent_state: Option<String>,
    pub error: Option<String>,
    pub added_at: String,
}

pub async fn media_title(state: &AppState, dl: &DownloadRow) -> String {
    let base = label(state, dl).await;
    if dl.artist_id.is_some()
        && let Some(id) = dl.album_ids().first()
        && let Ok(a) = crate::music::album_row(&state.db, *id).await
    {
        return format!("{base} - {}", a.display());
    }
    if dl.author_id.is_some()
        && let Some(id) = dl.book_id
        && let Ok(b) = crate::books::book_row(&state.db, id).await
    {
        return format!("{base} - {}", b.title);
    }
    let eps = dl.episode_ids();
    if dl.series_id.is_some() && !eps.is_empty() {
        let mut rows = Vec::new();
        for id in &eps {
            if let Ok(e) = crate::library::episode_row(&state.db, *id).await {
                rows.push(e);
            }
        }
        rows.sort_by_key(|e| (e.season, e.episode));
        if rows.len() == 1 {
            return format!("{base} {}", rows[0].code());
        }
        if let (Some(f), Some(l)) = (rows.first(), rows.last()) {
            return if f.season == l.season && rows.len() > 2 {
                format!("{base} Season {}", f.season)
            } else {
                format!("{base} {}-E{:02}", f.code(), l.episode)
            };
        }
    }
    base
}

pub fn queue_item(dl: DownloadRow, t: Option<&TorrentInfo>, media_title: String) -> QueueItem {
    let state_name = t.map(|t| serde_json::to_value(t.state).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default());
    QueueItem {
        episode_ids: dl.episode_ids(),
        album_ids: dl.album_ids(),
        artist_id: dl.artist_id,
        author_id: dl.author_id,
        book_id: dl.book_id,
        id: dl.id,
        info_hash: dl.info_hash,
        title: dl.title,
        media_type: dl.media_type,
        movie_id: dl.movie_id,
        series_id: dl.series_id,
        media_title,
        quality: crate::quality::by_id(&dl.quality),
        size: dl.size,
        indexer: dl.indexer,
        progress: t.map(|t| t.progress).unwrap_or(if dl.status == "imported" { 1.0 } else { 0.0 }),
        download_rate: t.map(|t| t.download_rate).unwrap_or(0),
        eta: t.and_then(|t| t.eta),
        torrent_state: state_name,
        status: dl.status,
        error: dl.error,
        added_at: dl.added_at,
    }
}
