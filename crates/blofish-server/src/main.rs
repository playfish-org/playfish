// crates/blofish-server/src/main.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Server entry point: configuration, startup, background tasks and HTTP serving.

mod api;
mod api_keys;
mod audible;
mod audiobookshelf;
mod auth;
mod book_import;
mod book_release;
mod book_scan;
mod books;
mod cardigann;
mod changes;
mod db;
mod decision;
mod downloads;
mod duplicates;
mod error;
mod history;
mod hunter;
mod images;
mod import;
mod indexers;
mod libraries;
mod library;
mod listenbrainz;
mod music;
mod music_import;
mod music_release;
mod music_requests;
mod music_scan;
mod musicbrainz;
mod naming;
mod openlibrary;
mod parser;
mod plex;
mod quality;
mod rename;
mod requests;
mod rss;
mod scan;
mod search;
mod searches;
mod seeding;
mod service_from;
mod settings;
mod sorting;
mod state;
mod static_files;
mod storage;
mod tasks;
mod tmdb;
mod tmdb_details;

/// The environment variable `BLOFISH_<key>`, or `ARGUS_<key>` from before the rename.
/// When this Blofish started (Services: "up since").
pub static STARTED_AT: std::sync::OnceLock<String> = std::sync::OnceLock::new();

pub fn env(key: &str) -> Result<String, std::env::VarError> {
    std::env::var(format!("BLOFISH_{key}")).or_else(|_| std::env::var(format!("ARGUS_{key}")))
}

use anyhow::Context;
use axum::Router;
use std::path::PathBuf;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,sqlx=warn,tower_http=warn,lofty=error,html5ever=error")))
        .init();
    let config_dir = PathBuf::from(crate::env("CONFIG").unwrap_or_else(|_| "/config".into()));
    let bind = crate::env("BIND").unwrap_or_else(|_| "0.0.0.0:7979".into());

    let pool = db::connect(&config_dir).await?;
    cardigann::catalog::init(&config_dir);
    images::init(&config_dir);
    library::seed_defaults(&pool).await?;
    let settings = settings::load(&pool).await?;
    cardigann::flaresolverr::configure(&settings.flaresolverr_url);
    let state = state::AppState::new(pool, settings);
    tasks::start(state.clone());
    storage::sync_at_startup(state.clone());

    let app = Router::new().nest("/api", api::router()).fallback(static_files::serve).layer(tower_http::trace::TraceLayer::new_for_http()).with_state(state);

    let listener = tokio::net::TcpListener::bind(&bind).await.with_context(|| format!("bind {bind}"))?;
    tracing::info!("blofish-server {} listening on http://{bind} (config: {})", env!("CARGO_PKG_VERSION"), config_dir.display());
    let _ = STARTED_AT.set(db::now());
    // (With each call's address: service keys are taken only from Playfish's, service_from.rs.)
    axum::serve(listener, app.into_make_service_with_connect_info::<std::net::SocketAddr>())
        .with_graceful_shutdown(async {
            let ctrl_c = tokio::signal::ctrl_c();
            #[cfg(unix)]
            {
                let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("signal");
                tokio::select! { _ = ctrl_c => {}, _ = term.recv() => {} }
            }
            #[cfg(not(unix))]
            ctrl_c.await.ok();
            tracing::info!("shutting down");
        })
        .await?;
    Ok(())
}
