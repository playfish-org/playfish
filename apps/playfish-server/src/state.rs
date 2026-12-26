// apps/playfish-server/src/state.rs
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Shared application state for the Playfish server.

use crate::db;
use crate::library::Snapshot;
use blofish_client::BlofishClient;
use blofish_images::ImageCache;
use sqlx::SqlitePool;
use std::path::Path;
use std::sync::Arc;
use tokio::sync::{Notify, RwLock};

/// Where Playfish looks for Blofish when nothing says otherwise (the compose service).
pub const DEFAULT_BLOFISH_URL: &str = "http://blofish:7979";

#[derive(Clone)]
pub struct AppState(pub Arc<Inner>);

pub struct Inner {
    pub db: SqlitePool,
    blofish: RwLock<Option<BlofishClient>>,
    pub library: RwLock<Arc<Snapshot>>,
    /// Something changed in Blofish (or the connection did): sync now.
    pub wake: Notify,
    pub images: ImageCache,
    /// Blofish's path prefix → this container's (PLAYFISH_PATH_MAP="/data=/media").
    pub path_map: Option<(String, String)>,
    /// Running conversions (HLS sessions).
    pub transcodes: Arc<crate::transcode::Sessions>,
    /// GPUs for converting video: the admin's choice and what the test found.
    pub gpu: RwLock<GpuState>,
    /// The admin's settings for converting.
    transcoder: RwLock<Transcoder>,
    /// Who is watching what.
    pub playing: crate::playing::Playing,
    /// Preview thumbnails, intros and credits, made in the background.
    pub analysis: crate::analysis::Analysis,
}

/// How Playfish converts (setting "transcoder").
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Transcoder {
    /// Video conversions at once (0: no limit). Repackaging doesn't count.
    pub max_conversions: u32,
    /// x264's preset on the CPU: ultrafast … medium (slower is smaller and better).
    pub preset: String,
    /// x264's quality: lower is better and bigger (18 to 28).
    pub crf: u32,
    /// How far ahead of the viewer ffmpeg converts before pausing, in minutes.
    pub ahead_minutes: u32,
    /// Make preview thumbnails for the timeline (when a title is first played).
    pub previews: bool,
    /// Find intros and credits (when a season is first played), for Skip buttons.
    pub markers: bool,
}

impl Default for Transcoder {
    fn default() -> Self {
        Transcoder { max_conversions: 0, preset: "veryfast".into(), crf: 21, ahead_minutes: 3, previews: true, markers: true }
    }
}

pub const PRESETS: &[&str] = &["ultrafast", "superfast", "veryfast", "faster", "fast", "medium"];

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct GpuState {
    pub mode: crate::hwaccel::Mode,
    /// A VAAPI device to prefer (None: the first that works).
    pub device: Option<String>,
    pub found: Vec<crate::hwaccel::Found>,
    /// When the GPUs were last tested (None: being tested, or not yet).
    pub tested_at: Option<String>,
}

impl std::ops::Deref for AppState {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        &self.0
    }
}

