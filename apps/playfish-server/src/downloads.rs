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
//! PLAYFISH_TORRENT_PORT sets the port peers connect to (6881), and PLAYFISH_MOUNT_URL where the
//! optional network-share container is. PLAYFISH_TORRENT_URL (with _API_KEY) uses a torrent client
//! in another container instead of the built-in one.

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
    /// None: an outside torrent client (PLAYFISH_TORRENT_URL).
    torrent: Option<Part>,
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
///
/// With PLAYFISH_TORRENT_URL, the torrent client is another container instead (playfish-torrent, at
/// that address, with its key in PLAYFISH_TORRENT_API_KEY or its key file): where its traffic has to leave from an
/// address of its own, e.g. one the router sends through a VPN.
pub async fn start(config_dir: &Path) -> anyhow::Result<BuiltIn> {
    let dir = config_dir.join("downloads");

    let (torrent_url, torrent_key, torrent) = match crate::env("TORRENT_URL") {
        Some(url) => {
            // Its key: PLAYFISH_TORRENT_API_KEY, else the file it keeps it in (its Config folder,
            // mounted read-only: PLAYFISH_TORRENT_API_KEY_FILE, /torrent-config/api_key).
            let file = crate::env("TORRENT_API_KEY_FILE").unwrap_or_else(|| "/torrent-config/api_key".into());
            let key = match crate::env("TORRENT_API_KEY") {
                Some(k) => k,
                None => std::fs::read_to_string(&file)
                    .map(|k| k.trim().to_string())
                    .ok()
                    .filter(|k| !k.is_empty())
                    .with_context(|| format!("PLAYFISH_TORRENT_URL needs the torrent client's key: PLAYFISH_TORRENT_API_KEY, or its key file at {file}"))?,
            };
            (url.trim().trim_end_matches('/').to_string(), key.trim().to_string(), None)
        }
        None => {
            let listener = TcpListener::bind("127.0.0.1:0").await.context("the torrent client's port")?;
            let addr = listener.local_addr()?;
            let mut torrent = playfish_torrent::Config::built_in(dir.join("torrent"), addr)?;
            // PLAYFISH_TORRENT_PORT: the port peers connect to (else BLOFISH_TORRENT_LISTEN_PORT, 6881).
            if let Some(port) = crate::env("TORRENT_PORT") {
                torrent.listen_port = port.trim().parse().context("PLAYFISH_TORRENT_PORT must be a port number")?;
            }
            let key = torrent.api_key.clone().unwrap_or_default();
            let part = Part::spawn("torrent client", |stopped| playfish_torrent::run(torrent, listener, until(stopped)));
            (format!("http://{addr}"), key, Some(part))
        }
    };

    let blofish_listener = TcpListener::bind("127.0.0.1:0").await.context("Blofish's port")?;
    let blofish_addr = blofish_listener.local_addr()?;
    let mut given = HashMap::from([
        ("TORRENT_URL".to_string(), torrent_url.clone()),
        ("TORRENT_API_KEY".to_string(), torrent_key),
        ("SERVICE_KEY_FROM".to_string(), "127.0.0.1".to_string()),
    ]);
    // The network-share container (playfish-mount), if there is one: PLAYFISH_MOUNT_URL (e.g.
    // http://127.0.0.1:9092 when it shares Playfish's network); its key is in its Config folder,
    // mounted at /mount-config (else BLOFISH_MOUNT_URL / _API_KEY_FILE, as before).
    if let Some(url) = crate::env("MOUNT_URL") {
        given.insert("MOUNT_URL".to_string(), url);
    }
    // PLAYFISH_TMDB_API_KEY: the TMDB key for downloading too (a key entered in its settings wins).
    if let Some(key) = crate::env("TMDB_API_KEY") {
        given.insert("TMDB_API_KEY".to_string(), key);
    }
    let options = blofish_server::Options { config_dir: dir.join("blofish"), given };
    let blofish = Part::spawn("Blofish", |stopped| blofish_server::run(options, blofish_listener, until(stopped)));

    let outside = if torrent.is_some() { "" } else { " (outside Playfish)" };
    tracing::info!("downloading built in: Blofish at {blofish_addr}, its torrent client at {torrent_url}{outside} (data: {})", dir.display());
    Ok(BuiltIn { url: format!("http://{blofish_addr}"), blofish, torrent })
}

