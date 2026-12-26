// apps/playfish-server/src/admin.rs
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Admin API: people and their limits, transcoder settings and current streams.

//! Admin pages' API: people and what they may watch, the transcoder's settings, and what's
//! playing now.

use crate::access::{self, Access};
use crate::api::{CurrentUser, User};
use crate::error::{AppError, AppResult, bad};
use crate::state::{AppState, PRESETS, Transcoder};
use axum::extract::{Path, State};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Serialize;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/admin/users", get(users))
        .route("/admin/users/{id}/access", put(set_access))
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
    #[sqlx(skip)]
    access: Access,
}

async fn users(State(s): State<AppState>, CurrentUser(u): CurrentUser) -> AppResult<Json<Vec<Person>>> {
    admin(&u)?;
    let mut people: Vec<Person> =
        sqlx::query_as("SELECT user_id, username, role, first_seen, last_seen FROM people ORDER BY username COLLATE NOCASE").fetch_all(&s.db).await?;
    for p in &mut people {
        p.access = access::of(&s.db, p.user_id, &p.role).await?;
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
        Some("admin") => return Err(bad("admins can watch everything; make them a user in Blofish to set limits")),
        _ => {}
    }
    access::save(&s.db, id, &b).await?;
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
