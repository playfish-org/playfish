// crates/blofish-server/src/state.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Shared application state passed to the HTTP handlers.

use crate::settings::Settings;
use crate::tasks::Tasks;
use crate::tmdb::Tmdb;
use sqlx::SqlitePool;
use std::sync::Arc;
use tokio::sync::RwLock;
use torrent_api::TorrentClient;

#[derive(Clone)]
pub struct AppState(pub Arc<Inner>);

pub struct Inner {
    pub db: SqlitePool,
    pub http: reqwest::Client,
    pub settings: RwLock<Settings>,
    pub tasks: Tasks,
    /// Serialises imports and grabs so two tasks never import the same download.
    pub import_lock: tokio::sync::Mutex<()>,
    /// Plex sign-ins in progress: the browser's secret → (plex.tv PIN id, when it started).
    /// Searches running now and the last few that finished (Activity → Queue).
    pub searches: crate::searches::Searches,
}

impl std::ops::Deref for AppState {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        &self.0
    }
}

impl AppState {
    pub fn new(db: SqlitePool, settings: Settings) -> Self {
        let http = reqwest::Client::builder()
            .user_agent(concat!("blofish/", env!("CARGO_PKG_VERSION")))
            .timeout(std::time::Duration::from_secs(60))
            .build()
            .expect("http client");
        AppState(Arc::new(Inner {
            db,
            http,
            settings: RwLock::new(settings),
            tasks: Tasks::new(),
            import_lock: tokio::sync::Mutex::new(()),
            searches: Default::default(),
        }))
    }

    pub async fn settings(&self) -> Settings {
        self.settings.read().await.clone()
    }

    pub async fn torrent(&self) -> TorrentClient {
        let s = self.settings.read().await;
        // Built into Playfish: its own torrent client, whatever the settings say (a Blofish moved
        // into Playfish keeps the address of the container it had before).
        let url = crate::given("TORRENT_URL").unwrap_or_else(|| s.torrent_url.clone());
        let key = crate::given("TORRENT_API_KEY").unwrap_or_else(|| torrent_key(&s.torrent_api_key));
        TorrentClient::new(&url, &key)
    }

    pub async fn tmdb(&self) -> Tmdb {
        let s = self.settings.read().await;
        crate::tmdb::client(self.http.clone(), &crate::tmdb::effective_key(&s.tmdb_api_key))
    }
}

/// The key entered in Settings, or else the one playfish-torrent created for itself (read from its
/// config folder, mounted read-only into this container; re-read on each use, so a new key is
/// picked up without a restart).
pub fn torrent_key(configured: &str) -> String {
    if !configured.trim().is_empty() {
        return configured.trim().to_string();
    }
    let path = crate::env("TORRENT_API_KEY_FILE").unwrap_or_else(|_| "/torrent-config/api_key".into());
    std::fs::read_to_string(path).map(|k| k.trim().to_string()).unwrap_or_default()
}
