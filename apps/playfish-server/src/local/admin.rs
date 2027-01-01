// apps/playfish-server/src/local/admin.rs
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Admin API for Playfish's own library: its libraries and folders, scans, and TMDB.

//! Admin API for Playfish's own library: where the library comes from, its libraries (a name, a
//! kind and media folders), scanning them, TMDB's key and region, and the server's folders to
//! choose from (also during first setup, before anyone can sign in).

use super::{MediaLibrary, scan};
use crate::api::CurrentUser;
use crate::db;
use crate::error::{AppError, AppResult, bad};
use crate::state::AppState;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use axum_extra::extract::CookieJar;
use serde::{Deserialize, Serialize};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/admin/source", get(source))
        .route("/admin/source/tmdb", put(set_tmdb))
        .route("/admin/media-libraries", get(libraries).post(add_library))
        .route("/admin/media-libraries/{id}", put(edit_library).delete(remove_library))
        .route("/admin/scan", post(scan_now))
        .route("/folders", get(folders))
}

fn admin(u: &crate::api::User) -> AppResult<()> {
    if u.role == "admin" { Ok(()) } else { Err(AppError::Forbidden) }
}

#[derive(Serialize)]
struct Tmdb {
    /// A key entered in Playfish (not shown).
    key_set: bool,
    /// A key from PLAYFISH_TMDB_API_KEY, or built in: titles are matched without entering one.
    key_given: bool,
    region: String,
}

#[derive(Serialize)]
struct SourceInfo {
    /// "blofish" or "local" (None: not set up).
    kind: Option<&'static str>,
    blofish_url: Option<String>,
    /// The Blofish key's kind: "read" (plays the library) or "service" (also acts for people).
    /// None: Blofish couldn't say.
    blofish_key: Option<String>,
    /// Downloading is built in (Blofish runs inside Playfish): no address or key to manage.
    built_in: bool,
    tmdb: Tmdb,
    scanning: bool,
    last_scan: Option<scan::Last>,
}

async fn tmdb_info(s: &AppState) -> AppResult<Tmdb> {
    let key_set = db::setting(&s.db, "tmdb_api_key").await?.is_some_and(|k| !k.trim().is_empty());
    let region = db::setting(&s.db, "tmdb_region").await?.filter(|r| !r.trim().is_empty()).unwrap_or_else(|| "US".into());
    Ok(Tmdb { key_set, key_given: crate::env("TMDB_API_KEY").is_some() || super::has_built_in_key(), region })
}

async fn source(State(s): State<AppState>, CurrentUser(u): CurrentUser) -> AppResult<Json<SourceInfo>> {
    admin(&u)?;
    let src = s.source().await;
    let blofish = s.blofish().await;
    let blofish_key = match &blofish {
        Some(c) => c.key_info().await.map_err(|e| tracing::warn!("Blofish's key: {e:#}")).ok().map(|k| k.kind),
        None => None,
    };
    Ok(Json(SourceInfo {
        kind: src.as_ref().map(|x| x.kind()),
        blofish_url: blofish.map(|c| c.base().to_string()),
        blofish_key,
        built_in: s.downloads_built_in().await,
        tmdb: tmdb_info(&s).await?,
        scanning: scan::running(),
        last_scan: scan::last(),
    }))
}

#[derive(Deserialize)]
struct TmdbSettings {
    /// None: keep the one there is; "": none.
    api_key: Option<String>,
    region: String,
}

/// TMDB's key (checked with TMDB first) and the country whose age ratings titles get.
async fn set_tmdb(State(s): State<AppState>, CurrentUser(u): CurrentUser, Json(b): Json<TmdbSettings>) -> AppResult<Json<SourceInfo>> {
    admin(&u)?;
    let region = b.region.trim().to_ascii_uppercase();
    if region.len() != 2 || !region.chars().all(|c| c.is_ascii_alphabetic()) {
        return Err(bad("the region is a two-letter country code, like US or GB"));
    }
    if let Some(key) = &b.api_key {
        let key = key.trim();
        if !key.is_empty() {
            let http = reqwest::Client::builder().user_agent(crate::USER_AGENT).build().map_err(|e| AppError::Internal(e.into()))?;
            libfish_scan::tmdb::Tmdb::new(http, key).test().await.map_err(|e| bad(format!("TMDB didn't take that key ({e:#})")))?;
        }
        db::set_setting(&s.db, "tmdb_api_key", key).await?;
    }
    let old = db::setting(&s.db, "tmdb_region").await?;
    db::set_setting(&s.db, "tmdb_region", &region).await?;
    if b.api_key.is_some() || old.as_deref() != Some(region.as_str()) {
        // (Titles not found yet are looked up with the new key at the next scan.)
        sqlx::query("UPDATE media_movies SET tmdb_checked_at = NULL WHERE tmdb_id IS NULL").execute(&s.db).await?;
        sqlx::query("UPDATE media_series SET tmdb_checked_at = NULL WHERE tmdb_id IS NULL").execute(&s.db).await?;
        s.scan_now.notify_one();
    }
    source(State(s), CurrentUser(u)).await
}

