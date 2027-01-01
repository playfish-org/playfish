// crates/blofish-server/src/api/system.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// API routes for system status, image cache, image proxy and background tasks.

use super::TestResult;
use crate::auth::{Admin, CurrentUser};
use crate::error::{AppError, AppResult};
use crate::hunter;
use crate::state::AppState;
use crate::tasks::Task;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/system/status", get(status))
        .route("/about", get(about))
        .route("/system/image-cache", get(image_cache).delete(clear_image_cache))
        .route("/img", get(image))
        .route("/system/tasks/{name}/run", post(run_task))
}

#[derive(Serialize)]
struct HunterStats {
    searches_last_hour: i64,
    last_run: Option<String>,
}

/// What's running, for the web app's About (anyone may ask): the version, and the build (set by
/// the deploy as FISH_BUILD), which the page compares with its own to see that a newer Blofish is here.
#[derive(Serialize)]
struct About {
    name: &'static str,
    version: &'static str,
    build: &'static str,
}

async fn about() -> Json<About> {
    Json(About { name: "Blofish", version: env!("CARGO_PKG_VERSION"), build: option_env!("FISH_BUILD").unwrap_or("dev") })
}

#[derive(Serialize)]
struct SystemStatus {
    version: &'static str,
    torrent: TestResult,
    plex: Option<TestResult>,
    tmdb: TestResult,
    tasks: Vec<Task>,
    hunter: HunterStats,
}

async fn status(State(s): State<AppState>, _a: Admin) -> AppResult<Json<SystemStatus>> {
    let set = s.settings().await;
    let tmdb_client = s.tmdb().await;
    let (torrent, tmdb, plex) =
        tokio::join!(super::admin::test_torrent(&s), async { tmdb_client.test().await.map(|_| "OK".to_string()).map_err(|e| format!("{e:#}")) }, async {
            if set.plex_url.is_empty() { None } else { Some(crate::plex::test(&s.http, &set.plex_url, &set.plex_token).await.map_err(|e| format!("{e:#}"))) }
        });
    Ok(Json(SystemStatus {
        version: env!("CARGO_PKG_VERSION"),
        torrent: TestResult::from(torrent),
        plex: plex.map(TestResult::from),
        tmdb: TestResult::from(tmdb),
        tasks: s.tasks.list(),
        hunter: HunterStats { searches_last_hour: hunter::searches_last_hour(&s).await, last_run: hunter::last_run(&s).await },
    }))
}

async fn run_task(State(s): State<AppState>, _a: Admin, Path(name): Path<String>) -> AppResult<StatusCode> {
    if s.tasks.trigger(&name) { Ok(StatusCode::ACCEPTED) } else { Err(AppError::NotFound) }
}

#[derive(Deserialize)]
struct ImageQ {
    u: String,
    #[serde(default)]
    w: u32,
    /// The library kind it's for: a kind that doesn't use the cache is sent to the host.
    #[serde(default)]
    k: Option<String>,
}

/// A picture from an image host, through the cache.
async fn image(State(s): State<AppState>, _u: CurrentUser, Query(q): Query<ImageQ>) -> AppResult<axum::response::Response> {
    use axum::response::IntoResponse;
    if let Some(k) = &q.k
        && !s.settings().await.caches_images(k)
    {
        // Only to hosts the cache would fetch from, so this can't send people anywhere.
        let ok = url::Url::parse(&q.u).is_ok_and(|u| crate::images::allowed(&u));
        return if ok {
            Ok(axum::response::Redirect::temporary(&q.u).into_response())
        } else {
            Err(crate::error::bad("not an image host Playfish fetches from"))
        };
    }
    match crate::images::remote(&q.u, crate::images::snap(q.w)).await {
        Ok(bytes) => Ok(crate::images::response(bytes, 365 * 86400)),
        Err(crate::images::Miss::NotAllowed) => Err(crate::error::bad("not an image host Playfish fetches from")),
        Err(crate::images::Miss::NotFound) => {
            Ok((axum::http::StatusCode::NOT_FOUND, [(axum::http::header::CACHE_CONTROL, "private, max-age=3600")]).into_response())
        }
    }
}

async fn image_cache(_a: Admin) -> Json<crate::images::Stats> {
    Json(crate::images::stats().await)
}

async fn clear_image_cache(_a: Admin) -> AppResult<Json<crate::images::Stats>> {
    crate::images::clear().await.map_err(AppError::Internal)?;
    Ok(Json(crate::images::stats().await))
}
