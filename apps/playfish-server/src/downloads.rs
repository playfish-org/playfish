// apps/playfish-server/src/downloads.rs
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Downloading built in: Blofish and its torrent client, run inside Playfish.

//! With downloading built in (the `downloads` setting is `builtin`, or PLAYFISH_DOWNLOADS), Playfish
//! runs Blofish (finding, requesting and organising titles) and its torrent client itself, in
//! this program, instead of reaching another Blofish over the network. Both listen only on
//! 127.0.0.1, on ports picked at start, so nothing outside Playfish's container reaches them;
//! Playfish talks to Blofish there as it would to any Blofish. Their data is in
//! `<config>/downloads/blofish` and `<config>/downloads/torrent`. Blofish is told its torrent
//! client's address and key, and to take service keys only from 127.0.0.1, whatever its own
//! settings say (a Blofish moved into Playfish keeps the addresses of its old containers).

use anyhow::Context;
use sqlx::SqlitePool;
use std::collections::HashMap;
use std::path::Path;
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::Duration;

/// Whether downloading is built in: the `downloads` setting, else PLAYFISH_DOWNLOADS.
pub async fn built_in(db: &SqlitePool) -> anyhow::Result<bool> {
    let set = crate::db::setting(db, "downloads").await?.or_else(|| crate::env("DOWNLOADS"));
    Ok(set.is_some_and(|s| s.trim() == "builtin"))
}

/// How long Blofish gets to finish what it's answering when Playfish stops (a call waiting for
/// changes, say, waits on): then it's stopped anyway. Its database is safe either way.
const BLOFISH_GRACE: Duration = Duration::from_secs(10);
/// How long the torrent client gets to save its torrents and close its connections.
const TORRENT_GRACE: Duration = Duration::from_secs(20);

/// Blofish and its torrent client, running inside Playfish.
pub struct BuiltIn {
    /// Where Playfish reaches Blofish (http://127.0.0.1:<port>).
    pub url: String,
    blofish: Part,
    torrent: Part,
}

/// One of the two, running: how to stop it, and its task.
struct Part {
    stop: watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl Part {
    fn spawn<F>(what: &'static str, run: impl FnOnce(watch::Receiver<bool>) -> F) -> Part
    where
        F: std::future::Future<Output = anyhow::Result<()>> + Send + 'static,
    {
        let (stop, stopped) = watch::channel(false);
        Part { stop, task: tokio::spawn(report(what, run(stopped))) }
    }

    /// Asks it to stop and waits, at most `grace`.
    async fn stop(self, what: &str, grace: Duration) {
        let _ = self.stop.send(true);
        if tokio::time::timeout(grace, self.task).await.is_err() {
            tracing::warn!("the built-in {what} didn't stop within {}s: stopped anyway", grace.as_secs());
        }
    }
}

/// Starts the torrent client, then Blofish, each on a port of its own on 127.0.0.1.
pub async fn start(config_dir: &Path) -> anyhow::Result<BuiltIn> {
    let dir = config_dir.join("downloads");

    let torrent_listener = TcpListener::bind("127.0.0.1:0").await.context("the torrent client's port")?;
    let torrent_addr = torrent_listener.local_addr()?;
    let torrent = blofish_torrent::Config::built_in(dir.join("torrent"), torrent_addr)?;
    let torrent_key = torrent.api_key.clone().unwrap_or_default();
    let torrent = Part::spawn("torrent client", |stopped| blofish_torrent::run(torrent, torrent_listener, until(stopped)));

    let blofish_listener = TcpListener::bind("127.0.0.1:0").await.context("Blofish's port")?;
    let blofish_addr = blofish_listener.local_addr()?;
    let given = HashMap::from([
        ("TORRENT_URL".to_string(), format!("http://{torrent_addr}")),
        ("TORRENT_API_KEY".to_string(), torrent_key),
        ("SERVICE_KEY_FROM".to_string(), "127.0.0.1".to_string()),
    ]);
    let options = blofish_server::Options { config_dir: dir.join("blofish"), given };
    let blofish = Part::spawn("Blofish", |stopped| blofish_server::run(options, blofish_listener, until(stopped)));

    tracing::info!("downloading built in: Blofish at {blofish_addr}, its torrent client at {torrent_addr} (data: {})", dir.display());
    Ok(BuiltIn { url: format!("http://{blofish_addr}"), blofish, torrent })
}

impl BuiltIn {
    /// Stops Blofish, then its torrent client (which saves its torrents), each given a while.
    pub async fn stop(self) {
        self.blofish.stop("Blofish", BLOFISH_GRACE).await;
        self.torrent.stop("torrent client", TORRENT_GRACE).await;
    }
}

/// Finishes when `stop` says so.
async fn until(mut stopped: watch::Receiver<bool>) {
    let _ = stopped.wait_for(|s| *s).await;
}

/// Runs a part, and says so if it stops with an error (Playfish itself carries on).
async fn report(what: &'static str, run: impl std::future::Future<Output = anyhow::Result<()>>) {
    if let Err(e) = run.await {
        tracing::error!("the built-in {what} stopped: {e:#}");
    }
}
