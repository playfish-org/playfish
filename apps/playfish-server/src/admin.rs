// apps/playfish-server/src/admin.rs
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Admin API: people and their limits, library settings, transcoder settings and current streams.

//! Admin pages' API: accounts (made, renamed, given a new password or role, deleted) and what
//! each may watch, who may watch each library and whether it's
//! on Home, the transcoder's settings, and what's playing now.

use crate::access::{self, Access};
use crate::accounts;
use crate::api::{CurrentUser, User};
use crate::error::{AppError, AppResult, bad};
use crate::libraries::{self, LibrarySettings};
use crate::state::{AppState, PRESETS, Transcoder};
use axum::extract::{Path, State};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/admin/users", get(users).post(add_user))
        .route("/admin/users/{id}", put(edit_user).delete(remove_user))
        .route("/admin/users/{id}/access", put(set_access))
        .route("/admin/libraries", get(library_settings))
        .route("/admin/libraries/{id}", put(set_library))
        .route("/admin/transcoder", get(transcoder).put(set_transcoder))
        .route("/admin/playing", get(playing))
        .route("/admin/playing/{key}/stop", post(stop))
}

fn admin(u: &User) -> AppResult<()> {
    if u.role == "admin" { Ok(()) } else { Err(AppError::Forbidden) }
}

#[derive(Serialize, sqlx::FromRow)]
struct Person {
    user_id: i64,
    username: String,
    role: String,
    first_seen: String,
    last_seen: String,
    /// Has a Playfish password (people from before Playfish had accounts get theirs, their
    /// Blofish one, the next time they sign in).
    has_password: bool,
    /// Explore and Downloads (with a Blofish). Admins have both on their main profile anyway.
    explore: bool,
    downloads: bool,
    #[sqlx(skip)]
    access: Access,
    /// Libraries kept to other people (in the libraries' settings).
    #[sqlx(skip)]
    blocked: Vec<i64>,
}

async fn users(State(s): State<AppState>, CurrentUser(u): CurrentUser) -> AppResult<Json<Vec<Person>>> {
    admin(&u)?;
    let mut people: Vec<Person> = sqlx::query_as(
        "SELECT user_id, username, role, first_seen, last_seen, password_hash IS NOT NULL AS has_password, explore != 0 AS explore, downloads != 0 AS downloads
         FROM people ORDER BY username COLLATE NOCASE",
    )
    .fetch_all(&s.db)
    .await?;
    for p in &mut people {
        p.access = access::of(&s.db, p.user_id, &p.role).await?;
        p.blocked = access::blocked(&s.db, p.user_id, &p.role).await?;
    }
    Ok(Json(people))
}

async fn set_access(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path(id): Path<i64>, Json(b): Json<Access>) -> AppResult<Json<Access>> {
    admin(&u)?;
    if !(1..=4).contains(&b.max_level) {
        return Err(bad("the age limit is 1 to 4"));
    }
    let role: Option<String> = sqlx::query_scalar("SELECT role FROM people WHERE user_id = ?").bind(id).fetch_optional(&s.db).await?;
    match role.as_deref() {
        None => return Err(AppError::NotFound),
        Some("admin") => return Err(bad("admins can watch everything; make them a user to set limits")),
        _ => {}
    }
    access::save(&s.db, id, &b).await?;
    Ok(Json(b))
}

#[derive(Deserialize)]
struct NewUser {
    username: String,
    password: String,
    #[serde(default = "user_role")]
    role: String,
}

fn user_role() -> String {
    "user".into()
}

async fn add_user(State(s): State<AppState>, CurrentUser(u): CurrentUser, Json(b): Json<NewUser>) -> AppResult<Json<Vec<Person>>> {
    admin(&u)?;
    let a = accounts::create(&s.db, &b.username, &b.password, &b.role).await?;
    tracing::info!("{} made an account for {} ({})", u.account_name, a.username, a.role);
    users(State(s), CurrentUser(u)).await
}

#[derive(Deserialize)]
struct EditUser {
    username: Option<String>,
    role: Option<String>,
    password: Option<String>,
    explore: Option<bool>,
    downloads: Option<bool>,
}

async fn edit_user(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path(id): Path<i64>, Json(b): Json<EditUser>) -> AppResult<Json<Vec<Person>>> {
    admin(&u)?;
    let role: String = sqlx::query_scalar("SELECT role FROM people WHERE user_id = ?").bind(id).fetch_optional(&s.db).await?.ok_or(AppError::NotFound)?;
    if let Some(name) = &b.username {
        let name = accounts::check_username(name)?;
        let taken: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM people WHERE username = ? COLLATE NOCASE AND user_id != ?)")
            .bind(name)
            .bind(id)
            .fetch_one(&s.db)
            .await?;
        if taken {
            return Err(bad(format!("there's already someone called {name}")));
        }
        sqlx::query("UPDATE people SET username = ? WHERE user_id = ?").bind(name).bind(id).execute(&s.db).await?;
    }
    if let Some(new) = &b.role {
        if !matches!(new.as_str(), "admin" | "user") {
            return Err(bad("the role is admin or user"));
        }
        if role == "admin" && new == "user" && accounts::admins(&s.db).await? <= 1 {
            return Err(bad("Playfish needs an admin: make someone else one first"));
        }
        sqlx::query("UPDATE people SET role = ? WHERE user_id = ?").bind(new).bind(id).execute(&s.db).await?;
    }
    if let Some(on) = b.explore {
        sqlx::query("UPDATE people SET explore = ? WHERE user_id = ?").bind(on).bind(id).execute(&s.db).await?;
    }
    if let Some(on) = b.downloads {
        sqlx::query("UPDATE people SET downloads = ? WHERE user_id = ?").bind(on).bind(id).execute(&s.db).await?;
    }
    if let Some(p) = &b.password {
        accounts::set_password(&s.db, id, p).await?;
        // (Signed out everywhere else: whoever knew the old one.)
        sqlx::query("DELETE FROM sessions WHERE user_id = ? AND user_id != ?").bind(id).bind(u.account_id).execute(&s.db).await?;
    }
    users(State(s), CurrentUser(u)).await
}

