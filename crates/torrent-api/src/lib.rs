// crates/torrent-api/src/lib.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Shared API contract and types between blofish-server and the torrent daemon.

//! Shared contract between `blofish-server` and the `playfish-torrent` daemon.
//!
//! All endpoints live under `/api/v1` and require `Authorization: Bearer <api key>`.
//!
//! | Method | Path                              | Body / query                 | Response           |
//! |--------|-----------------------------------|------------------------------|--------------------|
//! | GET    | /api/v1/health                    | (no auth)                    | `Health`           |
//! | GET    | /api/v1/stats                     |                              | `SessionStats`     |
//! | GET    | /api/v1/torrents                  | `?category=`                 | `Vec<TorrentInfo>` |
//! | POST   | /api/v1/torrents                  | `AddTorrent`                 | `TorrentInfo`      |
//! | GET    | /api/v1/torrents/{hash}           |                              | `TorrentInfo`      |
//! | POST   | /api/v1/torrents/{hash}/pause     |                              | 204                |
//! | POST   | /api/v1/torrents/{hash}/resume    |                              | 204                |
//! | DELETE | /api/v1/torrents/{hash}           | `?delete_files=true\|false`  | 204                |
//! | GET    | /api/v1/settings                  |                              | `DaemonSettings`   |
//! | PUT    | /api/v1/settings                  | `DaemonSettings`             | `DaemonSettings`   |
//!
//! Errors are returned as `ApiError` JSON with a non-2xx status.

use serde::{Deserialize, Serialize};