impl AppState {
    pub async fn new(db: SqlitePool, config_dir: &Path) -> anyhow::Result<Self> {
        // The address and key from setup; PLAYFISH_BLOFISH_URL / _API_KEY fill in when there's none.
        let url = db::setting(&db, "blofish_url").await?.or_else(|| crate::env("BLOFISH_URL"));
        let key = db::setting(&db, "blofish_api_key").await?.or_else(|| crate::env("BLOFISH_API_KEY"));
        let client = match (url, key) {
            (Some(u), Some(k)) => BlofishClient::new(&u, &k, crate::USER_AGENT).map_err(|e| tracing::warn!("Blofish connection: {e:#}")).ok(),
            _ => None,
        };
        let gpu = GpuState {
            mode: crate::hwaccel::Mode::parse(&db::setting(&db, "transcode_hw").await?.unwrap_or_default()),
            device: db::setting(&db, "transcode_hw_device").await?.filter(|d| !d.is_empty()),
            ..Default::default()
        };
        let analysis = crate::analysis::Analysis::start(config_dir.join("cache").join("previews"), db.clone());
        let transcoder: Transcoder = db::setting(&db, "transcoder").await?.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default();
        let path_map = crate::env("PATH_MAP").and_then(|m| m.split_once('=').map(|(a, b)| (a.trim().to_string(), b.trim().to_string())));
        Ok(AppState(Arc::new(Inner {
            db,
            blofish: RwLock::new(client),
            library: RwLock::new(Arc::new(Snapshot::default())),
            wake: Notify::new(),
            images: ImageCache::new(config_dir.join("cache").join("images"), crate::USER_AGENT),
            path_map,
            transcodes: {
                let dir = crate::env("TRANSCODE_DIR").map(std::path::PathBuf::from).unwrap_or_else(|| std::env::temp_dir().join("playfish-transcode"));
                let t = Arc::new(crate::transcode::Sessions::new(dir));
                t.set_ahead_minutes(transcoder.ahead_minutes);
                t.supervise();
                t
            },
            gpu: RwLock::new(gpu),
            transcoder: RwLock::new(transcoder),
            playing: Default::default(),
            analysis,
        })))
    }

    pub async fn blofish(&self) -> Option<BlofishClient> {
        self.blofish.read().await.clone()
    }

    /// The connection to use, or why there's none.
    pub async fn client(&self) -> Result<BlofishClient, crate::error::AppError> {
        self.blofish().await.ok_or_else(|| crate::error::AppError::Blofish("Playfish isn't connected to Blofish yet".into()))
    }

    /// Connects to another Blofish (from setup): saved, and the library loaded afresh.
    pub async fn connect(&self, client: BlofishClient, key: &str) -> anyhow::Result<()> {
        db::set_setting(&self.db, "blofish_url", client.base()).await?;
        db::set_setting(&self.db, "blofish_api_key", key.trim()).await?;
        *self.blofish.write().await = Some(client);
        *self.library.write().await = Arc::new(Snapshot::default());
        self.wake.notify_one();
        Ok(())
    }

    /// The library copy. Straight after connecting (or starting) it may not be loaded yet: then
    /// this waits for the first load, up to half a minute, rather than answer with nothing.
    pub async fn snapshot(&self) -> Arc<Snapshot> {
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            let snap = self.library.read().await.clone();
            let waiting = snap.seq.is_none() && snap.error.is_none() && self.blofish().await.is_some();
            if !waiting || tokio::time::Instant::now() >= deadline {
                return snap;
            }
            tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        }
    }

    pub async fn transcoder(&self) -> Transcoder {
        self.transcoder.read().await.clone()
    }

    pub async fn set_transcoder(&self, t: Transcoder) -> anyhow::Result<()> {
        db::set_setting(&self.db, "transcoder", &serde_json::to_string(&t)?).await?;
        self.transcodes.set_ahead_minutes(t.ahead_minutes);
        *self.transcoder.write().await = t;
        Ok(())
    }

    /// The GPU to convert video on, if any.
    pub async fn accel(&self) -> Option<crate::hwaccel::Accel> {
        let g = self.gpu.read().await;
        crate::hwaccel::choose(g.mode, g.device.as_deref(), &g.found)
    }

    /// Tests the GPUs again (at start-up, and when an admin asks).
    pub async fn test_gpus(&self) {
        self.gpu.write().await.tested_at = None;
        let found = crate::hwaccel::detect().await;
        let mut g = self.gpu.write().await;
        g.found = found;
        g.tested_at = Some(db::now());
    }

    /// Blofish's path for a file, as this container sees it.
    pub fn local_path(&self, blofish_path: &str) -> std::path::PathBuf {
        match &self.path_map {
            Some((from, to)) if blofish_path.starts_with(from.as_str()) => format!("{to}{}", &blofish_path[from.len()..]).into(),
            _ => blofish_path.into(),
        }
    }
}
