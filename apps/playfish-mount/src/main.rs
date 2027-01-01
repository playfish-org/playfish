// apps/playfish-mount/src/main.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Small HTTP service that keeps NFS and SMB shares mounted for Blofish.

//! playfish-mount: mounts NFS and SMB shares for Blofish.
//!
//! Blofish itself runs without privileges; this small service is the only part allowed to mount.
//! It has no web interface and no published ports: Blofish tells it over the compose network which
//! shares to keep mounted (each at `/shares/<name>`), and Docker's mount propagation makes those
//! mounts appear in the Blofish and torrent containers too.
//!
//! The shares are kept in `/config/shares.json`, so they are mounted again when the container
//! starts, before Blofish and the torrent client do. Every 30 seconds each share is checked and
//! remounted if it has gone missing or stale.
//!
//! API (all but /health need `Authorization: Bearer <key>`; the key is created in
//! `/config/api_key` and read from there by Blofish):
//! - `GET  /api/v1/health`
//! - `GET  /api/v1/shares`       the status of each share, as of the last check
//! - `PUT  /api/v1/shares`       `[Share]`: the shares to keep mounted; mounts/unmounts now, returns statuses
//! - `POST /api/v1/check`        check (and repair) every share now, returns statuses
//! - `POST /api/v1/test`         `Share`: mount it somewhere private, list it, unmount

mod share;

use anyhow::Context;
use axum::extract::{Request, State};
use axum::http::{StatusCode, header::AUTHORIZATION};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Serialize;
use share::{Owner, Share, Status};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;
use tracing::{info, warn};

struct App {
    key: String,
    shares_dir: PathBuf,
    config_dir: PathBuf,
    scratch: PathBuf,
    owner: Owner,
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    shares: Vec<Share>,
    /// What each mount was made with, to notice when a share's settings change.
    applied: HashMap<String, String>,
    statuses: Vec<Status>,
}

/// `name` (BLOFISH_…), or its PLAYFISH_… spelling (as playfish-mount), or its ARGUS_… one from
/// before the rename.
fn env(name: &str) -> Option<String> {
    let names = [name.replacen("BLOFISH_", "PLAYFISH_", 1), name.to_string(), name.replacen("BLOFISH_", "ARGUS_", 1)];
    names.iter().find_map(|n| std::env::var(n).ok()).filter(|v| !v.trim().is_empty())
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stdout()))
        .init();

    let config_dir = PathBuf::from(env("BLOFISH_MOUNT_CONFIG").unwrap_or_else(|| "/config".into()));
    let shares_dir = PathBuf::from(env("BLOFISH_SHARES_DIR").unwrap_or_else(|| "/shares".into()));
    let scratch = PathBuf::from(env("BLOFISH_MOUNT_RUN").unwrap_or_else(|| "/run/playfish-mount".into()));
    let owner = Owner {
        uid: env("BLOFISH_PUID").map(|v| v.parse()).transpose().context("BLOFISH_PUID must be a number")?.unwrap_or(99),
        gid: env("BLOFISH_PGID").map(|v| v.parse()).transpose().context("BLOFISH_PGID must be a number")?.unwrap_or(100),
    };
    for d in [&config_dir, &shares_dir, &scratch] {
        std::fs::create_dir_all(d).with_context(|| format!("creating {}", d.display()))?;
    }
    let _ = std::fs::remove_file(scratch.join("ready"));
    let key = match env("BLOFISH_MOUNT_API_KEY") {
        Some(k) => k,
        None => load_or_create_key(&config_dir)?,
    };
    let shares: Vec<Share> = match std::fs::read_to_string(config_dir.join("shares.json")) {
        Ok(t) => serde_json::from_str(&t).context("reading shares.json")?,
        Err(_) => Vec::new(),
    };
    let bind = env("BLOFISH_MOUNT_BIND").unwrap_or_else(|| "0.0.0.0:9092".into());
    let app = Arc::new(App { key, shares_dir, config_dir, scratch, owner, inner: Mutex::new(Inner { shares, ..Default::default() }) });

    // Mount everything before saying we're ready, so the other containers start with their shares.
    {
        let mut inner = app.inner.lock().await;
        reconcile(&app, &mut inner).await;
    }
    std::fs::write(app.scratch.join("ready"), b"")?;
    info!(shares = %app.shares_dir.display(), "ready");

    let bg = app.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(30)).await;
            let mut inner = bg.inner.lock().await;
            reconcile(&bg, &mut inner).await;
        }
    });

    let protected = Router::new()
        .route("/shares", get(list).put(replace))
        .route("/check", post(check_now))
        .route("/test", post(test))
        .layer(middleware::from_fn_with_state(app.clone(), auth));
    let router = Router::new()
        .nest("/api/v1", Router::new().route("/health", get(|| async { Json(serde_json::json!({ "version": env!("CARGO_PKG_VERSION") })) })).merge(protected))
        .with_state(app);
    let listener = tokio::net::TcpListener::bind(&bind).await.with_context(|| format!("binding {bind}"))?;
    info!("listening on {bind}");
    axum::serve(listener, router).with_graceful_shutdown(shutdown()).await?;
    Ok(())
}

