// apps/playfish-server/src/profiles.rs
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Viewer profiles on one sign-in, with PINs and limits.

//! Profiles, like Plex Home: several viewers on one sign-in. The account's main profile
//! manages the others (names, PINs, limits); anyone signed in can switch to a profile, with its
//! PIN if it has one. PINs are 4 digits, kept as a salted hash; five wrong ones lock PIN entry
//! for a minute.

use crate::access::{self, Access};
use crate::api::{CurrentUser, SignedIn, User, session_token};
use crate::db;
use crate::error::{AppError, AppResult, bad};
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use axum_extra::extract::cookie::CookieJar;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub fn routes() -> Router<AppState> {
    Router::new().route("/profiles", get(list).post(create)).route("/profiles/{id}", put(update).delete(remove)).route("/profiles/{id}/switch", post(switch))
}

/// Colours a new profile gets, in turn.
const COLORS: &[&str] = &["#3cc8c0", "#e5a00d", "#e5534b", "#8a63d2", "#3d8bfd", "#4caf50", "#ff7eb6"];

#[derive(Serialize)]
struct Profile {
    id: i64,
    name: String,
    color: String,
    has_pin: bool,
    /// The account's own profile (manages the others; its limits are the account's).
    main: bool,
    /// Limits (the main profile's are the account's, set by a Blofish admin).
    access: Access,
}

#[derive(sqlx::FromRow)]
struct Row {
    id: i64,
    name: String,
    color: String,
    pin_hash: Option<String>,
}

/// The main profile's row, made the first time it's needed.
async fn ensure_main(s: &AppState, u: &User) -> AppResult<()> {
    sqlx::query("INSERT OR IGNORE INTO profiles (id, account_id, name, color, created_at) VALUES (?, ?, ?, ?, ?)")
        .bind(u.account_id)
        .bind(u.account_id)
        .bind(&u.account_name)
        .bind(COLORS[0])
        .bind(db::now())
        .execute(&s.db)
        .await?;
    Ok(())
}

async fn rows(s: &AppState, account: i64) -> AppResult<Vec<Row>> {
    // The main profile first, then the rest as they were made.
    Ok(sqlx::query_as("SELECT id, name, color, pin_hash FROM profiles WHERE account_id = ? ORDER BY id = account_id DESC, created_at, id")
        .bind(account)
        .fetch_all(&s.db)
        .await?)
}

async fn list(State(s): State<AppState>, SignedIn(u): SignedIn) -> AppResult<Json<Vec<Profile>>> {
    ensure_main(&s, &u).await?;
    let mut out = vec![];
    for r in rows(&s, u.account_id).await? {
        let main = r.id == u.account_id;
        let access = if main { access::of(&s.db, u.account_id, &u.account_role).await? } else { access::of(&s.db, r.id, "user").await? };
        out.push(Profile { has_pin: r.pin_hash.is_some(), main, access, id: r.id, name: r.name, color: r.color });
    }
    Ok(Json(out))
}

/// Only the main profile manages profiles.
fn manager(u: &User) -> AppResult<()> {
    if u.main { Ok(()) } else { Err(AppError::Forbidden) }
}

#[derive(Deserialize)]
struct NewProfile {
    name: String,
    /// Limits for it (e.g. a kids' profile).
    #[serde(default)]
    access: Option<Access>,
}

async fn create(State(s): State<AppState>, CurrentUser(u): CurrentUser, jar: CookieJar, Json(b): Json<NewProfile>) -> AppResult<Json<Vec<Profile>>> {
    manager(&u)?;
    ensure_main(&s, &u).await?;
    let name = b.name.trim();
    if name.is_empty() || name.chars().count() > 40 {
        return Err(bad("give the profile a name (up to 40 letters)"));
    }
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM profiles WHERE account_id = ?").bind(u.account_id).fetch_one(&s.db).await?;
    if count >= 12 {
        return Err(bad("an account can have up to 12 profiles"));
    }
    // Negative ids: never a Blofish user's.
    let id: i64 = sqlx::query_scalar("SELECT MIN(-1, COALESCE(MIN(id), 0) - 1) FROM profiles").fetch_one(&s.db).await?;
    sqlx::query("INSERT INTO profiles (id, account_id, name, color, created_at) VALUES (?, ?, ?, ?, ?)")
        .bind(id)
        .bind(u.account_id)
        .bind(name)
        .bind(COLORS[(count as usize) % COLORS.len()])
        .bind(db::now())
        .execute(&s.db)
        .await?;
    if let Some(a) = &b.access {
        check_access(a)?;
        access::save(&s.db, id, a).await?;
    }
    // The account now has profiles to pick from: this session stays on the main one.
    if let Some(token) = session_token(&jar).await {
        sqlx::query("UPDATE sessions SET profile_id = ? WHERE token = ? AND profile_id IS NULL").bind(u.account_id).bind(token).execute(&s.db).await?;
    }
    list(State(s), SignedIn(u)).await
}

fn check_access(a: &Access) -> AppResult<()> {
    if !(1..=4).contains(&a.max_level) { Err(bad("the age limit is 1 to 4")) } else { Ok(()) }
}

#[derive(Deserialize)]
struct Update {
    name: Option<String>,
    color: Option<String>,
    /// A new 4-digit PIN; "" removes it.
    pin: Option<String>,
    /// Limits (not for the main profile).
    access: Option<Access>,
}

async fn owned_row(s: &AppState, u: &User, id: i64) -> AppResult<Row> {
    sqlx::query_as("SELECT id, name, color, pin_hash FROM profiles WHERE id = ? AND account_id = ?")
        .bind(id)
        .bind(u.account_id)
        .fetch_optional(&s.db)
        .await?
        .ok_or(AppError::NotFound)
}

