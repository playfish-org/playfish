// crates/blofish-server/src/requests.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Media requests: users ask, admins approve, approval adds and searches.

//! Media requests (Seerr-style): users ask, admins approve, approval adds to the library and searches.

use crate::auth::User;
use crate::db;
use crate::error::{AppError, AppResult, bad};
use crate::history;
use crate::library::{self, AddOptions, AddSeriesOptions, MonitorMode};
use crate::search::{self, Source, TvScope};
use crate::state::AppState;
use crate::tmdb;
use serde::Serialize;

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct RequestRow {
    pub id: i64,
    pub user_id: i64,
    pub media_type: String,
    pub tmdb_id: i64,
    pub title: String,
    pub year: Option<i64>,
    pub poster_url: Option<String>,
    pub seasons: Option<String>,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
    /// Where it goes when approved (NULL: routed by library rules).
    #[sqlx(default)]
    pub library_id: Option<i64>,
    /// Music: the artist's MusicBrainz id, and the albums asked for (NULL: its studio albums).
    #[sqlx(default)]
    pub mbid: Option<String>,
    #[sqlx(default)]
    pub albums: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RequestUser {
    pub id: i64,
    pub username: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Request {
    pub id: i64,
    pub user: RequestUser,
    pub media_type: String,
    pub tmdb_id: i64,
    pub title: String,
    pub year: Option<i64>,
    pub poster_url: Option<String>,
    pub seasons: Option<Vec<i64>>,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
    pub library_id: Option<i64>,
    /// Music only.
    pub mbid: Option<String>,
    pub albums: Option<Vec<crate::music_requests::RequestedAlbum>>,
}

pub async fn to_api(state: &AppState, r: RequestRow) -> AppResult<Request> {
    let username: String =
        sqlx::query_scalar("SELECT username FROM users WHERE id = ?").bind(r.user_id).fetch_optional(&state.db).await?.unwrap_or_else(|| "(deleted)".into());
    Ok(Request {
        user: RequestUser { id: r.user_id, username },
        seasons: r.seasons.as_deref().and_then(|s| serde_json::from_str(s).ok()),
        id: r.id,
        media_type: r.media_type,
        tmdb_id: r.tmdb_id,
        title: r.title,
        year: r.year,
        poster_url: r.poster_url,
        status: r.status,
        created_at: r.created_at,
        updated_at: r.updated_at,
        library_id: r.library_id,
        albums: r.albums.as_deref().and_then(|a| serde_json::from_str(a).ok()),
        mbid: r.mbid,
    })
}

pub async fn row(state: &AppState, id: i64) -> AppResult<RequestRow> {
    Ok(sqlx::query_as("SELECT * FROM requests WHERE id = ?").bind(id).fetch_one(&state.db).await?)
}

pub async fn create(
    state: &AppState,
    user: &User,
    media_type: &str,
    tmdb_id: i64,
    seasons: Option<Vec<i64>>,
    library_id: Option<i64>,
) -> AppResult<RequestRow> {
    if media_type != "movie" && media_type != "tv" {
        return Err(bad("media_type must be movie or tv"));
    }
    if let Some(id) = library_id {
        let lib = crate::libraries::get(&state.db, id).await.map_err(|_| bad("no such library"))?;
        if lib.kind != media_type {
            return Err(bad(format!("{} is not a {} library", lib.name, if media_type == "tv" { "series" } else { "movie" })));
        }
    }
    let open: Vec<RequestRow> = sqlx::query_as("SELECT * FROM requests WHERE media_type = ? AND tmdb_id = ? AND status IN ('pending','approved','available')")
        .bind(media_type)
        .bind(tmdb_id)
        .fetch_all(&state.db)
        .await?;
    if media_type == "movie" && !open.is_empty() {
        return Err(AppError::Conflict("this movie has already been requested".into()));
    }
    if media_type == "tv" {
        let wanted: Vec<i64> = seasons.clone().unwrap_or_default();
        let covered = |r: &RequestRow| -> bool {
            match r.seasons.as_deref().and_then(|s| serde_json::from_str::<Vec<i64>>(s).ok()) {
                None => true,
                Some(have) => !wanted.is_empty() && wanted.iter().all(|s| have.contains(s)),
            }
        };
        // An "available" request no longer blocks: it covered the seasons that existed then, and
        // the files check below decides whether the wanted seasons are already here.
        if open.iter().filter(|r| r.status != "available").any(covered) {
            return Err(AppError::Conflict("these seasons have already been requested".into()));
        }
    }
    let wanted = seasons.as_deref().filter(|s| !s.is_empty());
    if in_library(state, media_type, tmdb_id, wanted).await? {
        return Err(AppError::Conflict(if media_type == "movie" {
            "this movie is already in the library".into()
        } else {
            "every aired episode of these seasons is already in the library".into()
        }));
    }
    if media_type == "movie"
        && sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM movies WHERE tmdb_id = ? AND monitored = 1").bind(tmdb_id).fetch_one(&state.db).await? > 0
    {
        return Err(AppError::Conflict("this movie is already in the library and being searched for".into()));
    }
    let tmdb = state.tmdb().await;
    let (title, year, poster) = if media_type == "movie" {
        let d = tmdb.movie(tmdb_id).await.map_err(|e| AppError::Upstream(e.to_string()))?;
        (d.title, tmdb::year_of(&d.release_date), tmdb::poster(&d.poster_path))
    } else {
        let d = tmdb.tv(tmdb_id).await.map_err(|e| AppError::Upstream(e.to_string()))?;
        (d.name, tmdb::year_of(&d.first_air_date), tmdb::poster(&d.poster_path))
    };
    let now = db::now();
    let id = sqlx::query(
        "INSERT INTO requests (user_id, media_type, tmdb_id, title, year, poster_url, seasons, status, created_at, updated_at, library_id)
         VALUES (?,?,?,?,?,?,?,'pending',?,?,?)",
    )
    .bind(user.id)
    .bind(media_type)
    .bind(tmdb_id)
    .bind(&title)
    .bind(year)
    .bind(&poster)
    .bind(seasons.as_ref().filter(|s| !s.is_empty()).map(|s| serde_json::to_string(s).unwrap()))
    .bind(&now)
    .bind(&now)
    .bind(library_id)
    .execute(&state.db)
    .await?
    .last_insert_rowid();
    history::add(
        &state.db,
        history::Entry {
            event: "requested",
            media_type: Some(media_type),
            movie_id: None,
            series_id: None,
            episode_id: None,
            title: title.clone(),
            message: format!("requested by {}", user.username),
        },
    )
    .await;
    let auto: bool = sqlx::query_scalar("SELECT auto_approve FROM users WHERE id = ?").bind(user.id).fetch_optional(&state.db).await?.unwrap_or(false);
    if auto || (user.is_admin() && state.settings().await.auto_approve_admin_requests) {
        return approve(state, id, None, None, None).await;
    }
    row(state, id).await
}

/// The first video profile.
async fn default_profile(state: &AppState) -> AppResult<i64> {
    library::profiles(&state.db).await?.into_iter().find(|p| p.kind == "video").map(|p| p.id).ok_or_else(|| bad("create a quality profile first"))
}

/// The root folder and quality profile an approved request's title is added with: what the
/// approver chose, else the request's library, else the library its rules route it to; the
/// library's profile, else the first profile.
async fn destination(state: &AppState, kind: &str, r: &RequestRow, profile: Option<i64>, root: Option<i64>, library: Option<i64>) -> AppResult<(i64, i64)> {
    let (root, lib_profile) = match root {
        Some(root) => (root, crate::libraries::of_root(&state.db, root).await?.and_then(|l| l.quality_profile_id)),
        None => crate::libraries::destination(state, kind, r.tmdb_id, library.or(r.library_id)).await?,
    };
    let profile = match profile.or(lib_profile) {
        Some(p) => p,
        None => default_profile(state).await?,
    };
    Ok((root, profile))
}

pub async fn approve(state: &AppState, id: i64, profile: Option<i64>, root: Option<i64>, library: Option<i64>) -> AppResult<RequestRow> {
    let r = row(state, id).await?;
    if r.status != "pending" && r.status != "declined" {
        return Err(bad(format!("request is already {}", r.status)));
    }
    if r.media_type == "music" {
        crate::music_requests::approve(state, &r, profile, root, library).await?;
        sqlx::query("UPDATE requests SET status = 'approved', updated_at = ? WHERE id = ?").bind(db::now()).bind(id).execute(&state.db).await?;
        history::add(&state.db, history::Entry { event: "approved", media_type: Some("music"), title: r.title.clone(), ..Default::default() }).await;
        if let Some(m) = &r.mbid {
            crate::music_requests::refresh_availability(state, m).await;
        }
        return row(state, id).await;
    }
    let seasons: Option<Vec<i64>> = r.seasons.as_deref().and_then(|s| serde_json::from_str(s).ok());
    if r.media_type == "movie" {
        let existing: Option<i64> = sqlx::query_scalar("SELECT id FROM movies WHERE tmdb_id = ?").bind(r.tmdb_id).fetch_optional(&state.db).await?;
        let movie_id = match existing {
            Some(mid) => {
                sqlx::query("UPDATE movies SET monitored = 1 WHERE id = ?").bind(mid).execute(&state.db).await?;
                mid
            }
            None => {
                let (root_folder_id, profile) = destination(state, "movie", &r, profile, root, library).await?;
                let opts = AddOptions { tmdb_id: r.tmdb_id, quality_profile_id: profile, root_folder_id, monitored: true, path: None };
                library::add_movie(state, &opts).await?.id
            }
        };
        library::set_source(&state.db, "movie", movie_id, "request").await?;
        let st = state.clone();
        let have = in_library(state, "movie", r.tmdb_id, None).await?;
        tokio::spawn(async move {
            if have {
                return;
            }
            if let Err(e) = search::search_movie(&st, movie_id, Source::Auto).await {
                tracing::warn!("search after approval: {e}");
            }
        });
    } else {
        let existing: Option<i64> = sqlx::query_scalar("SELECT id FROM series WHERE tmdb_id = ?").bind(r.tmdb_id).fetch_optional(&state.db).await?;
        let series_id = match existing {
            Some(sid) => {
                sqlx::query("UPDATE series SET monitored = 1 WHERE id = ?").bind(sid).execute(&state.db).await?;
                let q = match &seasons {
                    Some(list) => {
                        let placeholders = list.iter().map(|_| "?").collect::<Vec<_>>().join(",");
                        format!("UPDATE episodes SET monitored = 1 WHERE series_id = ? AND season IN ({placeholders})")
                    }
                    None => "UPDATE episodes SET monitored = 1 WHERE series_id = ? AND season > 0".to_string(),
                };
                let mut qq = sqlx::query(&q).bind(sid);
                for s in seasons.iter().flatten() {
                    qq = qq.bind(s);
                }
                qq.execute(&state.db).await?;
                sid
            }
            None => {
                let (root_folder_id, profile) = destination(state, "tv", &r, profile, root, library).await?;
                let opts = AddSeriesOptions {
                    base: AddOptions { tmdb_id: r.tmdb_id, quality_profile_id: profile, root_folder_id, monitored: true, path: None },
                    monitor: if seasons.is_some() { MonitorMode::Seasons } else { MonitorMode::All },
                    seasons: seasons.clone().unwrap_or_default(),
                };
                library::add_series(state, &opts).await?.id
            }
        };
        library::set_source(&state.db, "tv", series_id, "request").await?;
        let st = state.clone();
        let have = in_library(state, "tv", r.tmdb_id, seasons.as_deref()).await?;
        tokio::spawn(async move {
            if have {
                return;
            }
            if let Err(e) = search::search_series(&st, series_id, TvScope { season: None, episode_id: None }, Source::Auto).await {
                tracing::warn!("search after approval: {e}");
            }
        });
    }
    sqlx::query("UPDATE requests SET status = 'approved', updated_at = ? WHERE id = ?").bind(db::now()).bind(id).execute(&state.db).await?;
    history::add(
        &state.db,
        history::Entry {
            event: "approved",
            media_type: Some(&r.media_type),
            movie_id: None,
            series_id: None,
            episode_id: None,
            title: r.title.clone(),
            message: String::new(),
        },
    )
    .await;
    refresh_availability(state, &r.media_type, r.tmdb_id).await;
    row(state, id).await
}

pub async fn decline(state: &AppState, id: i64) -> AppResult<RequestRow> {
    let r = row(state, id).await?;
    if r.status != "pending" {
        return Err(bad(format!("request is already {}", r.status)));
    }
    sqlx::query("UPDATE requests SET status = 'declined', updated_at = ? WHERE id = ?").bind(db::now()).bind(id).execute(&state.db).await?;
    history::add(
        &state.db,
        history::Entry {
            event: "declined",
            media_type: Some(&r.media_type),
            movie_id: None,
            series_id: None,
            episode_id: None,
            title: r.title,
            message: String::new(),
        },
    )
    .await;
    row(state, id).await
}

/// Does the library already have the files: the movie, or every aired episode of these
/// seasons (all seasons when None)?
pub async fn in_library(state: &AppState, media_type: &str, tmdb_id: i64, seasons: Option<&[i64]>) -> AppResult<bool> {
    if media_type == "movie" {
        return Ok(sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM movies WHERE tmdb_id = ? AND file_path IS NOT NULL")
            .bind(tmdb_id)
            .fetch_one(&state.db)
            .await?
            > 0);
    }
    let Some(sid) = sqlx::query_scalar::<_, i64>("SELECT id FROM series WHERE tmdb_id = ?").bind(tmdb_id).fetch_optional(&state.db).await? else {
        return Ok(false);
    };
    let eps: Vec<_> =
        library::episodes(&state.db, sid).await?.into_iter().filter(|e| e.season > 0 && e.aired() && seasons.is_none_or(|s| s.contains(&e.season))).collect();
    Ok(!eps.is_empty() && eps.iter().all(|e| e.file_path.is_some()))
}

/// Mark approved requests "available" once the library has the files.
pub async fn refresh_availability(state: &AppState, media_type: &str, tmdb_id: impl Into<Option<i64>>) {
    // (A movie that isn't on TMDB was never requested.)
    let Some(tmdb_id) = tmdb_id.into() else { return };
    if let Err(e) = refresh_inner(state, media_type, tmdb_id).await {
        tracing::warn!("request availability: {e}");
    }
}

async fn refresh_inner(state: &AppState, media_type: &str, tmdb_id: i64) -> AppResult<()> {
    let reqs: Vec<RequestRow> = sqlx::query_as("SELECT * FROM requests WHERE media_type = ? AND tmdb_id = ? AND status = 'approved'")
        .bind(media_type)
        .bind(tmdb_id)
        .fetch_all(&state.db)
        .await?;
    for r in reqs {
        let seasons: Option<Vec<i64>> = r.seasons.as_deref().and_then(|s| serde_json::from_str(s).ok());
        let available = in_library(state, media_type, tmdb_id, seasons.as_deref()).await?;
        if available {
            sqlx::query("UPDATE requests SET status = 'available', updated_at = ? WHERE id = ?").bind(db::now()).bind(r.id).execute(&state.db).await?;
        }
    }
    Ok(())
}