async fn remove_user(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path(id): Path<i64>) -> AppResult<Json<Vec<Person>>> {
    admin(&u)?;
    if id == u.account_id {
        return Err(bad("you can't delete your own account"));
    }
    let name: String = sqlx::query_scalar("SELECT username FROM people WHERE user_id = ?").bind(id).fetch_optional(&s.db).await?.ok_or(AppError::NotFound)?;
    accounts::delete(&s.db, id).await?;
    tracing::info!("{} deleted {name}'s account", u.account_name);
    users(State(s), CurrentUser(u)).await
}

/// Every library's settings (those not set yet: everyone, on Home).
async fn library_settings(State(s): State<AppState>, CurrentUser(u): CurrentUser) -> AppResult<Json<Vec<LibrarySettings>>> {
    admin(&u)?;
    let set = libraries::all(&s.db).await?;
    let snap = s.snapshot().await;
    Ok(Json(snap.libraries.iter().map(|l| set.iter().find(|x| x.library_id == l.id).cloned().unwrap_or_else(|| LibrarySettings::everyone(l.id))).collect()))
}

async fn set_library(
    State(s): State<AppState>,
    CurrentUser(u): CurrentUser,
    Path(id): Path<i64>,
    Json(mut b): Json<LibrarySettings>,
) -> AppResult<Json<LibrarySettings>> {
    admin(&u)?;
    if !s.snapshot().await.libraries.iter().any(|l| l.id == id) {
        return Err(AppError::NotFound);
    }
    b.library_id = id;
    if let Some(users) = &mut b.users {
        users.sort_unstable();
        users.dedup();
    }
    libraries::save(&s.db, &b).await?;
    Ok(Json(b))
}

async fn transcoder(State(s): State<AppState>, CurrentUser(u): CurrentUser) -> AppResult<Json<Transcoder>> {
    admin(&u)?;
    Ok(Json(s.transcoder().await))
}

async fn set_transcoder(State(s): State<AppState>, CurrentUser(u): CurrentUser, Json(b): Json<Transcoder>) -> AppResult<Json<Transcoder>> {
    admin(&u)?;
    if !PRESETS.contains(&b.preset.as_str()) {
        return Err(bad(format!("the speed is one of {}", PRESETS.join(", "))));
    }
    if !(16..=30).contains(&b.crf) {
        return Err(bad("the quality (CRF) is 16 to 30"));
    }
    if !(1..=30).contains(&b.ahead_minutes) {
        return Err(bad("converting ahead is 1 to 30 minutes"));
    }
    s.set_transcoder(b.clone()).await.map_err(AppError::Internal)?;
    Ok(Json(b))
}

#[derive(Serialize)]
struct Server {
    /// Load average over 1, 5 and 15 minutes, and CPUs (load / CPUs ≈ how busy).
    load: [f64; 3],
    cpus: usize,
    /// Video conversions running, and the limit (0: none).
    conversions: usize,
    max_conversions: u32,
    /// What conversions run on: "CPU" or a GPU.
    converting_on: String,
}

#[derive(Serialize)]
struct NowPlaying {
    streams: Vec<crate::playing::Stream>,
    server: Server,
}

fn load_average() -> [f64; 3] {
    let text = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
    let mut it = text.split_whitespace().map(|x| x.parse().unwrap_or(0.0));
    [it.next().unwrap_or(0.0), it.next().unwrap_or(0.0), it.next().unwrap_or(0.0)]
}

async fn playing(State(s): State<AppState>, CurrentUser(u): CurrentUser) -> AppResult<Json<NowPlaying>> {
    admin(&u)?;
    let accel = s.accel().await;
    Ok(Json(NowPlaying {
        streams: s.playing.list(),
        server: Server {
            load: load_average(),
            cpus: std::thread::available_parallelism().map_or(1, |n| n.get()),
            conversions: s.transcodes.converting(None),
            max_conversions: s.transcoder().await.max_conversions,
            converting_on: accel.map_or("CPU".to_string(), |a| a.kind.label().to_string()),
        },
    }))
}

async fn stop(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path(key): Path<String>) -> AppResult<Json<NowPlaying>> {
    admin(&u)?;
    if let Some(st) = s.playing.stop(&key, &format!("{} stopped this", u.username)) {
        tracing::info!("{} stopped {}'s stream of {} {}", u.username, st.username, st.kind, st.item_id);
        if let Some(session) = st.session {
            s.transcodes.stop(&session).await;
        }
    }
    playing(State(s), CurrentUser(u)).await
}
