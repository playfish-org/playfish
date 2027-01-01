// crates/blofish-server/src/api/services.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Services: the state of Blofish and its helpers at a glance, and controls for them.

//! Services (admin): Blofish itself, the torrent client, the network shares, FlareSolverr, Plex
//! and TMDB, each with how it's doing, in one answer; and the controls that aren't elsewhere:
//! pausing and resuming every torrent, and refreshing all of Plex's libraries. (Testing one again is
//! `POST /settings/test/{what}`; checking and remounting the shares, `POST /storage/check`.)

use super::TestResult;
use crate::auth::Admin;
use crate::error::{AppError, AppResult};
use crate::state::AppState;
use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Serialize;
use std::time::Duration;
use torrent_api::{SessionStats, TorrentState};

/// How long a service gets to answer before it's shown as not answering.
const WAIT: Duration = Duration::from_secs(8);

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/services", get(services))
        .route("/services/torrents/pause-all", post(pause_all))
        .route("/services/torrents/resume-all", post(resume_all))
        .route("/services/plex/refresh", post(plex_refresh))
}

#[derive(Serialize)]
struct Services {
    version: &'static str,
    /// When Blofish started.
    started_at: Option<String>,
    torrent: Torrent,
    shares: Shares,
    /// None: not set up.
    flaresolverr: Option<TestResult>,
    plex: Option<TestResult>,
    tmdb: TestResult,
}

#[derive(Serialize)]
struct Torrent {
    result: TestResult,
    /// None when the client didn't answer.
    stats: Option<SessionStats>,
    paused: usize,
    /// The download folder and its free space.
    download_folder: String,
    free_space: Option<u64>,
}

#[derive(Serialize)]
struct Shares {
    /// playfish-mount is part of this install.
    available: bool,
    error: Option<String>,
    shares: Vec<crate::storage::MountStatus>,
}

/// A test that gets `WAIT` to answer.
async fn within<F: std::future::Future<Output = Result<String, String>>>(f: F) -> TestResult {
    match tokio::time::timeout(WAIT, f).await {
        Ok(r) => TestResult::from(r),
        Err(_) => TestResult { ok: false, message: format!("didn't answer within {} seconds", WAIT.as_secs()) },
    }
}

async fn services(State(s): State<AppState>, _a: Admin) -> AppResult<Json<Services>> {
    let set = s.settings().await;
    let tmdb_client = s.tmdb().await;
    let torrent_client = s.torrent().await;
    let (torrent, stats, list, tmdb, plex, flaresolverr, mounts) = tokio::join!(
        within(super::admin::test_torrent(&s)),
        tokio::time::timeout(WAIT, torrent_client.stats()),
        tokio::time::timeout(WAIT, torrent_client.list(None)),
        within(async { tmdb_client.test().await.map(|_| "OK".to_string()).map_err(|e| format!("{e:#}")) }),
        async {
            if set.plex_url.is_empty() {
                None
            } else {
                Some(within(async { crate::plex::test(&s.http, &set.plex_url, &set.plex_token).await.map_err(|e| format!("{e:#}")) }).await)
            }
        },
        async {
            if set.flaresolverr_url.trim().is_empty() {
                None
            } else {
                Some(within(async { crate::cardigann::flaresolverr::test(&set.flaresolverr_url).await.map_err(|e| format!("{e:#}")) }).await)
            }
        },
        tokio::time::timeout(WAIT, crate::storage::statuses(&s)),
    );
    let paused = match list {
        Ok(Ok(l)) => l.iter().filter(|t| t.state == TorrentState::Paused).count(),
        _ => 0,
    };
    let available = crate::storage::mounter_url().is_some();
    let (shares, error) = match mounts {
        Ok(Ok(m)) => (m, None),
        _ if !available => (vec![], None),
        Ok(Err(e)) => (vec![], Some(format!("{e:#}"))),
        Err(_) => (vec![], Some(format!("playfish-mount didn't answer within {} seconds", WAIT.as_secs()))),
    };
    let download_folder = set.download_folder.trim().to_string();
    Ok(Json(Services {
        version: env!("CARGO_PKG_VERSION"),
        started_at: crate::STARTED_AT.get().cloned(),
        torrent: Torrent {
            result: torrent,
            stats: stats.ok().and_then(Result::ok),
            paused,
            free_space: (!download_folder.is_empty()).then(|| crate::library::free_space(&download_folder)).flatten(),
            download_folder,
        },
        shares: Shares { available, error, shares },
        flaresolverr,
        plex,
        tmdb,
    }))
}

#[derive(Serialize)]
struct Changed {
    /// How many it changed.
    count: usize,
}

/// Pauses every torrent that's downloading or seeding.
async fn pause_all(State(s): State<AppState>, _a: Admin) -> AppResult<Json<Changed>> {
    let c = s.torrent().await;
    let list = c.list(None).await.map_err(|e| AppError::Upstream(e.to_string()))?;
    let mut count = 0;
    for t in list.iter().filter(|t| !matches!(t.state, TorrentState::Paused | TorrentState::Completed | TorrentState::Error)) {
        c.pause(&t.info_hash.to_string()).await.map_err(|e| AppError::Upstream(e.to_string()))?;
        count += 1;
    }
    tracing::info!("paused {count} torrents");
    Ok(Json(Changed { count }))
}

/// Resumes every paused torrent.
async fn resume_all(State(s): State<AppState>, _a: Admin) -> AppResult<Json<Changed>> {
    let c = s.torrent().await;
    let list = c.list(None).await.map_err(|e| AppError::Upstream(e.to_string()))?;
    let mut count = 0;
    for t in list.iter().filter(|t| t.state == TorrentState::Paused) {
        c.resume(&t.info_hash.to_string()).await.map_err(|e| AppError::Upstream(e.to_string()))?;
        count += 1;
    }
    tracing::info!("resumed {count} torrents");
    Ok(Json(Changed { count }))
}

/// Has Plex look through all its libraries again.
async fn plex_refresh(State(s): State<AppState>, _a: Admin) -> AppResult<Json<Changed>> {
    let set = s.settings().await;
    let count = crate::plex::refresh_all(&s.http, &set.plex_url, &set.plex_token).await.map_err(|e| AppError::Upstream(format!("{e:#}")))?;
    Ok(Json(Changed { count }))
}
