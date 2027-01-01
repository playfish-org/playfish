// crates/blofish-server/src/api/music.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// API routes for music: MusicBrainz lookup, artists, albums and album searches.

//! Music: looking up artists on MusicBrainz, artists, albums and their searches.

use crate::auth::{Admin, CurrentUser};
use crate::error::{AppError, AppResult, bad};
use crate::indexers::Release;
use crate::library;
use crate::music::{self, AddArtist, AlbumDetail, AlbumMonitor, Artist, ArtistDetail};
use crate::search::{self, Source};
use crate::state::AppState;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/music/lookup", get(lookup))
        .route("/music/discover", get(discover))
        .route("/music/discover/{mbid}", get(discover_artist))
        .route("/music/trending", get(trending))
        .route("/music/progress", get(progress))
        .route("/artists", get(list).post(add))
        .route("/artists/{id}", get(detail).put(update).delete(remove))
        .route("/artists/{id}/refresh", post(refresh))
        .route("/artists/{id}/search", post(search_artist))
        .route("/artists/{id}/rename", get(rename_preview).post(rename))
        .route("/albums/monitor", put(monitor_albums))
        .route("/albums/{id}", get(album).put(update_album))
        .route("/albums/{id}/search", post(search_album))
        .route("/albums/{id}/releases", get(album_releases))
        .route("/albums/{id}/cover", get(album_cover))
}

#[derive(Deserialize)]
struct LookupQ {
    q: String,
}

#[derive(Serialize)]
struct LookupItem {
    mbid: String,
    name: String,
    disambiguation: String,
    artist_type: Option<String>,
    country: Option<String>,
    begin: Option<String>,
    end: Option<String>,
    score: i64,
    /// Set when the artist is in the library already.
    artist_id: Option<i64>,
}

async fn lookup(State(s): State<AppState>, _a: Admin, Query(q): Query<LookupQ>) -> AppResult<Json<Vec<LookupItem>>> {
    lookup_inner(&s, &q.q).await.map(Json)
}

async fn lookup_inner(s: &AppState, q: &str) -> AppResult<Vec<LookupItem>> {
    let hits = music::mb(s).search_artists(q).await.map_err(|e| AppError::Upstream(format!("{e:#}")))?;
    let known: Vec<(String, i64)> = sqlx::query_as("SELECT mbid, id FROM artists").fetch_all(&s.db).await?;
    Ok(hits
        .into_iter()
        .map(|h| LookupItem {
            artist_id: known.iter().find(|(m, _)| *m == h.id).map(|(_, id)| *id),
            begin: h.life_span.as_ref().and_then(|l| l.begin.clone()),
            end: h.life_span.as_ref().and_then(|l| l.end.clone()),
            mbid: h.id,
            name: h.name,
            disambiguation: h.disambiguation,
            artist_type: h.artist_type,
            country: h.country,
            score: h.score,
        })
        .collect())
}

/// Users: artists on MusicBrainz, with whether the library has them.
async fn discover(State(s): State<AppState>, _u: CurrentUser, Query(q): Query<LookupQ>) -> AppResult<Json<Vec<LookupItem>>> {
    lookup_inner(&s, &q.q).await.map(Json)
}

/// How far the music catalog and matching are.
async fn progress(State(s): State<AppState>, _a: Admin) -> AppResult<Json<crate::music_scan::Progress>> {
    Ok(Json(crate::music_scan::progress(&s).await?))
}

#[derive(Deserialize)]
struct TrendingQ {
    /// "popular" (most played) or "new" (new releases).
    #[serde(default)]
    list: Option<String>,
    /// popular: week, month, year or all_time.
    #[serde(default)]
    range: Option<String>,
    /// new: how many days back.
    #[serde(default)]
    days: Option<u32>,
}

/// Users: popular and new albums from ListenBrainz, with their state here.
async fn trending(State(s): State<AppState>, _u: CurrentUser, Query(q): Query<TrendingQ>) -> AppResult<Json<Vec<crate::listenbrainz::TrendingAlbum>>> {
    let up = |e: anyhow::Error| AppError::Upstream(format!("{e:#}"));
    let mut list = match q.list.as_deref() {
        Some("new") => crate::listenbrainz::new_releases(&s.http, q.days.unwrap_or(14)).await.map_err(up)?,
        _ => crate::listenbrainz::popular(&s.http, q.range.as_deref().unwrap_or("week")).await.map_err(up)?,
    };
    crate::music_requests::mark_albums(&s, &mut list).await?;
    Ok(Json(list))
}

