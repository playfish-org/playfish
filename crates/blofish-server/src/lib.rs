// crates/blofish-server/src/lib.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Blofish as a library: started by its own program (main.rs) or inside Playfish (built in).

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

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::OnceLock;

/// When this Blofish started (Services: "up since").
pub static STARTED_AT: OnceLock<String> = OnceLock::new();

/// Settings given by the program Blofish runs in (Playfish, when it's built in), by their
/// `BLOFISH_…` names without the prefix. They win over the environment and over Blofish's own
/// stored settings where it reads them (the torrent client's address and key).
static GIVEN: OnceLock<HashMap<String, String>> = OnceLock::new();

/// A setting given by the program Blofish runs in, if any.
pub fn given(key: &str) -> Option<String> {
    GIVEN.get().and_then(|g| g.get(key)).cloned()
}

/// The setting `key`: given by the program Blofish runs in, else the environment variable
/// `BLOFISH_<key>`, or `ARGUS_<key>` from before the rename.
pub fn env(key: &str) -> Result<String, std::env::VarError> {
    if let Some(v) = given(key) {
        return Ok(v);
    }
    std::env::var(format!("BLOFISH_{key}")).or_else(|_| std::env::var(format!("ARGUS_{key}")))
}

/// Rings once Blofish starts to stop: streams that would never end (the library's events) end,
/// so the server can finish.
static STOPPING: OnceLock<tokio::sync::watch::Sender<bool>> = OnceLock::new();

fn stopping_signal() -> &'static tokio::sync::watch::Sender<bool> {
    STOPPING.get_or_init(|| tokio::sync::watch::channel(false).0)
}

/// Finishes when Blofish starts to stop.
pub(crate) async fn stopping() {
    let _ = stopping_signal().subscribe().wait_for(|s| *s).await;
}

/// Whether this Blofish has a TMDB key built in (so setup needn't give one).
pub fn tmdb_key_built_in() -> bool {
    tmdb::has_built_in_key()
}

/// How to run Blofish.
pub struct Options {
    /// Where its database, settings and caches are.
    pub config_dir: PathBuf,
    /// Settings that win over the environment (see `given`); empty for Blofish's own program.
    pub given: HashMap<String, String>,
}

/// Runs Blofish on `listener` until `shutdown` finishes: its database, background tasks and API.
pub async fn run(options: Options, listener: tokio::net::TcpListener, shutdown: impl std::future::Future<Output = ()> + Send + 'static) -> anyhow::Result<()> {
    use axum::Router;
    let Options { config_dir, given } = options;
    if GIVEN.set(given).is_err() {
        anyhow::bail!("Blofish is already running in this program");
    }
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

    let addr = listener.local_addr().map(|a| a.to_string()).unwrap_or_default();
    tracing::info!("blofish-server {} listening on http://{addr} (config: {})", env!("CARGO_PKG_VERSION"), config_dir.display());
    let _ = STARTED_AT.set(db::now());
    // (With each call's address: service keys are taken only from Playfish's, service_from.rs.)
    let shutdown = async move {
        shutdown.await;
        stopping_signal().send_replace(true);
    };
    axum::serve(listener, app.into_make_service_with_connect_info::<std::net::SocketAddr>()).with_graceful_shutdown(shutdown).await?;
    Ok(())
}