/// Info hash as 40 lowercase hex characters.
pub type InfoHash = String;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Health {
    pub ok: bool,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TorrentSource {
    /// A `magnet:?` URI.
    Magnet { uri: String },
    /// An http(s) URL that the daemon downloads. It may answer with a .torrent file
    /// or redirect to a magnet URI (common for Torznab indexers).
    Url { url: String },
    /// Raw .torrent file contents, base64 (standard alphabet).
    File { base64: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddTorrent {
    pub source: TorrentSource,
    /// Free-form label, e.g. "movies" or "tv". Files go to `<download_dir>/<category>/`
    /// unless `save_path` is given.
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub save_path: Option<String>,
    #[serde(default)]
    pub paused: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TorrentState {
    /// Fetching metadata from peers (magnet links).
    Metadata,
    Checking,
    Downloading,
    /// Download complete and still seeding.
    Seeding,
    /// Paused by the user.
    Paused,
    /// Download complete and the seeding goal (ratio or seed time) is reached; the torrent is stopped.
    Completed,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TorrentFile {
    /// Path relative to `TorrentInfo::content_path`'s parent (`save_path`), using `/`.
    pub path: String,
    pub size: u64,
    pub downloaded: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TorrentInfo {
    pub info_hash: InfoHash,
    pub name: String,
    pub state: TorrentState,
    pub category: Option<String>,
    /// Directory the torrent's files are saved under.
    pub save_path: String,
    /// `save_path/<name>`: the single file or the torrent's root folder.
    pub content_path: String,
    pub total_size: u64,
    pub downloaded: u64,
    pub uploaded: u64,
    /// 0.0 ..= 1.0
    pub progress: f64,
    pub download_rate: u64,
    pub upload_rate: u64,
    pub peers: u32,
    pub seeds: u32,
    pub ratio: f64,
    /// Seconds until done; None when unknown or finished.
    pub eta: Option<u64>,
    /// Unix seconds.
    pub added_at: i64,
    pub completed_at: Option<i64>,
    pub error: Option<String>,
    pub files: Vec<TorrentFile>,
}

impl TorrentInfo {
    pub fn is_finished(&self) -> bool {
        matches!(self.state, TorrentState::Seeding | TorrentState::Completed) || (self.progress >= 1.0 && self.state != TorrentState::Error)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SessionStats {
    pub torrents: u32,
    pub downloading: u32,
    pub seeding: u32,
    pub download_rate: u64,
    pub upload_rate: u64,
    pub downloaded_total: u64,
    pub uploaded_total: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonSettings {
    pub download_dir: String,
    /// Stop seeding when ratio reaches this. None = unlimited.
    pub ratio_limit: Option<f64>,
    /// Stop seeding after this many minutes. None = unlimited.
    pub seed_time_limit_minutes: Option<u64>,
    /// Bytes/s, None = unlimited.
    pub download_rate_limit: Option<u64>,
    pub upload_rate_limit: Option<u64>,
    pub listen_port: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiError {
    pub error: String,
}

// ---------------------------------------------------------------- client

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("torrent daemon unreachable: {0}")]
    Http(#[from] reqwest::Error),
    #[error("torrent daemon returned {status}: {message}")]
    Api { status: u16, message: String },
}

/// HTTP client for the daemon, used by blofish-server.
#[derive(Clone)]
pub struct TorrentClient {
    base: String,
    api_key: String,
    http: reqwest::Client,
}

impl TorrentClient {
    pub fn new(base_url: &str, api_key: &str) -> Self {
        Self {
            base: base_url.trim_end_matches('/').to_string(),
            api_key: api_key.to_string(),
            http: reqwest::Client::builder().timeout(std::time::Duration::from_secs(30)).build().expect("reqwest client"),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}/api/v1{}", self.base, path)
    }

    async fn check(resp: reqwest::Response) -> Result<reqwest::Response, ClientError> {
        let status = resp.status();
        if status.is_success() {
            return Ok(resp);
        }
        let text = resp.text().await.unwrap_or_default();
        let message = serde_json::from_str::<ApiError>(&text).map(|e| e.error).unwrap_or(text);
        Err(ClientError::Api { status: status.as_u16(), message })
    }

    pub async fn health(&self) -> Result<Health, ClientError> {
        let r = self.http.get(self.url("/health")).send().await?;
        Ok(Self::check(r).await?.json().await?)
    }

    pub async fn stats(&self) -> Result<SessionStats, ClientError> {
        let r = self.http.get(self.url("/stats")).bearer_auth(&self.api_key).send().await?;
        Ok(Self::check(r).await?.json().await?)
    }

    pub async fn list(&self, category: Option<&str>) -> Result<Vec<TorrentInfo>, ClientError> {
        let mut req = self.http.get(self.url("/torrents")).bearer_auth(&self.api_key);
        if let Some(c) = category {
            req = req.query(&[("category", c)]);
        }
        Ok(Self::check(req.send().await?).await?.json().await?)
    }

    pub async fn get(&self, hash: &str) -> Result<TorrentInfo, ClientError> {
        let r = self.http.get(self.url(&format!("/torrents/{hash}"))).bearer_auth(&self.api_key).send().await?;
        Ok(Self::check(r).await?.json().await?)
    }

    pub async fn add(&self, req: &AddTorrent) -> Result<TorrentInfo, ClientError> {
        let r = self.http.post(self.url("/torrents")).bearer_auth(&self.api_key).timeout(std::time::Duration::from_secs(120)).json(req).send().await?;
        Ok(Self::check(r).await?.json().await?)
    }

    pub async fn pause(&self, hash: &str) -> Result<(), ClientError> {
        let r = self.http.post(self.url(&format!("/torrents/{hash}/pause"))).bearer_auth(&self.api_key).send().await?;
        Self::check(r).await.map(|_| ())
    }

    pub async fn resume(&self, hash: &str) -> Result<(), ClientError> {
        let r = self.http.post(self.url(&format!("/torrents/{hash}/resume"))).bearer_auth(&self.api_key).send().await?;
        Self::check(r).await.map(|_| ())
    }

    pub async fn remove(&self, hash: &str, delete_files: bool) -> Result<(), ClientError> {
        let r = self.http.delete(self.url(&format!("/torrents/{hash}"))).query(&[("delete_files", delete_files)]).bearer_auth(&self.api_key).send().await?;
        Self::check(r).await.map(|_| ())
    }

    pub async fn settings(&self) -> Result<DaemonSettings, ClientError> {
        let r = self.http.get(self.url("/settings")).bearer_auth(&self.api_key).send().await?;
        Ok(Self::check(r).await?.json().await?)
    }

    pub async fn update_settings(&self, s: &DaemonSettings) -> Result<DaemonSettings, ClientError> {
        let r = self.http.put(self.url("/settings")).bearer_auth(&self.api_key).json(s).send().await?;
        Ok(Self::check(r).await?.json().await?)
    }
}