/// Users: an artist and its albums, with what the library has and what's been asked for.
async fn discover_artist(State(s): State<AppState>, _u: CurrentUser, Path(mbid): Path<String>) -> AppResult<Json<crate::music_requests::ArtistInfo>> {
    Ok(Json(crate::music_requests::artist_info(&s, &mbid.to_lowercase()).await?))
}

async fn list(State(s): State<AppState>, _a: Admin) -> AppResult<Json<Vec<Artist>>> {
    let rows: Vec<music::ArtistRow> =
        sqlx::query_as("SELECT * FROM artists ORDER BY CASE WHEN sort_name = '' THEN name ELSE sort_name END COLLATE NOCASE").fetch_all(&s.db).await?;
    let albums: Vec<music::AlbumRow> = sqlx::query_as("SELECT * FROM albums").fetch_all(&s.db).await?;
    let files = music::album_files(&s.db, None).await?;
    Ok(Json(rows.into_iter().map(|r| music::artist_api(r, &albums, &files)).collect()))
}

async fn detail(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<Json<ArtistDetail>> {
    Ok(Json(music::artist_detail(&s.db, id).await?))
}

#[derive(Deserialize)]
struct NewArtist {
    mbid: String,
    quality_profile_id: i64,
    root_folder_id: i64,
    #[serde(default = "yes")]
    monitored: bool,
    #[serde(default)]
    monitor: AlbumMonitor,
    #[serde(default)]
    search_now: bool,
}
fn yes() -> bool {
    true
}

async fn add(State(s): State<AppState>, _a: Admin, Json(b): Json<NewArtist>) -> AppResult<Json<Artist>> {
    let row = music::add_artist(
        &s,
        &AddArtist {
            mbid: b.mbid.trim().to_lowercase(),
            quality_profile_id: b.quality_profile_id,
            root_folder_id: b.root_folder_id,
            monitored: b.monitored,
            monitor: b.monitor,
            path: None,
            source: "user",
            monitor_new: "all",
        },
    )
    .await?;
    let id = row.id;
    // Track lists first (one MusicBrainz request per album), then the search.
    let st = s.clone();
    let search_now = b.search_now;
    tokio::spawn(async move {
        music::fetch_tracks_later(&st, id);
        if search_now && let Err(e) = search::search_artist(&st, id, Source::Auto).await {
            tracing::warn!("search after add: {e}");
        }
    });
    Ok(Json(music::artist(&s.db, id).await?))
}

#[derive(Deserialize)]
struct ArtistUpdate {
    monitored: Option<bool>,
    quality_profile_id: Option<i64>,
    /// "all" (monitor new studio albums) or "none".
    monitor_new: Option<String>,
}

async fn update(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>, Json(b): Json<ArtistUpdate>) -> AppResult<Json<Artist>> {
    music::artist_row(&s.db, id).await?;
    sqlx::query("UPDATE artists SET source = 'user' WHERE id = ? AND source = 'scan'").bind(id).execute(&s.db).await?;
    if let Some(m) = b.monitored {
        sqlx::query("UPDATE artists SET monitored = ? WHERE id = ?").bind(m).bind(id).execute(&s.db).await?;
    }
    if let Some(p) = b.quality_profile_id {
        let profile = library::profile(&s.db, p).await.map_err(|_| bad("unknown quality profile"))?;
        if profile.kind != "audio" {
            return Err(bad(format!("{} is a video profile: pick a music profile", profile.name)));
        }
        sqlx::query("UPDATE artists SET quality_profile_id = ? WHERE id = ?").bind(p).bind(id).execute(&s.db).await?;
    }
    if let Some(m) = b.monitor_new {
        if m != "all" && m != "none" {
            return Err(bad("monitor_new must be all or none"));
        }
        sqlx::query("UPDATE artists SET monitor_new = ? WHERE id = ?").bind(m).bind(id).execute(&s.db).await?;
    }
    Ok(Json(music::artist(&s.db, id).await?))
}

#[derive(Deserialize)]
struct DeleteQ {
    delete_files: Option<bool>,
}

async fn remove(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>, Query(q): Query<DeleteQ>) -> AppResult<StatusCode> {
    music::delete_artist(&s, id, q.delete_files.unwrap_or(false)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn refresh(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<Json<ArtistDetail>> {
    let a = music::artist_row(&s.db, id).await?;
    if crate::music_scan::is_local(&a.mbid) {
        // Not linked with MusicBrainz yet: look it up again now.
        sqlx::query("UPDATE artists SET refreshed_at = NULL WHERE id = ?").bind(id).execute(&s.db).await?;
        s.tasks.trigger("music_match");
        return Ok(Json(music::artist_detail(&s.db, id).await?));
    }
    music::refresh_artist(&s, id).await?;
    music::fetch_tracks_later(&s, id);
    Ok(Json(music::artist_detail(&s.db, id).await?))
}

#[derive(Serialize)]
struct SearchResult<T> {
    grabbed: T,
    message: String,
}

async fn rename_preview(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<Json<crate::rename::Plan>> {
    let a = music::artist_row(&s.db, id).await?;
    Ok(Json(crate::rename::plan_artist(&s, &a).await?))
}

async fn rename(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<Json<crate::rename::Outcome>> {
    let a = music::artist_row(&s.db, id).await?;
    let plan = crate::rename::plan_artist(&s, &a).await?;
    Ok(Json(crate::rename::apply_all(&s, &[plan]).await))
}

async fn search_artist(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<Json<SearchResult<usize>>> {
    let (grabbed, message) = search::search_artist(&s, id, Source::Manual).await?;
    Ok(Json(SearchResult { grabbed, message }))
}

/// One album with its tracks (fetched from MusicBrainz the first time it's opened).
async fn album(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<Json<AlbumDetail>> {
    if let Err(e) = music::ensure_tracks(&s, id).await {
        match e {
            AppError::NotFound => return Err(e),
            // The album still shows without its tracks; the nightly refresh tries again.
            e => tracing::warn!(album = id, "track list: {e}"),
        }
    }
    Ok(Json(music::album_detail(&s.db, id).await?))
}

#[derive(Deserialize)]
struct Monitored {
    monitored: bool,
}

async fn update_album(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>, Json(b): Json<Monitored>) -> AppResult<Json<AlbumDetail>> {
    music::album_row(&s.db, id).await?;
    sqlx::query("UPDATE albums SET monitored = ? WHERE id = ?").bind(b.monitored).bind(id).execute(&s.db).await?;
    if b.monitored {
        let _ = music::ensure_tracks(&s, id).await;
    }
    Ok(Json(music::album_detail(&s.db, id).await?))
}

#[derive(Deserialize)]
struct MonitorMany {
    album_ids: Vec<i64>,
    monitored: bool,
}

/// Monitor or unmonitor several albums at once (an artist's EPs, say).
async fn monitor_albums(State(s): State<AppState>, _a: Admin, Json(b): Json<MonitorMany>) -> AppResult<StatusCode> {
    let mut artists = Vec::new();
    for id in &b.album_ids {
        sqlx::query("UPDATE albums SET monitored = ? WHERE id = ?").bind(b.monitored).bind(id).execute(&s.db).await?;
        if let Ok(a) = music::album_row(&s.db, *id).await
            && !artists.contains(&a.artist_id)
        {
            artists.push(a.artist_id);
        }
    }
    if b.monitored {
        for a in artists {
            music::fetch_tracks_later(&s, a);
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn search_album(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<Json<SearchResult<Option<Release>>>> {
    let (grabbed, message) = search::search_album(&s, id, Source::Manual).await?;
    Ok(Json(SearchResult { grabbed, message }))
}

/// The cover picture in an album's folder (cover/folder/front .jpg/.png, else the first image),
/// for albums found on disk that MusicBrainz has no cover for.
async fn album_cover(
    State(s): State<AppState>,
    _u: CurrentUser,
    Path(id): Path<i64>,
    Query(q): Query<crate::images::WidthQ>,
) -> AppResult<axum::response::Response> {
    let file: Option<String> =
        sqlx::query_scalar("SELECT file_path FROM tracks WHERE album_id = ? AND file_path IS NOT NULL LIMIT 1").bind(id).fetch_optional(&s.db).await?.flatten();
    let dir = file.as_deref().and_then(|f| std::path::Path::new(f).parent()).ok_or(AppError::NotFound)?.to_path_buf();
    let w = s.settings().await.caches_images("music").then_some(q.w);
    crate::images::folder_cover_response(dir, w).await
}

async fn album_releases(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<Json<Vec<Release>>> {
    Ok(Json(search::album_releases(&s, id, Source::Manual).await?.2))
}
