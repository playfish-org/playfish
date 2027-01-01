// crates/playfish-torrent/src/api.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// HTTP routes of the torrent daemon's REST API.

//! HTTP routes; see `torrent_api` for the contract.

use std::sync::Arc;

use axum::{
    Json, Router,
    extract::{Path, Query, Request, State, rejection::JsonRejection, rejection::QueryRejection},
    http::{StatusCode, header::AUTHORIZATION},
    middleware::{self, Next},
    response::Response,
    routing::{get, post},
};
use serde::Deserialize;
use torrent_api::{AddTorrent, DaemonSettings, Health, SessionStats, TorrentInfo};
use tower_http::trace::TraceLayer;

use crate::{engine::Engine, error::AppError, logic};

#[derive(Clone)]
pub struct AppState {
    pub engine: Arc<Engine>,
    /// None only in insecure mode.
    pub api_key: Option<Arc<str>>,
}

pub fn router(state: AppState) -> Router {
    let protected = Router::new()
        .route("/stats", get(stats))
        .route("/torrents", get(list).post(add))
        .route("/torrents/{hash}", get(get_one).delete(delete))
        .route("/torrents/{hash}/pause", post(pause))
        .route("/torrents/{hash}/resume", post(resume))
        .route("/settings", get(get_settings).put(put_settings))
        .route_layer(middleware::from_fn_with_state(state.clone(), auth));
    let api = Router::new().route("/health", get(health)).merge(protected);
    Router::new()
        .nest("/api/v1", api)
        .fallback(|| async { AppError::new(StatusCode::NOT_FOUND, "no such endpoint") })
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

async fn auth(State(st): State<AppState>, req: Request, next: Next) -> Result<Response, AppError> {
    if let Some(key) = &st.api_key {
        let ok = req.headers().get(AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(logic::bearer_token).is_some_and(|t| logic::token_matches(key, t));
        if !ok {
            return Err(AppError::unauthorized());
        }
    }
    Ok(next.run(req).await)
}

fn hash_param(h: &str) -> Result<String, AppError> {
    logic::parse_info_hash(h).ok_or_else(|| AppError::bad_request(format!("invalid info hash {h:?}")))
}

async fn health() -> Json<Health> {
    Json(Health { ok: true, version: env!("CARGO_PKG_VERSION").to_string() })
}

async fn stats(State(st): State<AppState>) -> Json<SessionStats> {
    Json(st.engine.stats())
}

#[derive(Deserialize)]
struct ListQuery {
    category: Option<String>,
}

async fn list(State(st): State<AppState>, q: Result<Query<ListQuery>, QueryRejection>) -> Result<Json<Vec<TorrentInfo>>, AppError> {
    let Query(q) = q.map_err(|e| AppError::bad_request(e.body_text()))?;
    let cat = q.category.as_deref().filter(|c| !c.is_empty());
    Ok(Json(st.engine.list(cat)))
}

async fn add(State(st): State<AppState>, body: Result<Json<AddTorrent>, JsonRejection>) -> Result<Json<TorrentInfo>, AppError> {
    let Json(req) = body.map_err(|e| AppError::bad_request(e.body_text()))?;
    Ok(Json(st.engine.add(req).await?))
}

async fn get_one(State(st): State<AppState>, Path(hash): Path<String>) -> Result<Json<TorrentInfo>, AppError> {
    let hash = hash_param(&hash)?;
    st.engine.get(&hash).map(Json).ok_or_else(|| AppError::not_found(&hash))
}

async fn pause(State(st): State<AppState>, Path(hash): Path<String>) -> Result<StatusCode, AppError> {
    st.engine.pause(&hash_param(&hash)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn resume(State(st): State<AppState>, Path(hash): Path<String>) -> Result<StatusCode, AppError> {
    st.engine.resume(&hash_param(&hash)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct DeleteQuery {
    #[serde(default)]
    delete_files: bool,
}

async fn delete(State(st): State<AppState>, Path(hash): Path<String>, q: Result<Query<DeleteQuery>, QueryRejection>) -> Result<StatusCode, AppError> {
    let Query(q) = q.map_err(|e| AppError::bad_request(e.body_text()))?;
    st.engine.delete(&hash_param(&hash)?, q.delete_files).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn get_settings(State(st): State<AppState>) -> Json<DaemonSettings> {
    Json(st.engine.settings())
}

async fn put_settings(State(st): State<AppState>, body: Result<Json<DaemonSettings>, JsonRejection>) -> Result<Json<DaemonSettings>, AppError> {
    let Json(s) = body.map_err(|e| AppError::bad_request(e.body_text()))?;
    Ok(Json(st.engine.update_settings(s)?))
}