impl BuiltIn {
    /// Stops Blofish, then its torrent client (which saves its torrents), each given a while.
    pub async fn stop(self) {
        self.blofish.stop("Blofish", BLOFISH_GRACE).await;
        if let Some(t) = self.torrent {
            t.stop("torrent client", TORRENT_GRACE).await;
        }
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

/// What setup gives downloading: folders for Blofish's default libraries, and a TMDB key.
pub struct SetUp<'a> {
    /// Playfish's first admin: Blofish's admin gets the same name (the service key acts for
    /// Playfish's people as the Blofish user of the same name).
    pub admin: &'a str,
    /// ("movie" | "tv" | "music", folder): each added to that kind's default library.
    pub folders: &'a [(&'a str, String)],
    /// For Blofish, unless it has one built in.
    pub tmdb_key: Option<String>,
}

/// Sets up the built-in Blofish at `url` (just started, from setup): its admin account, with a
/// password only Playfish knows (kept in the setting `downloads_admin_password`, so setup can be
/// tried again), the folders, the TMDB key, and a service key for Playfish, which it returns.
pub async fn set_up(db: &SqlitePool, url: &str, setup: SetUp<'_>) -> anyhow::Result<String> {
    let http = reqwest::Client::builder().cookie_store(true).user_agent(crate::USER_AGENT).timeout(Duration::from_secs(30)).build()?;
    let api = |path: &str| format!("{url}/api{path}");

    // Blofish answers once its database is ready.
    let mut status = None;
    for _ in 0..50 {
        if let Ok(r) = http.get(api("/auth/status")).send().await
            && let Ok(v) = r.json::<serde_json::Value>().await
        {
            status = Some(v);
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let status = status.context("the built-in Blofish didn't start")?;

    let password = match crate::db::setting(db, "downloads_admin_password").await? {
        Some(p) => p,
        None => {
            let p: String = rand::random::<[u8; 24]>().iter().map(|b| format!("{b:02x}")).collect();
            crate::db::set_setting(db, "downloads_admin_password", &p).await?;
            p
        }
    };
    let account = serde_json::json!({ "username": setup.admin, "password": password });
    let first = status["setup_required"].as_bool().unwrap_or(false);
    let r = http.post(api(if first { "/auth/setup" } else { "/auth/login" })).json(&account).send().await?;
    if !r.status().is_success() {
        anyhow::bail!("downloading is already set up with other accounts ({}: {})", r.status(), r.text().await.unwrap_or_default());
    }

    for (kind, folder) in setup.folders {
        let r = http.post(api("/rootfolders")).json(&serde_json::json!({ "path": folder, "media_type": kind })).send().await?;
        if !r.status().is_success() {
            let why = answer_error(r).await;
            // (Set up before, and tried again.)
            if !why.contains("is already a root folder") {
                anyhow::bail!("{folder}: {why}");
            }
        }
    }

    if let Some(key) = setup.tmdb_key.filter(|_| !blofish_server::tmdb_key_built_in()) {
        let mut settings: serde_json::Value = http.get(api("/settings")).send().await?.error_for_status()?.json().await?;
        settings["tmdb_api_key"] = key.into();
        if let Some(o) = settings.as_object_mut() {
            o.remove("tmdb_built_in_key");
        }
        let r = http.put(api("/settings")).json(&settings).send().await?;
        if !r.status().is_success() {
            anyhow::bail!("saving the TMDB key: {}", answer_error(r).await);
        }
    }

    let r = http.post(api("/keys")).json(&serde_json::json!({ "name": "Playfish", "kind": "service" })).send().await?;
    if !r.status().is_success() {
        anyhow::bail!("making Playfish's key: {}", answer_error(r).await);
    }
    let made: serde_json::Value = r.json().await?;
    made["key"].as_str().map(str::to_string).context("no key in Blofish's answer")
}

/// The error in one of Blofish's answers.
async fn answer_error(r: reqwest::Response) -> String {
    let status = r.status();
    let v = r.json::<serde_json::Value>().await.unwrap_or_default();
    v["error"].as_str().map(str::to_string).unwrap_or_else(|| status.to_string())
}
