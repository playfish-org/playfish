// apps/playfish-server/src/main.rs
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Playfish server entry point: wiring, configuration and startup.

//! Playfish: plays a media library. The library is Blofish's (read with an API key, keeping a
//! copy of the lists, updated from Blofish's change feed) or Playfish's own (media folders it
//! scans itself, local/). It signs people in with Playfish's own accounts, streams the files, and
//! remembers where each person is in what they watch.

mod access;
mod accounts;
mod admin;
mod analysis;
mod api;
mod audiobooks;
mod blofish_api;
mod db;
mod downloads;
mod error;
mod fingerprint;
mod hwaccel;
mod libraries;
mod library;
mod lists;
mod live_stream;
mod livetv;
mod local;
mod playing;
mod profiles;
mod recordings;
mod source;
mod state;
mod static_files;
mod stream;
mod subtitles;
mod transcode;

use anyhow::Context;
use axum::Router;
use std::path::PathBuf;
use tracing_subscriber::EnvFilter;

/// The environment variable `PLAYFISH_<key>`.
pub fn env(key: &str) -> Option<String> {
    std::env::var(format!("PLAYFISH_{key}")).ok().filter(|v| !v.trim().is_empty())
}

pub const USER_AGENT: &str = concat!("playfish/", env!("CARGO_PKG_VERSION"), " ( self-hosted media player )");

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| {
            EnvFilter::new("info,sqlx=warn,tower_http=warn,lofty=error,html5ever=error,librqbit=warn,librqbit_dht=warn,librqbit_tracker_comms=warn")
        }))
        .init();
    let config_dir = PathBuf::from(env("CONFIG").unwrap_or_else(|| "/config".into()));
    let bind = env("BIND").unwrap_or_else(|| "0.0.0.0:7980".into());

    let pool = db::connect(&config_dir).await?;
    let built_in = if downloads::built_in(&pool).await? { Some(downloads::start(&config_dir).await?) } else { None };
    let state = state::AppState::new(pool, &config_dir, built_in.as_ref().map(|b| b.url.clone())).await?;
    library::start(state.clone());
    recordings::start(state.clone());
    livetv::start(state.clone());
    live_stream::start(state.clone());
    {
        let s = state.clone();
        tokio::spawn(async move { s.test_gpus().await });
    }

    let app = Router::new()
        .nest("/api", api::router())
        .fallback(static_files::serve)
        .layer(compression())
        .layer(tower_http::trace::TraceLayer::new_for_http())
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(&bind).await.with_context(|| format!("bind {bind}"))?;
    tracing::info!("playfish-server {} listening on http://{bind} (config: {})", env!("CARGO_PKG_VERSION"), config_dir.display());
    axum::serve(listener, app.into_make_service_with_connect_info::<std::net::SocketAddr>())
        .with_graceful_shutdown(async {
            let ctrl_c = tokio::signal::ctrl_c();
            let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("signal");
            tokio::select! { _ = ctrl_c => {}, _ = term.recv() => {} }
            tracing::info!("shutting down");
        })
        .await?;
    if let Some(b) = built_in {
        b.stop().await;
    }
    Ok(())
}

/// Compresses the web app and the API's answers (the film list is most of a megabyte as it
/// comes), not pictures, video or sound: they're compressed already, and video is fetched in
/// ranges for seeking.
fn compression() -> tower_http::compression::CompressionLayer<impl tower_http::compression::Predicate> {
    use tower_http::compression::predicate::{DefaultPredicate, NotForContentType, Predicate};
    tower_http::compression::CompressionLayer::new().compress_when(
        DefaultPredicate::new()
            .and(NotForContentType::const_new("video/"))
            .and(NotForContentType::const_new("audio/"))
            .and(NotForContentType::const_new("application/octet-stream"))
            // (A library file, whatever its type: served for seeking, in ranges.)
            .and(|_: axum::http::StatusCode, _: axum::http::Version, h: &axum::http::HeaderMap, _: &axum::http::Extensions| {
                !h.contains_key(axum::http::header::ACCEPT_RANGES)
            }),
    )
}