async fn shutdown() {
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("signal handler");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {},
        _ = term.recv() => {},
    }
    // Mounts stay: they live on in the host's mount namespace, so Blofish keeps its files while
    // this container restarts.
}

fn load_or_create_key(dir: &Path) -> anyhow::Result<String> {
    let path = dir.join("api_key");
    if let Ok(k) = std::fs::read_to_string(&path)
        && !k.trim().is_empty()
    {
        return Ok(k.trim().to_string());
    }
    let bytes: [u8; 32] = rand::random();
    let key: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    std::fs::write(&path, format!("{key}\n")).with_context(|| format!("writing {}", path.display()))?;
    // Blofish (another user) reads it through a read-only mount of this folder.
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644));
    info!(path = %path.display(), "created a new API key");
    Ok(key)
}

// ------------------------------------------------------------------ reconcile

/// Mount what should be mounted (remounting broken or changed mounts) and unmount the rest.
async fn reconcile(app: &App, inner: &mut Inner) {
    let mut statuses = Vec::new();
    for share in inner.shares.clone() {
        let target = app.shares_dir.join(&share.name);
        let fp = share.fingerprint();
        let mut status = Status { name: share.name.clone(), mounted: false, source: share.source(), error: None, total_bytes: None, free_bytes: None };
        if let Some(m) = share::mount_at(&target) {
            // A mount we didn't make in this run (we restarted) is adopted if it's the same share.
            let same = share.is_mounted_as(&m) && inner.applied.get(&share.name).is_none_or(|f| *f == fp);
            if same {
                match share::check(&target).await {
                    Ok((total, free)) => {
                        inner.applied.insert(share.name.clone(), fp);
                        statuses.push(Status { mounted: true, total_bytes: Some(total), free_bytes: Some(free), ..status });
                        continue;
                    }
                    Err(e) => warn!(share = share.name, "not working ({e}); mounting it again"),
                }
            } else {
                info!(share = share.name, "settings changed; mounting it again");
            }
            if let Err(e) = share::unmount(&target).await {
                warn!(share = share.name, "unmount failed: {e}");
            }
            inner.applied.remove(&share.name);
        }
        if let Err(e) = mountpoint(&target) {
            status.error = Some(format!("couldn't create {}: {e}", target.display()));
            statuses.push(status);
            continue;
        }
        match share::mount(&share, &target, &app.owner, &app.scratch).await {
            Ok(()) => match share::check(&target).await {
                Ok((total, free)) => {
                    info!(share = share.name, source = status.source, "mounted");
                    inner.applied.insert(share.name.clone(), fp);
                    status.mounted = true;
                    status.total_bytes = Some(total);
                    status.free_bytes = Some(free);
                }
                Err(e) => {
                    inner.applied.insert(share.name.clone(), fp);
                    status.mounted = true;
                    status.error = Some(e);
                }
            },
            Err(e) => {
                // Logged once per change of message, not every 30 s.
                let prev = inner.statuses.iter().find(|s| s.name == share.name).and_then(|s| s.error.clone());
                if prev.as_deref() != Some(e.as_str()) {
                    warn!(share = share.name, source = status.source, "mount failed: {e}");
                }
                status.error = Some(e);
            }
        }
        statuses.push(status);
    }

    // Anything else under the shares folder is a share that was removed.
    let wanted: Vec<PathBuf> = inner.shares.iter().map(|s| app.shares_dir.join(&s.name)).collect();
    for m in share::mounts() {
        if m.target.parent() == Some(app.shares_dir.as_path()) && !wanted.contains(&m.target) {
            info!(target = %m.target.display(), "unmounting a removed share");
            if let Err(e) = share::unmount(&m.target).await {
                warn!(target = %m.target.display(), "unmount failed: {e}");
            }
        }
    }
    if let Ok(rd) = std::fs::read_dir(&app.shares_dir) {
        for e in rd.flatten() {
            let p = e.path();
            if !wanted.contains(&p) && share::mount_at(&p).is_none() {
                let _ = std::fs::remove_dir(&p); // only if empty
            }
        }
    }
    inner.applied.retain(|n, _| inner.shares.iter().any(|s| &s.name == n));
    inner.statuses = statuses;
}

