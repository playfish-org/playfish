// crates/blofish-server/src/storage.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Network share list handed to playfish-mount for mounting.

//! Network shares (Settings → Storage), mounted by the playfish-mount container.
//!
//! Blofish keeps the list (in the `shares` table) and hands the whole of it to playfish-mount whenever
//! it changes and once at start-up. playfish-mount mounts each share at `/shares/<name>`, which both
//! this container and the torrent client see through Docker mount propagation, keeps its own copy
//! so it can mount again before Blofish starts, and remounts shares that go missing or stale.

use crate::state::AppState;
use anyhow::{Context, anyhow, bail};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sqlx::SqlitePool;

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct Share {
    pub name: String,
    pub kind: String,
    pub server: String,
    pub path: String,
    pub options: String,
    pub username: String,
    pub password: String,
    pub domain: String,
}

/// What playfish-mount reports for a share.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MountStatus {
    pub name: String,
    pub mounted: bool,
    pub source: String,
    pub error: Option<String>,
    pub total_bytes: Option<u64>,
    pub free_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestOutcome {
    pub ok: bool,
    pub message: String,
    #[serde(default)]
    pub entries: Vec<String>,
    pub total_bytes: Option<u64>,
    pub free_bytes: Option<u64>,
}

/// Where shares are mounted in this container.
pub fn shares_dir() -> String {
    crate::env("SHARES_DIR").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| "/shares".into())
}

pub fn mount_path(name: &str) -> String {
    format!("{}/{name}", shares_dir().trim_end_matches('/'))
}

/// Is `path` on the share mounted at `mount`?
pub fn on_share(path: &str, mount: &str) -> bool {
    path == mount || path.starts_with(&format!("{mount}/"))
}

/// When `path` is under the shares folder: the share's name, if that share isn't mounted here.
pub fn unmounted_share(path: &str) -> Option<String> {
    let dir = shares_dir();
    let rest = path.strip_prefix(&format!("{}/", dir.trim_end_matches('/')))?;
    let name = rest.split('/').next().filter(|n| !n.is_empty())?;
    let mount = mount_path(name);
    let mounts = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
    let mounted = mounts.lines().any(|l| l.split(' ').nth(1) == Some(mount.as_str()));
    (!mounted).then(|| name.to_string())
}

pub fn valid_name(n: &str) -> bool {
    let b = n.as_bytes();
    !b.is_empty() && b.len() <= 32 && b[0].is_ascii_alphanumeric() && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-' || *c == b'_')
}

pub async fn all(db: &SqlitePool) -> sqlx::Result<Vec<Share>> {
    sqlx::query_as("SELECT name, kind, server, path, options, username, password, domain FROM shares ORDER BY name").fetch_all(db).await
}

pub async fn get(db: &SqlitePool, name: &str) -> sqlx::Result<Option<Share>> {
    sqlx::query_as("SELECT name, kind, server, path, options, username, password, domain FROM shares WHERE name = ?").bind(name).fetch_optional(db).await
}

// ------------------------------------------------------------------ playfish-mount client

/// playfish-mount's address, or None when this install doesn't run it.
pub fn mounter_url() -> Option<String> {
    crate::env("MOUNT_URL").ok().map(|u| u.trim().trim_end_matches('/').to_string()).filter(|u| !u.is_empty())
}

fn mounter_key() -> String {
    if let Ok(k) = crate::env("MOUNT_API_KEY")
        && !k.trim().is_empty()
    {
        return k.trim().to_string();
    }
    let path = crate::env("MOUNT_API_KEY_FILE").unwrap_or_else(|_| "/mount-config/api_key".into());
    std::fs::read_to_string(path).map(|k| k.trim().to_string()).unwrap_or_default()
}

async fn call<T: DeserializeOwned>(state: &AppState, method: reqwest::Method, path: &str, body: Option<&impl Serialize>) -> anyhow::Result<T> {
    let Some(base) = mounter_url() else { bail!("playfish-mount isn't set up (BLOFISH_MOUNT_URL)") };
    let mut req = state
        .http
        .request(method, format!("{base}/api/v1{path}"))
        .bearer_auth(mounter_key())
        // Each share can take up to 40 s to give up on a server that doesn't answer.
        .timeout(std::time::Duration::from_secs(300));
    if let Some(b) = body {
        req = req.json(b);
    }
    let resp = req.send().await.map_err(|e| anyhow!("can't reach playfish-mount at {base}: {e}"))?;
    let status = resp.status();
    if !status.is_success() {
        let msg = resp.json::<serde_json::Value>().await.ok().and_then(|v| v["error"].as_str().map(str::to_string));
        bail!("playfish-mount: {}", msg.unwrap_or_else(|| status.to_string()));
    }
    resp.json().await.context("playfish-mount sent something unexpected")
}

/// Hand playfish-mount the full list; it mounts new shares and unmounts removed ones before answering.
pub async fn push(state: &AppState) -> anyhow::Result<Vec<MountStatus>> {
    let shares = all(&state.db).await?;
    call(state, reqwest::Method::PUT, "/shares", Some(&shares)).await
}

pub async fn statuses(state: &AppState) -> anyhow::Result<Vec<MountStatus>> {
    call(state, reqwest::Method::GET, "/shares", None::<&()>).await
}

/// Check every share now, mounting again what's broken.
pub async fn check(state: &AppState) -> anyhow::Result<Vec<MountStatus>> {
    call(state, reqwest::Method::POST, "/check", None::<&()>).await
}

pub async fn test(state: &AppState, share: &Share) -> anyhow::Result<TestOutcome> {
    call(state, reqwest::Method::POST, "/test", Some(share)).await
}

/// At start-up, make sure playfish-mount has the same list as Blofish (it keeps its own copy, which
/// could be missing if its config folder was reset). Retries while playfish-mount is starting.
pub fn sync_at_startup(state: AppState) {
    if mounter_url().is_none() {
        return;
    }
    tokio::spawn(async move {
        for attempt in 0..30 {
            match push(&state).await {
                Ok(st) => {
                    let down: Vec<&str> = st.iter().filter(|s| !s.mounted).map(|s| s.name.as_str()).collect();
                    if !down.is_empty() {
                        tracing::warn!("shares not mounted: {}", down.join(", "));
                    }
                    return;
                }
                Err(e) if attempt == 29 => tracing::warn!("couldn't hand the shares to playfish-mount: {e:#}"),
                Err(_) => tokio::time::sleep(std::time::Duration::from_secs(10)).await,
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        assert!(on_share("/shares/media", "/shares/media"));
        assert!(on_share("/shares/media/Video/Movies", "/shares/media"));
        assert!(!on_share("/shares/media2/Video", "/shares/media"));
        assert!(valid_name("media"));
        assert!(!valid_name("Media"));
        assert!(!valid_name("../x"));
    }
}
