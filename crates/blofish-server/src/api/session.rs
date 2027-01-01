// crates/blofish-server/src/api/session.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// API routes for sign-in, sign-out and first-run setup.

use crate::auth::{self, COOKIE, CurrentUser, User};
use crate::db;
use crate::error::{AppError, AppResult, bad};
use crate::state::AppState;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use axum_extra::extract::cookie::{Cookie, CookieJar};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/auth/status", get(status))
        .route("/me", get(me))
        .route("/auth/setup", post(setup))
        .route("/auth/login", post(login))
        .route("/auth/logout", post(logout))
}

#[derive(Deserialize)]
struct Credentials {
    username: String,
    password: String,
}

async fn user_count(state: &AppState) -> AppResult<i64> {
    Ok(sqlx::query_scalar("SELECT COUNT(*) FROM users").fetch_one(&state.db).await?)
}

async fn status(State(state): State<AppState>, jar: CookieJar) -> AppResult<Json<Value>> {
    let user = match auth::session_token(&jar) {
        Some(t) => auth::user_for_token(&state, &t).await?,
        None => None,
    };
    let s = state.settings().await;
    Ok(Json(
        json!({ "setup_required": user_count(&state).await? == 0, "playfish_url": user.as_ref().map(|_| s.playfish_url.clone()).filter(|u| !u.is_empty()), "user": user, "uncached_image_kinds": crate::libraries::KINDS.iter().filter(|k| !s.caches_images(k)).collect::<Vec<_>>() }),
    ))
}

/// Who the call is for: the signed-in user, or the person a service key acts for (with the role
/// it gives them).
async fn me(auth::CurrentUser(u): auth::CurrentUser) -> Json<User> {
    Json(u)
}

async fn setup(State(state): State<AppState>, jar: CookieJar, Json(c): Json<Credentials>) -> AppResult<(CookieJar, Json<User>)> {
    if user_count(&state).await? > 0 {
        return Err(AppError::Forbidden);
    }
    let user = create_user(&state, &c.username, &c.password, "admin").await?;
    let cookie = auth::create_session(&state, user.id).await?;
    Ok((jar.add(cookie), Json(user)))
}

pub async fn create_user(state: &AppState, username: &str, password: &str, role: &str) -> AppResult<User> {
    let username = username.trim();
    if username.is_empty() || username.len() > 64 {
        return Err(bad("username must be 1-64 characters"));
    }
    if role != "admin" && role != "user" {
        return Err(bad("role must be admin or user"));
    }
    let hash = auth::hash_password(password)?;
    let id = sqlx::query("INSERT INTO users (username, password_hash, role, created_at) VALUES (?,?,?,?)")
        .bind(username)
        .bind(hash)
        .bind(role)
        .bind(db::now())
        .execute(&state.db)
        .await
        .map_err(|e| match AppError::from(e) {
            AppError::Conflict(_) => AppError::Conflict("username is taken".into()),
            other => other,
        })?
        .last_insert_rowid();
    Ok(sqlx::query_as("SELECT id, username, role, created_at FROM users WHERE id = ?").bind(id).fetch_one(&state.db).await?)
}

async fn login(State(state): State<AppState>, jar: CookieJar, Json(c): Json<Credentials>) -> AppResult<(CookieJar, Json<User>)> {
    let row: Option<(i64, String)> =
        sqlx::query_as("SELECT id, password_hash FROM users WHERE username = ?").bind(c.username.trim()).fetch_optional(&state.db).await?;
    let ok = match &row {
        Some((_, hash)) => auth::verify_password(&c.password, hash),
        None => {
            // Spend similar time on unknown users.
            let _ = auth::verify_password(&c.password, "$argon2id$v=19$m=19456,t=2,p=1$c29tZXNhbHQ$2xPnQ0mnbDbZxk8JcLDBsbcDQCJyZbmIwpY4lNPg2Jk");
            false
        }
    };
    if !ok {
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        return Err(AppError::BadRequest("wrong username or password".into()));
    }
    let id = row.unwrap().0;
    sqlx::query("DELETE FROM sessions WHERE expires_at < ?").bind(db::now()).execute(&state.db).await?;
    let cookie = auth::create_session(&state, id).await?;
    let user: User = sqlx::query_as("SELECT id, username, role, created_at FROM users WHERE id = ?").bind(id).fetch_one(&state.db).await?;
    Ok((jar.add(cookie), Json(user)))
}

async fn logout(State(state): State<AppState>, _u: CurrentUser, jar: CookieJar) -> AppResult<(CookieJar, StatusCode)> {
    if let Some(t) = auth::session_token(&jar) {
        sqlx::query("DELETE FROM sessions WHERE token = ?").bind(t).execute(&state.db).await?;
    }
    let jar = jar.remove(Cookie::build(COOKIE).path("/")).remove(Cookie::build(auth::OLD_COOKIE).path("/"));
    Ok((jar, StatusCode::NO_CONTENT))
}