async fn libraries(State(s): State<AppState>, CurrentUser(u): CurrentUser) -> AppResult<Json<Vec<MediaLibrary>>> {
    admin(&u)?;
    let local = s.local().await.ok_or_else(|| bad("Playfish finds and downloads titles: its libraries are under Download settings → Libraries"))?;
    Ok(Json(local.media_libraries().await?))
}

async fn save(s: &AppState, l: MediaLibrary) -> AppResult<Json<Vec<MediaLibrary>>> {
    let local = s.local().await.ok_or_else(|| bad("Playfish finds and downloads titles: its libraries are under Download settings → Libraries"))?;
    let l = super::check_library(&s.db, &l).await.map_err(bad)?;
    super::save_library(&s.db, &l).await?;
    s.scan_now.notify_one();
    s.wake.notify_one();
    Ok(Json(local.media_libraries().await?))
}

async fn add_library(State(s): State<AppState>, CurrentUser(u): CurrentUser, Json(mut b): Json<MediaLibrary>) -> AppResult<Json<Vec<MediaLibrary>>> {
    admin(&u)?;
    b.id = 0;
    save(&s, b).await
}

async fn edit_library(
    State(s): State<AppState>,
    CurrentUser(u): CurrentUser,
    Path(id): Path<i64>,
    Json(mut b): Json<MediaLibrary>,
) -> AppResult<Json<Vec<MediaLibrary>>> {
    admin(&u)?;
    let local = s.local().await.ok_or(AppError::NotFound)?;
    // (Its kind stays what it is.)
    let old = local.media_libraries().await?.into_iter().find(|l| l.id == id).ok_or(AppError::NotFound)?;
    b.id = id;
    b.kind = old.kind;
    save(&s, b).await
}

async fn remove_library(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path(id): Path<i64>) -> AppResult<Json<Vec<MediaLibrary>>> {
    admin(&u)?;
    let local = s.local().await.ok_or(AppError::NotFound)?;
    if !super::delete_library(&s.db, id).await? {
        return Err(AppError::NotFound);
    }
    s.wake.notify_one();
    Ok(Json(local.media_libraries().await?))
}

async fn scan_now(State(s): State<AppState>, CurrentUser(u): CurrentUser) -> AppResult<StatusCode> {
    admin(&u)?;
    s.local().await.ok_or_else(|| bad("Playfish finds and downloads titles: its libraries are scanned under Download settings → Libraries"))?;
    s.scan_now.notify_one();
    Ok(StatusCode::ACCEPTED)
}

#[derive(Deserialize)]
struct FolderQ {
    #[serde(default)]
    path: String,
}

#[derive(Serialize)]
struct Folders {
    path: String,
    parent: Option<String>,
    folders: Vec<String>,
}

/// The folders in a folder of the server (`/` when none is given), to choose media folders from.
/// For admins, and for whoever sets Playfish up the first time (no one can sign in yet).
async fn folders(State(s): State<AppState>, jar: CookieJar, Query(q): Query<FolderQ>) -> AppResult<Json<Folders>> {
    if crate::accounts::any(&s.db).await? {
        let u = crate::api::user_of(&s, &jar).await?.ok_or(AppError::Unauthorized)?;
        admin(&u)?;
    }
    let path = match q.path.trim() {
        "" => "/".to_string(),
        p if p.starts_with('/') => libfish_scan::disk::norm(p),
        _ => return Err(bad("give the whole path, from /")),
    };
    let path = if path.is_empty() { "/".to_string() } else { path };
    let entries = libfish_scan::disk::list_dir(&path).await.map_err(|e| bad(format!("{path}: {e:#}")))?;
    let parent = std::path::Path::new(&path).parent().map(|p| p.to_string_lossy().into_owned());
    Ok(Json(Folders { folders: entries.into_iter().filter(|e| e.is_dir).map(|e| e.name).collect(), parent, path }))
}
