// crates/playfish-torrent/src/lib.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// The headless BitTorrent client as a library: run by its own program (main.rs) or inside Playfish.

//! playfish-torrent: headless BitTorrent daemon (librqbit) with a small REST API.
//! The API contract lives in the `torrent-api` crate.

mod api;
mod engine;
mod error;
mod fetch;
mod logic;
mod store;

use std::{net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};

use anyhow::{Context, bail};
use torrent_api::DaemonSettings;
use tracing::{info, warn};

use crate::engine::{Engine, Paths};

pub struct Config {
    pub api_key: Option<String>,
    pub bind: SocketAddr,
    pub state_dir: PathBuf,
    pub download_dir: String,
    pub listen_port: u16,
}

/// `name` (BLOFISH_…), or its PLAYFISH_… spelling (as playfish-torrent), or its ARGUS_… one from
/// before the rename.
fn env(name: &str) -> Option<String> {
    let names = [name.replacen("BLOFISH_", "PLAYFISH_", 1), name.to_string(), name.replacen("BLOFISH_", "ARGUS_", 1)];
    names.iter().find_map(|n| std::env::var(n).ok()).map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

impl Config {
    pub fn from_env() -> anyhow::Result<Self> {
        let insecure = env("BLOFISH_TORRENT_INSECURE").is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
        let state_dir: std::path::PathBuf = env("BLOFISH_TORRENT_DATA").unwrap_or_else(|| "/config".into()).into();
        // BLOFISH_TORRENT_API_KEY wins; otherwise a key is created once and kept in <data>/api_key
        let api_key = match env("BLOFISH_TORRENT_API_KEY") {
            Some(k) => Some(k),
            None if insecure => None,
            None => Some(load_or_create_key(&state_dir)?),
        };
        let bind = env("BLOFISH_TORRENT_BIND").unwrap_or_else(|| "0.0.0.0:9091".into()).parse().context("BLOFISH_TORRENT_BIND must be host:port")?;
        let (listen_port, download_dir) = peer_port_and_downloads()?;
        Ok(Self { api_key, bind, state_dir, download_dir, listen_port })
    }

    /// Built into another program (Playfish): its data and the key it makes in `state_dir`, its
    /// API only at `bind`; the peer port and the download folder as set in the environment.
    pub fn built_in(state_dir: PathBuf, bind: SocketAddr) -> anyhow::Result<Self> {
        let (listen_port, download_dir) = peer_port_and_downloads()?;
        let api_key = Some(load_or_create_key(&state_dir)?);
        Ok(Self { api_key, bind, state_dir, download_dir, listen_port })
    }
}

/// The port peers connect to (BLOFISH_TORRENT_LISTEN_PORT, 6881) and where downloads go
/// (BLOFISH_TORRENT_DOWNLOAD_DIR, /data/torrents).
fn peer_port_and_downloads() -> anyhow::Result<(u16, String)> {
    let listen_port =
        env("BLOFISH_TORRENT_LISTEN_PORT").map(|p| p.parse::<u16>()).transpose().context("BLOFISH_TORRENT_LISTEN_PORT must be a port number")?.unwrap_or(6881);
    let download_dir = env("BLOFISH_TORRENT_DOWNLOAD_DIR").unwrap_or_else(|| "/data/torrents".into());
    if !std::path::Path::new(&download_dir).is_absolute() {
        bail!("BLOFISH_TORRENT_DOWNLOAD_DIR must be absolute");
    }
    Ok((listen_port, download_dir))
}

/// The API key in `<state_dir>/api_key`, created (random, 64 hex chars) on first start.
/// blofish-server reads the same file, so nobody has to set a key.
pub fn load_or_create_key(state_dir: &std::path::Path) -> anyhow::Result<String> {
    let path = state_dir.join("api_key");
    if let Ok(k) = std::fs::read_to_string(&path) {
        let k = k.trim().to_string();
        if !k.is_empty() {
            return Ok(k);
        }
    }
    std::fs::create_dir_all(state_dir).with_context(|| format!("creating state dir {}", state_dir.display()))?;
    let bytes: [u8; 32] = rand::random();
    let key: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    std::fs::write(&path, format!("{key}\n")).with_context(|| format!("writing {}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    info!(path = %path.display(), "created a new API key");
    Ok(key)
}

/// Runs the client and its API on `listener` until `shutdown` finishes, then stops the engine
/// (torrents saved, connections closed).
pub async fn run(cfg: Config, listener: tokio::net::TcpListener, shutdown: impl std::future::Future<Output = ()> + Send + 'static) -> anyhow::Result<()> {
    if cfg.api_key.is_none() {
        warn!("BLOFISH_TORRENT_INSECURE=1: the API is open to anyone who can reach it");
    }
    std::fs::create_dir_all(&cfg.state_dir).with_context(|| format!("creating state dir {}", cfg.state_dir.display()))?;
    let paths = Paths { state_dir: cfg.state_dir.clone() };
    let settings = engine::initial_settings(
        &paths,
        DaemonSettings {
            download_dir: cfg.download_dir.clone(),
            ratio_limit: None,
            seed_time_limit_minutes: None,
            download_rate_limit: None,
            upload_rate_limit: None,
            listen_port: cfg.listen_port,
        },
    )?;
    info!(?settings, state_dir = %cfg.state_dir.display(), "starting playfish-torrent {}", env!("CARGO_PKG_VERSION"));

    let engine = Engine::start(paths, settings).await?;

    let seeder = {
        let engine = engine.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(30));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tick.tick().await;
                engine.enforce_seeding_limits().await;
            }
        })
    };

    let app = api::router(api::AppState { engine: engine.clone(), api_key: cfg.api_key.map(Arc::from) });
    info!(addr = %listener.local_addr().map(|a| a.to_string()).unwrap_or_default(), "API listening");
    axum::serve(listener, app).with_graceful_shutdown(shutdown).await?;

    seeder.abort();
    engine.shutdown().await;
    info!("bye");
    Ok(())
}

/// Waits for Ctrl-C or SIGTERM (the program's own shutdown).
pub async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {},
        _ = term => {},
    }
    info!("shutdown signal received");
}

#[cfg(test)]
mod key_tests {
    #[test]
    fn key_is_created_once_and_kept() {
        let dir = std::env::temp_dir().join(format!("playfish-torrent-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let first = super::load_or_create_key(&dir).unwrap();
        assert_eq!(first.len(), 64);
        assert_eq!(super::load_or_create_key(&dir).unwrap(), first, "the saved key is reused");
        std::fs::remove_dir_all(&dir).ok();
    }
}
