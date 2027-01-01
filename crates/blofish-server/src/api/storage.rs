// crates/blofish-server/src/api/storage.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// API routes for the NFS/SMB network shares mounted by playfish-mount.

//! Settings → Storage: NFS/SMB shares mounted by playfish-mount.

use crate::auth::Admin;
use crate::db;
use crate::error::{AppError, AppResult, bad};
use crate::state::AppState;
use crate::storage::{self, MountStatus, Share, TestOutcome};
use axum::extract::{Path, State};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/storage", get(overview))
        .route("/storage/check", post(check))
        .route("/storage/test", post(test))
        .route("/storage/shares", post(add))
        .route("/storage/shares/{name}", put(update).delete(remove))
}

#[derive(Serialize)]
struct Storage {
    /// playfish-mount is part of this install.
    available: bool,
    /// Why the shares' state couldn't be read (playfish-mount down, …).
    error: Option<String>,
    shares_dir: String,
    shares: Vec<ShareView>,
}

#[derive(Serialize)]
struct ShareView {
    name: String,
    kind: String,
    server: String,
    path: String,
    options: String,
    username: String,
    domain: String,
    has_password: bool,
    mount_path: String,
    /// None when playfish-mount couldn't be asked.
    status: Option<MountStatus>,
    /// Root folders and the download folder on this share.
    used_by: Vec<String>,
}

async fn used_by(s: &AppState, mount: &str) -> AppResult<Vec<String>> {
    let roots: Vec<String> = sqlx::query_scalar("SELECT path FROM root_folders ORDER BY path").fetch_all(&s.db).await?;
    let mut out: Vec<String> = roots.into_iter().filter(|p| storage::on_share(p, mount)).collect();
    let dl = s.settings().await.download_folder;
    if !dl.trim().is_empty() && storage::on_share(dl.trim().trim_end_matches('/'), mount) {
        out.push(format!("{} (download folder)", dl.trim()));
    }
    Ok(out)
}

async fn view(s: &AppState, statuses: anyhow::Result<Vec<MountStatus>>) -> AppResult<Json<Storage>> {
    let shares = storage::all(&s.db).await?;
    let available = storage::mounter_url().is_some();
    let (statuses, error) = match statuses {
        Ok(st) => (Some(st), None),
        Err(_) if !available => (None, None),
        Err(e) => (None, Some(format!("{e:#}"))),
    };
    let mut out = Vec::new();
    for sh in shares {
        let mount_path = storage::mount_path(&sh.name);
        out.push(ShareView {
            status: statuses
                .as_ref()
                .map(|st| st.iter().find(|x| x.name == sh.name).cloned().unwrap_or_else(|| MountStatus { name: sh.name.clone(), ..Default::default() })),
            used_by: used_by(s, &mount_path).await?,
            mount_path,
            has_password: !sh.password.is_empty(),
            name: sh.name,
            kind: sh.kind,
            server: sh.server,
            path: sh.path,
            options: sh.options,
            username: sh.username,
            domain: sh.domain,
        });
    }
    Ok(Json(Storage { available, error, shares_dir: storage::shares_dir(), shares: out }))
}

async fn overview(State(s): State<AppState>, _a: Admin) -> AppResult<Json<Storage>> {
    let st = storage::statuses(&s).await;
    view(&s, st).await
}

async fn check(State(s): State<AppState>, _a: Admin) -> AppResult<Json<Storage>> {
    let st = storage::check(&s).await;
    view(&s, st).await
}

#[derive(Deserialize)]
struct ShareInput {
    name: String,
    kind: String,
    server: String,
    path: String,
    #[serde(default)]
    options: String,
    #[serde(default)]
    username: String,
    /// Empty when editing: keep the saved password.
    #[serde(default)]
    password: String,
    #[serde(default)]
    domain: String,
}

