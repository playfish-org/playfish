// apps/playfish-server/src/accounts.rs
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Playfish's own accounts: usernames, passwords and roles, and signing in with them.

//! Playfish's accounts (the `people` table): a username, a password and a role (admin or user).
//! The first is made at setup; admins make the rest. They're Playfish's own, not Blofish's.
//!
//! People from before Playfish had accounts signed in with their Blofish account: their row is
//! there, under their Blofish user id, without a password. The first time they sign in, their
//! Blofish password is checked with Blofish once and becomes their Playfish password.

use crate::error::{AppError, AppResult, bad};
use crate::state::AppState;
use argon2::Argon2;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString, rand_core::OsRng};
use sqlx::SqlitePool;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Account {
    pub user_id: i64,
    pub username: String,
    pub role: String,
}

pub fn hash_password(password: &str) -> AppResult<String> {
    if password.chars().count() < 6 {
        return Err(bad("a password is at least 6 characters"));
    }
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default().hash_password(password.as_bytes(), &salt).map(|h| h.to_string()).map_err(|e| AppError::Internal(anyhow::anyhow!("hash: {e}")))
}

fn verify_password(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash).map(|h| Argon2::default().verify_password(password.as_bytes(), &h).is_ok()).unwrap_or(false)
}

/// Checks a username: 1 to 40 characters, no spaces at either end.
pub fn check_username(name: &str) -> AppResult<&str> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 40 {
        return Err(bad("a username is 1 to 40 characters"));
    }
    Ok(name)
}

/// Whether anyone can sign in yet (else setup makes the first admin).
pub async fn any(db: &SqlitePool) -> sqlx::Result<bool> {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM people WHERE password_hash IS NOT NULL)").fetch_one(db).await
}

/// Makes an account (or gives a password and role to one from before, of that name).
pub async fn create(db: &SqlitePool, username: &str, password: &str, role: &str) -> AppResult<Account> {
    let username = check_username(username)?;
    if !matches!(role, "admin" | "user") {
        return Err(bad("the role is admin or user"));
    }
    let hash = hash_password(password)?;
    let now = crate::db::now();
    let old: Option<(i64, Option<String>)> =
        sqlx::query_as("SELECT user_id, password_hash FROM people WHERE username = ? COLLATE NOCASE").bind(username).fetch_optional(db).await?;
    let user_id = match old {
        Some((_, Some(_))) => return Err(bad(format!("there's already someone called {username}"))),
        Some((id, None)) => {
            sqlx::query("UPDATE people SET username = ?, role = ?, password_hash = ? WHERE user_id = ?")
                .bind(username)
                .bind(role)
                .bind(&hash)
                .bind(id)
                .execute(db)
                .await?;
            id
        }
        None => {
            // (Above every id there's been: they were Blofish's user ids, and are kept per person.)
            let id: i64 = sqlx::query_scalar("SELECT COALESCE(MAX(user_id), 0) + 1 FROM people").fetch_one(db).await?;
            sqlx::query("INSERT INTO people (user_id, username, role, first_seen, last_seen, password_hash) VALUES (?, ?, ?, ?, ?, ?)")
                .bind(id)
                .bind(username)
                .bind(role)
                .bind(&now)
                .bind(&now)
                .bind(&hash)
                .execute(db)
                .await?;
            id
        }
    };
    Ok(Account { user_id, username: username.to_string(), role: role.to_string() })
}

pub async fn set_password(db: &SqlitePool, user_id: i64, password: &str) -> AppResult<()> {
    let hash = hash_password(password)?;
    sqlx::query("UPDATE people SET password_hash = ? WHERE user_id = ?").bind(hash).bind(user_id).execute(db).await?;
    Ok(())
}

/// Wrong passwords per username: (count, since).
static TRIES: Mutex<Option<HashMap<String, (u32, Instant)>>> = Mutex::new(None);
const MAX_TRIES: u32 = 8;
const LOCKED_FOR: Duration = Duration::from_secs(300);

fn locked(name: &str) -> bool {
    let mut t = TRIES.lock().unwrap();
    let t = t.get_or_insert_with(HashMap::new);
    match t.get(name) {
        Some((n, since)) if *n >= MAX_TRIES && since.elapsed() < LOCKED_FOR => true,
        Some((_, since)) if since.elapsed() >= LOCKED_FOR => {
            t.remove(name);
            false
        }
        _ => false,
    }
}