async fn update(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path(id): Path<i64>, Json(b): Json<Update>) -> AppResult<Json<Vec<Profile>>> {
    manager(&u)?;
    ensure_main(&s, &u).await?;
    owned_row(&s, &u, id).await?;
    if let Some(name) = b.name.as_deref().map(str::trim) {
        if name.is_empty() || name.chars().count() > 40 {
            return Err(bad("give the profile a name (up to 40 letters)"));
        }
        sqlx::query("UPDATE profiles SET name = ? WHERE id = ?").bind(name).bind(id).execute(&s.db).await?;
    }
    if let Some(color) = &b.color {
        if !(color.len() == 7 && color.starts_with('#') && color[1..].chars().all(|c| c.is_ascii_hexdigit())) {
            return Err(bad("a colour is #rrggbb"));
        }
        sqlx::query("UPDATE profiles SET color = ? WHERE id = ?").bind(color).bind(id).execute(&s.db).await?;
    }
    if let Some(pin) = &b.pin {
        let hash = if pin.is_empty() {
            None
        } else if pin.len() == 4 && pin.chars().all(|c| c.is_ascii_digit()) {
            Some(hash_pin(pin))
        } else {
            return Err(bad("a PIN is 4 digits"));
        };
        sqlx::query("UPDATE profiles SET pin_hash = ? WHERE id = ?").bind(hash).bind(id).execute(&s.db).await?;
    }
    if let Some(a) = &b.access {
        if id == u.account_id {
            return Err(bad("the main profile's limits are the account's, set by a Blofish admin in Playfish's Users page"));
        }
        check_access(a)?;
        access::save(&s.db, id, a).await?;
    }
    list(State(s), SignedIn(u)).await
}

async fn remove(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path(id): Path<i64>) -> AppResult<Json<Vec<Profile>>> {
    manager(&u)?;
    owned_row(&s, &u, id).await?;
    if id == u.account_id {
        return Err(bad("the main profile can't be deleted"));
    }
    let mut tx = s.db.begin().await?;
    for table in ["progress", "ratings", "watchlist", "playlists", "prefs", "access"] {
        sqlx::query(&format!("DELETE FROM {table} WHERE user_id = ?")).bind(id).execute(&mut *tx).await?;
    }
    sqlx::query("UPDATE sessions SET profile_id = NULL WHERE profile_id = ?").bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM profiles WHERE id = ?").bind(id).execute(&mut *tx).await?;
    tx.commit().await?;
    list(State(s), SignedIn(u)).await
}

#[derive(Deserialize)]
struct Switch {
    #[serde(default)]
    pin: String,
}

/// Wrong PINs per account: (count, since).
static TRIES: Mutex<Option<HashMap<i64, (u32, Instant)>>> = Mutex::new(None);
const MAX_TRIES: u32 = 5;
const LOCKED_FOR: Duration = Duration::from_secs(60);

fn locked(account: i64) -> bool {
    let mut t = TRIES.lock().unwrap();
    let t = t.get_or_insert_with(HashMap::new);
    match t.get(&account) {
        Some((n, since)) if *n >= MAX_TRIES && since.elapsed() < LOCKED_FOR => true,
        Some((_, since)) if since.elapsed() >= LOCKED_FOR => {
            t.remove(&account);
            false
        }
        _ => false,
    }
}

fn wrong_pin(account: i64) {
    let mut t = TRIES.lock().unwrap();
    let e = t.get_or_insert_with(HashMap::new).entry(account).or_insert((0, Instant::now()));
    e.0 += 1;
    e.1 = Instant::now();
}

/// Watches as another profile of the account signed in (with its PIN, if it has one).
async fn switch(State(s): State<AppState>, SignedIn(u): SignedIn, jar: CookieJar, Path(id): Path<i64>, Json(b): Json<Switch>) -> AppResult<StatusCode> {
    ensure_main(&s, &u).await?;
    let row = owned_row(&s, &u, id).await?;
    if let Some(hash) = &row.pin_hash {
        if locked(u.account_id) {
            return Err(bad("too many wrong PINs: try again in a minute"));
        }
        if !pin_matches(&b.pin, hash) {
            wrong_pin(u.account_id);
            return Err(bad("wrong PIN"));
        }
    }
    let token = session_token(&jar).await.ok_or(AppError::Unauthorized)?;
    sqlx::query("UPDATE sessions SET profile_id = ? WHERE token = ?").bind(id).bind(token).execute(&s.db).await?;
    Ok(StatusCode::NO_CONTENT)
}

fn hash_pin(pin: &str) -> String {
    let mut salt = [0u8; 8];
    rand::rngs::OsRng.fill_bytes(&mut salt);
    let salt: String = salt.iter().map(|b| format!("{b:02x}")).collect();
    format!("{salt}${}", digest(&salt, pin))
}

fn digest(salt: &str, pin: &str) -> String {
    Sha256::digest(format!("{salt}{pin}").as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

fn pin_matches(pin: &str, stored: &str) -> bool {
    stored.split_once('$').is_some_and(|(salt, hash)| digest(salt, pin) == hash)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins() {
        let h = hash_pin("1234");
        assert!(pin_matches("1234", &h));
        assert!(!pin_matches("1235", &h) && !pin_matches("", &h));
        assert_ne!(hash_pin("1234"), h, "salted");
    }

    #[test]
    fn lockout() {
        let acct = 987654;
        assert!(!locked(acct));
        for _ in 0..MAX_TRIES {
            wrong_pin(acct);
        }
        assert!(locked(acct));
    }
}