impl ShareInput {
    fn into_share(self, saved: Option<&Share>) -> AppResult<Share> {
        let name = self.name.trim().to_string();
        if !storage::valid_name(&name) {
            return Err(bad("The name can only have lowercase letters, digits, - and _ (it becomes the folder under /shares)"));
        }
        let kind = self.kind.trim().to_lowercase();
        if kind != "nfs" && kind != "smb" {
            return Err(bad("type must be nfs or smb"));
        }
        let server = self.server.trim().to_string();
        if server.is_empty() {
            return Err(bad("enter the server's name or IP address"));
        }
        let path = self.path.trim().to_string();
        if kind == "nfs" && !path.starts_with('/') {
            return Err(bad("an NFS export starts with /, e.g. /mnt/user/media"));
        }
        if kind == "smb" && path.trim_matches('/').is_empty() {
            return Err(bad("enter the share's name, e.g. media"));
        }
        let username = if kind == "smb" { self.username.trim().to_string() } else { String::new() };
        let password = match (kind.as_str(), self.password.is_empty(), saved) {
            ("nfs", _, _) => String::new(),
            (_, true, Some(old)) if !username.is_empty() => old.password.clone(),
            _ => self.password,
        };
        let domain = if kind == "smb" { self.domain.trim().to_string() } else { String::new() };
        Ok(Share { name, kind, server, path, options: self.options.trim().to_string(), username, password, domain })
    }
}

fn require_mounter() -> AppResult<()> {
    if storage::mounter_url().is_none() {
        return Err(bad("Network shares need the playfish-mount container (see docker-compose.yml)"));
    }
    Ok(())
}

async fn test(State(s): State<AppState>, _a: Admin, Json(b): Json<ShareInput>) -> AppResult<Json<TestOutcome>> {
    require_mounter()?;
    let saved = storage::get(&s.db, b.name.trim()).await?;
    let share = b.into_share(saved.as_ref())?;
    storage::test(&s, &share).await.map(Json).map_err(|e| AppError::Upstream(format!("{e:#}")))
}

async fn add(State(s): State<AppState>, _a: Admin, Json(b): Json<ShareInput>) -> AppResult<Json<Storage>> {
    require_mounter()?;
    let sh = b.into_share(None)?;
    if storage::get(&s.db, &sh.name).await?.is_some() {
        return Err(bad(format!("there's already a share called {}", sh.name)));
    }
    sqlx::query("INSERT INTO shares (name, kind, server, path, options, username, password, domain, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)")
        .bind(&sh.name)
        .bind(&sh.kind)
        .bind(&sh.server)
        .bind(&sh.path)
        .bind(&sh.options)
        .bind(&sh.username)
        .bind(&sh.password)
        .bind(&sh.domain)
        .bind(db::now())
        .execute(&s.db)
        .await?;
    let st = storage::push(&s).await;
    view(&s, st).await
}

async fn update(State(s): State<AppState>, _a: Admin, Path(name): Path<String>, Json(mut b): Json<ShareInput>) -> AppResult<Json<Storage>> {
    require_mounter()?;
    let saved = storage::get(&s.db, &name).await?.ok_or(AppError::NotFound)?;
    b.name = name;
    let sh = b.into_share(Some(&saved))?;
    sqlx::query("UPDATE shares SET kind = ?, server = ?, path = ?, options = ?, username = ?, password = ?, domain = ? WHERE name = ?")
        .bind(&sh.kind)
        .bind(&sh.server)
        .bind(&sh.path)
        .bind(&sh.options)
        .bind(&sh.username)
        .bind(&sh.password)
        .bind(&sh.domain)
        .bind(&sh.name)
        .execute(&s.db)
        .await?;
    let st = storage::push(&s).await;
    view(&s, st).await
}

async fn remove(State(s): State<AppState>, _a: Admin, Path(name): Path<String>) -> AppResult<Json<Storage>> {
    storage::get(&s.db, &name).await?.ok_or(AppError::NotFound)?;
    let used = used_by(&s, &storage::mount_path(&name)).await?;
    if !used.is_empty() {
        return Err(bad(format!("{} is still used by {}. Remove or change those first.", name, used.join(", "))));
    }
    sqlx::query("DELETE FROM shares WHERE name = ?").bind(&name).execute(&s.db).await?;
    let st = storage::push(&s).await;
    view(&s, st).await
}
