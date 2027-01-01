// crates/blofish-server/src/auth.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Sessions, password hashing and the user and admin request extractors.

use crate::db;
use crate::error::{AppError, AppResult};
use crate::state::AppState;
use argon2::Argon2;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString, rand_core::OsRng};
use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use rand::RngCore;
use serde::Serialize;

pub const COOKIE: &str = "blofish_session";
/// The cookie's name before the rename, still accepted so nobody is signed out by it.
pub const OLD_COOKIE: &str = "argus_session";

/// The session token from either cookie.
pub fn session_token(jar: &CookieJar) -> Option<String> {
    jar.get(COOKIE).or_else(|| jar.get(OLD_COOKIE)).map(|c| c.value().to_string())
}
const SESSION_DAYS: i64 = 30;

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct User {
    pub id: i64,
    pub username: String,
    pub role: String,
    pub created_at: String,
}

impl User {
    pub fn is_admin(&self) -> bool {
        self.role == "admin"
    }
}

pub fn hash_password(password: &str) -> AppResult<String> {
    if password.len() < 6 {
        return Err(AppError::BadRequest("password must be at least 6 characters".into()));
    }
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default().hash_password(password.as_bytes(), &salt).map(|h| h.to_string()).map_err(|e| AppError::Internal(anyhow::anyhow!("hash: {e}")))
}

pub fn verify_password(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash).map(|h| Argon2::default().verify_password(password.as_bytes(), &h).is_ok()).unwrap_or(false)
}

pub async fn create_session(state: &AppState, user_id: i64) -> AppResult<Cookie<'static>> {
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    sqlx::query("INSERT INTO sessions (token, user_id, created_at, expires_at) VALUES (?, ?, ?, ?)")
        .bind(&token)
        .bind(user_id)
        .bind(db::now())
        .bind(db::from_now(chrono::Duration::days(SESSION_DAYS)))
        .execute(&state.db)
        .await?;
    Ok(Cookie::build((COOKIE, token)).path("/").http_only(true).same_site(SameSite::Lax).max_age(time_days(SESSION_DAYS)).build())
}

fn time_days(d: i64) -> cookie::time::Duration {
    cookie::time::Duration::days(d)
}

pub async fn user_for_token(state: &AppState, token: &str) -> AppResult<Option<User>> {
    Ok(sqlx::query_as::<_, User>(
        "SELECT u.id, u.username, u.role, u.created_at FROM sessions s JOIN users u ON u.id = s.user_id
         WHERE s.token = ? AND s.expires_at > ?",
    )
    .bind(token)
    .bind(db::now())
    .fetch_optional(&state.db)
    .await?)
}

/// Any logged-in user.
pub struct CurrentUser(pub User);
/// A logged-in admin.
pub struct Admin(pub User);

/// An API key from `X-Api-Key: <key>` or `Authorization: Bearer <key>`.
fn api_key(parts: &Parts) -> Option<String> {
    let h = |name| parts.headers.get(name).and_then(|v| v.to_str().ok()).map(str::trim).filter(|v| !v.is_empty());
    h("x-api-key").or_else(|| h("authorization").and_then(|v| v.strip_prefix("Bearer "))).map(str::to_string)
}

/// The address a call came from.
pub fn peer(parts: &Parts) -> Option<std::net::IpAddr> {
    parts.extensions.get::<axum::extract::ConnectInfo<std::net::SocketAddr>>().map(|c| c.0.ip())
}

impl FromRequestParts<AppState> for CurrentUser {
    type Rejection = AppError;
    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        let jar = CookieJar::from_headers(&parts.headers);
        if let Some(token) = session_token(&jar) {
            return user_for_token(state, &token).await?.map(CurrentUser).ok_or(AppError::Unauthorized);
        }
        let key = api_key(parts).ok_or(AppError::Unauthorized)?;
        let found = crate::api_keys::find(&state.db, &key).await?.ok_or(AppError::Unauthorized)?;
        if found.kind == "service" {
            crate::service_from::check(state, peer(parts)).await.map_err(AppError::Refused)?;
        }
        // Checked after the key, so a wrong key is always 401 and a right one learns what it may do.
        if let Some(acting) = crate::api_keys::acting_from(&parts.headers).map_err(|e| AppError::BadRequest(e.into()))? {
            if found.kind != "service" {
                return Err(AppError::BadRequest("this API key only reads the library: acting for people needs a service key".into()));
            }
            // Any route, as that person (admin routes check their role).
            return Ok(CurrentUser(crate::api_keys::acting_user(&state.db, &acting).await?));
        }
        let user = found.user;
        let path = parts.extensions.get::<axum::extract::OriginalUri>().map_or(parts.uri.path(), |u| u.0.path());
        if !crate::api_keys::allowed(&parts.method, path) {
            return Err(AppError::Forbidden);
        }
        Ok(CurrentUser(user))
    }
}

impl FromRequestParts<AppState> for Admin {
    type Rejection = AppError;
    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        let CurrentUser(u) = CurrentUser::from_request_parts(parts, state).await?;
        if u.is_admin() { Ok(Admin(u)) } else { Err(AppError::Forbidden) }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn hash_roundtrip() {
        let h = super::hash_password("hunter22").unwrap();
        assert!(super::verify_password("hunter22", &h));
        assert!(!super::verify_password("hunter23", &h));
    }
}