/// An empty folder owned by root that nobody else can write to: while the share isn't mounted,
/// nothing can be written to the container's disk by mistake, and paths on the share don't exist
/// (so a library scan skips it instead of thinking the files were deleted).
fn mountpoint(target: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    match std::fs::DirBuilder::new().mode(0o555).create(target) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            if share::mount_at(target).is_none() {
                let _ = std::fs::set_permissions(target, std::fs::Permissions::from_mode(0o555));
            }
            Ok(())
        }
        Err(e) => Err(e),
    }
}

// ------------------------------------------------------------------ API

struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(serde_json::json!({ "error": self.1 }))).into_response()
    }
}

async fn auth(State(app): State<Arc<App>>, req: Request, next: Next) -> Result<Response, ApiError> {
    use subtle::ConstantTimeEq;
    let token = req.headers().get(AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer ")).unwrap_or("");
    if !bool::from(token.trim().as_bytes().ct_eq(app.key.as_bytes())) {
        return Err(ApiError(StatusCode::UNAUTHORIZED, "wrong or missing API key".into()));
    }
    Ok(next.run(req).await)
}

async fn list(State(app): State<Arc<App>>) -> Json<Vec<Status>> {
    Json(app.inner.lock().await.statuses.clone())
}

async fn check_now(State(app): State<Arc<App>>) -> Json<Vec<Status>> {
    let mut inner = app.inner.lock().await;
    reconcile(&app, &mut inner).await;
    Json(inner.statuses.clone())
}

async fn replace(State(app): State<Arc<App>>, Json(shares): Json<Vec<Share>>) -> Result<Json<Vec<Status>>, ApiError> {
    for s in &shares {
        s.validate().map_err(|e| ApiError(StatusCode::BAD_REQUEST, e))?;
    }
    let mut names: Vec<&str> = shares.iter().map(|s| s.name.as_str()).collect();
    names.sort();
    if names.windows(2).any(|w| w[0] == w[1]) {
        return Err(ApiError(StatusCode::BAD_REQUEST, "two shares have the same name".into()));
    }
    let mut inner = app.inner.lock().await;
    if inner.shares != shares {
        save(&app.config_dir, &shares).map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("saving shares.json: {e:#}")))?;
        inner.shares = shares;
    }
    reconcile(&app, &mut inner).await;
    Ok(Json(inner.statuses.clone()))
}

fn save(dir: &Path, shares: &[Share]) -> anyhow::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let tmp = dir.join("shares.json.tmp");
    let _ = std::fs::remove_file(&tmp);
    // Holds SMB passwords: readable by root only.
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
    f.write_all(serde_json::to_string_pretty(shares)?.as_bytes())?;
    f.sync_all()?;
    std::fs::rename(&tmp, dir.join("shares.json"))?;
    Ok(())
}

#[derive(Serialize)]
struct TestResult {
    ok: bool,
    message: String,
    /// Top-level folders and files, folders first.
    entries: Vec<String>,
    total_bytes: Option<u64>,
    free_bytes: Option<u64>,
}

async fn test(State(app): State<Arc<App>>, Json(share): Json<Share>) -> Result<Json<TestResult>, ApiError> {
    share.validate().map_err(|e| ApiError(StatusCode::BAD_REQUEST, e))?;
    let fail = |message: String| Json(TestResult { ok: false, message, entries: vec![], total_bytes: None, free_bytes: None });
    // Mounted outside the shares folder, so the test never shows up in the other containers.
    let target = app.scratch.join(format!("test-{:016x}", rand::random::<u64>()));
    if let Err(e) = std::fs::create_dir(&target) {
        return Ok(fail(format!("couldn't create a test folder: {e}")));
    }
    let res = match share::mount(&share, &target, &app.owner, &app.scratch).await {
        Err(e) => fail(e),
        Ok(()) => {
            let checked = share::check(&target).await;
            let peeked = tokio::task::spawn_blocking({
                let t = target.clone();
                move || share::peek(&t, 12)
            })
            .await;
            let _ = share::unmount(&target).await;
            match (checked, peeked) {
                (Err(e), _) => fail(format!("mounted, but it can't be read: {e}")),
                (_, Ok(Err(e))) => fail(format!("mounted, but it can't be read: {e}")),
                (_, Err(e)) => fail(e.to_string()),
                (Ok((total, free)), Ok(Ok((entries, count)))) => Json(TestResult {
                    ok: true,
                    message: format!("Connected. {count} item{} at the top level.", if count == 1 { "" } else { "s" }),
                    entries,
                    total_bytes: Some(total),
                    free_bytes: Some(free),
                }),
            }
        }
    };
    let _ = std::fs::remove_dir(&target);
    Ok(res)
}