fn wrong(name: &str) {
    let mut t = TRIES.lock().unwrap();
    let e = t.get_or_insert_with(HashMap::new).entry(name.to_string()).or_insert((0, Instant::now()));
    e.0 += 1;
    e.1 = Instant::now();
}

/// The account for a username and password (None: wrong). Notes the sign-in.
pub async fn sign_in(s: &AppState, username: &str, password: &str) -> AppResult<Option<Account>> {
    let key = username.trim().to_lowercase();
    if locked(&key) {
        return Err(bad("too many wrong passwords: try again in a few minutes"));
    }
    let row: Option<(i64, String, String, Option<String>)> =
        sqlx::query_as("SELECT user_id, username, role, password_hash FROM people WHERE username = ? COLLATE NOCASE")
            .bind(username.trim())
            .fetch_optional(&s.db)
            .await?;
    let ok = match &row {
        Some((_, _, _, Some(hash))) => verify_password(password, hash),
        // From before Playfish had accounts: their Blofish password, once, becomes their Playfish one.
        Some((id, name, _, None)) => match s.blofish().await {
            Some(client) => {
                let theirs = client.login(name, password).await.map_err(|e| AppError::Blofish(format!("{e:#}")))?;
                let same = theirs.is_some_and(|b| b.id == *id);
                if same {
                    set_password(&s.db, *id, password).await?;
                    tracing::info!("{name} has a Playfish password now (their Blofish one)");
                }
                same
            }
            None => false,
        },
        None => {
            // (As long as a real check, so how long it takes doesn't tell who has an account.)
            let _ = hash_password("not anyone's password");
            false
        }
    };
    if !ok {
        wrong(&key);
        return Ok(None);
    }
    let (user_id, username, role, _) = row.expect("checked above");
    sqlx::query("UPDATE people SET last_seen = ? WHERE user_id = ?").bind(crate::db::now()).bind(user_id).execute(&s.db).await?;
    Ok(Some(Account { user_id, username, role }))
}

/// How many admins can sign in (the last one can't be removed or made a user).
pub async fn admins(db: &SqlitePool) -> sqlx::Result<i64> {
    sqlx::query_scalar("SELECT COUNT(*) FROM people WHERE role = 'admin'").fetch_one(db).await
}

/// Deletes an account, its profiles, and everything kept for them.
pub async fn delete(db: &SqlitePool, user_id: i64) -> sqlx::Result<()> {
    let mut tx = db.begin().await?;
    let mut ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM profiles WHERE account_id = ?").bind(user_id).fetch_all(&mut *tx).await?;
    ids.push(user_id);
    for id in ids {
        for table in ["progress", "ratings", "watchlist", "playlists", "prefs", "access"] {
            sqlx::query(&format!("DELETE FROM {table} WHERE user_id = ?")).bind(id).execute(&mut *tx).await?;
        }
    }
    sqlx::query("DELETE FROM profiles WHERE account_id = ?").bind(user_id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM sessions WHERE user_id = ?").bind(user_id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM people WHERE user_id = ?").bind(user_id).execute(&mut *tx).await?;
    tx.commit().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn accounts() {
        let dir = std::env::temp_dir().join(format!("playfish-accounts-{}", std::process::id()));
        let db = crate::db::connect(&dir).await.unwrap();
        assert!(!any(&db).await.unwrap());
        // Someone from before (their Blofish id, no password).
        sqlx::query("INSERT INTO people (user_id, username, role, first_seen, last_seen) VALUES (7, 'Michael', 'admin', 'x', 'x')").execute(&db).await.unwrap();
        assert!(!any(&db).await.unwrap());
        let a = create(&db, "alex", "secret1", "user").await.unwrap();
        assert_eq!(a.user_id, 8, "above every id there's been");
        assert!(create(&db, "ALEX", "secret1", "user").await.is_err(), "names are case-blind");
        assert!(create(&db, "sam", "short", "user").await.is_err());
        // Making "michael" gives the one from before a password, under the same id.
        assert_eq!(create(&db, "michael", "secret2", "admin").await.unwrap().user_id, 7);
        assert!(any(&db).await.unwrap());
        assert_eq!(admins(&db).await.unwrap(), 1);
        delete(&db, 8).await.unwrap();
        assert_eq!(sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM people").fetch_one(&db).await.unwrap(), 1);
        db.close().await;
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn passwords() {
        let h = hash_password("hunter22").unwrap();
        assert!(verify_password("hunter22", &h) && !verify_password("hunter23", &h));
        assert!(check_username("  ").is_err() && check_username(" ok ").unwrap() == "ok");
    }
}
