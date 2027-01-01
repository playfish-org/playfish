// crates/blofish-server/src/api_keys.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// API keys for other apps such as Playfish: read keys, and service keys that act for people.

//! API keys, for other apps (Playfish). Only a SHA-256 of each key is stored; the key itself is
//! shown once, when it's made. Two kinds:
//!
//! - A read key acts as the admin who made it, but only for reading the library: GET requests
//!   to the paths in `allowed`.
//! - A service key does the same, and also acts for a person the app names (libfish_model's
//!   `acting` headers): then it may call any route, as that person. Each account in the app is
//!   tied to a Blofish user ([`acting_user`]), whose requests and history are theirs.

use crate::auth::User;
use crate::db;
use once_cell::sync::Lazy;
use rand::RngCore;
use regex::Regex;
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;

/// Keys start with this, so they're easy to recognise (and to find if one leaks).
const PREFIX: &str = "bfk_";

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct ApiKey {
    pub id: i64,
    pub name: String,
    /// The key's first characters, e.g. "bfk_3f9a0c1d".
    pub prefix: String,
    /// Who made it; the key acts as them.
    pub username: String,
    /// "read" or "service".
    pub kind: String,
    pub created_at: String,
    pub last_used_at: Option<String>,
}

pub fn hash(key: &str) -> String {
    Sha256::digest(key.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// A new key and the shown part of it.
fn generate() -> (String, String) {
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    let key = format!("{PREFIX}{}", bytes.iter().map(|b| format!("{b:02x}")).collect::<String>());
    let shown = key[..PREFIX.len() + 8].to_string();
    (key, shown)
}

pub async fn list(db: &SqlitePool) -> sqlx::Result<Vec<ApiKey>> {
    sqlx::query_as(
        "SELECT k.id, k.name, k.prefix, u.username, k.kind, k.created_at, k.last_used_at
         FROM api_keys k JOIN users u ON u.id = k.user_id ORDER BY k.created_at",
    )
    .fetch_all(db)
    .await
}

/// Makes a key (kind "read" or "service") for `user_id`; returns it (the only time it can be
/// seen) and its listing.
pub async fn create(db: &SqlitePool, user_id: i64, name: &str, kind: &str) -> sqlx::Result<(String, ApiKey)> {
    let (key, shown) = generate();
    let id: i64 = sqlx::query_scalar("INSERT INTO api_keys (name, key_hash, prefix, user_id, kind, created_at) VALUES (?, ?, ?, ?, ?, ?) RETURNING id")
        .bind(name)
        .bind(hash(&key))
        .bind(&shown)
        .bind(user_id)
        .bind(kind)
        .bind(db::now())
        .fetch_one(db)
        .await?;
    let made = list(db).await?.into_iter().find(|k| k.id == id).ok_or(sqlx::Error::RowNotFound)?;
    Ok((key, made))
}

pub async fn delete(db: &SqlitePool, id: i64) -> sqlx::Result<bool> {
    Ok(sqlx::query("DELETE FROM api_keys WHERE id = ?").bind(id).execute(db).await?.rows_affected() > 0)
}

/// A key in use: who made it (it acts as them unless it names someone), its kind and name.
pub struct Found {
    pub user: User,
    pub kind: String,
    pub name: String,
}

/// The key's maker, kind and name, noting when it was used (at most once a minute).
pub async fn find(db: &SqlitePool, key: &str) -> sqlx::Result<Option<Found>> {
    let h = hash(key.trim());
    let row: Option<(i64, String, String, String, String, String)> =
        sqlx::query_as("SELECT u.id, u.username, u.role, u.created_at, k.kind, k.name FROM api_keys k JOIN users u ON u.id = k.user_id WHERE k.key_hash = ?")
            .bind(&h)
            .fetch_optional(db)
            .await?;
    let found = row.map(|(id, username, role, created_at, kind, name)| Found { user: User { id, username, role, created_at }, kind, name });
    if found.is_some() {
        let minute_ago = db::from_now(chrono::Duration::minutes(-1));
        sqlx::query("UPDATE api_keys SET last_used_at = ? WHERE key_hash = ? AND (last_used_at IS NULL OR last_used_at < ?)")
            .bind(db::now())
            .bind(&h)
            .bind(minute_ago)
            .execute(db)
            .await?;
    }
    Ok(found)
}

/// The person a service key's call is for: their account in the app in front of Blofish.
#[derive(Debug, Clone)]
pub struct Acting {
    pub id: i64,
    pub username: String,
    /// "admin" or "user": what they may do here, whatever their Blofish user's role.
    pub role: String,
}

/// The acting headers of a call (None: it names no one; Err: it names someone badly).
pub fn acting_from(headers: &axum::http::HeaderMap) -> Result<Option<Acting>, &'static str> {
    use libfish_model::{ACTING_ROLE, ACTING_USER, ACTING_USERNAME, decode_name};
    let Some(id) = headers.get(ACTING_USER) else { return Ok(None) };
    let text = |h| headers.get(h).and_then(|v: &axum::http::HeaderValue| v.to_str().ok()).map(str::trim);
    let id: i64 = id.to_str().ok().and_then(|v| v.trim().parse().ok()).ok_or("the acting user's id isn't a number")?;
    let username =
        text(ACTING_USERNAME).and_then(decode_name).map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).ok_or("the acting user has no username")?;
    let role = match text(ACTING_ROLE) {
        Some("admin") => "admin",
        Some("user") => "user",
        _ => return Err("the acting user's role is admin or user"),
    };
    Ok(Some(Acting { id, username, role: role.into() }))
}

/// The Blofish user an account in the app is, tied to it the first time: the user of the same
/// name (unless they're someone else's already), or a new user who can't sign in to Blofish
/// itself. Comes back with the role the app gives them.
pub async fn acting_user(db: &SqlitePool, a: &Acting) -> sqlx::Result<User> {
    let mut user = match tied(db, a.id).await? {
        Some(u) => u,
        None => match tie(db, a).await {
            Ok(u) => u,
            // (Tied at the same moment by another call.)
            Err(e) => tied(db, a.id).await?.ok_or(e)?,
        },
    };
    user.role = a.role.clone();
    Ok(user)
}

async fn tied(db: &SqlitePool, playfish_id: i64) -> sqlx::Result<Option<User>> {
    sqlx::query_as("SELECT id, username, role, created_at FROM users WHERE playfish_id = ?").bind(playfish_id).fetch_optional(db).await
}

async fn tie(db: &SqlitePool, a: &Acting) -> sqlx::Result<User> {
    let same: Option<i64> =
        sqlx::query_scalar("SELECT id FROM users WHERE username = ? COLLATE NOCASE AND playfish_id IS NULL").bind(&a.username).fetch_optional(db).await?;
    if let Some(id) = same {
        sqlx::query("UPDATE users SET playfish_id = ? WHERE id = ?").bind(a.id).bind(id).execute(db).await?;
        tracing::info!("{} in Playfish is Blofish's {} from now on", a.username, a.username);
    } else {
        // The name, or (taken by someone else's) the name marked as Playfish's.
        let mut name = a.username.clone();
        for n in 1.. {
            let taken: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM users WHERE username = ? COLLATE NOCASE)").bind(&name).fetch_one(db).await?;
            if !taken {
                break;
            }
            name = if n == 1 { format!("{} (Playfish)", a.username) } else { format!("{} (Playfish {n})", a.username) };
        }
        // (No password matches "!": they sign in to Playfish, not here.)
        sqlx::query("INSERT INTO users (username, password_hash, role, created_at, playfish_id) VALUES (?, '!', ?, ?, ?)")
            .bind(&name)
            .bind(&a.role)
            .bind(db::now())
            .bind(a.id)
            .execute(db)
            .await?;
        tracing::info!("{} in Playfish has a Blofish user now ({name})", a.username);
    }
    tied(db, a.id).await?.ok_or(sqlx::Error::RowNotFound)
}

/// What a key may do: read the library, its pictures and its changes. Nothing that searches
/// indexers, changes anything or shows settings (which hold other services' passwords).
pub fn allowed(method: &axum::http::Method, path: &str) -> bool {
    static PATHS: Lazy<Regex> = Lazy::new(|| {
        Regex::new(concat!(
            r"^/(?:",
            r"(?:movies|series|artists|authors|books|libraries)",
            r"|(?:movies|series|episodes|artists|albums|authors|books)/\d+",
            r"|(?:albums|books)/\d+/cover",
            r"|movies/\d+/frame",
            r"|(?:movies|series)/\d+/trailer",
            r"|sync|events|img|key",
            r")/?$"
        ))
        .unwrap()
    });
    let path = path.strip_prefix("/api").unwrap_or(path);
    (method == axum::http::Method::GET || method == axum::http::Method::HEAD) && PATHS.is_match(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Method;

    #[test]
    fn keys() {
        let (key, shown) = generate();
        assert!(key.starts_with("bfk_") && key.len() == 68);
        assert!(key.starts_with(&shown) && shown.len() == 12);
        assert_eq!(hash(&key).len(), 64);
        assert_ne!(generate().0, key);
    }

    #[test]
    fn what_keys_may_do() {
        for p in [
            "/api/movies",
            "/movies",
            "/movies/12",
            "/movies/12/trailer",
            "/series/3/trailer",
            "/series/3",
            "/episodes/9",
            "/artists",
            "/albums/4",
            "/albums/4/cover",
            "/authors/2",
            "/books",
            "/books/7",
            "/books/7/cover",
            "/movies/12/frame",
            "/libraries",
            "/sync",
            "/events",
            "/img",
            "/key",
        ] {
            assert!(allowed(&Method::GET, p), "{p}");
        }
        for p in ["/settings", "/movies/12/releases", "/movies/12/search", "/books/progress", "/users", "/keys", "/library/duplicates", "/indexers", "/movies/x"] {
            assert!(!allowed(&Method::GET, p), "{p}");
        }
        assert!(!allowed(&Method::DELETE, "/movies/12"));
        assert!(!allowed(&Method::POST, "/movies"));
    }

    #[tokio::test]
    async fn playfish_accounts_are_tied_to_users() {
        let db = crate::db::test_pool().await;
        for (name, role) in [("Michael", "admin"), ("anna", "user"), ("bo", "user")] {
            sqlx::query("INSERT INTO users (username, password_hash, role, created_at) VALUES (?, 'x', ?, 'x')")
                .bind(name)
                .bind(role)
                .execute(&db)
                .await
                .unwrap();
        }
        let id_of = |name: &'static str| {
            let db = db.clone();
            async move { sqlx::query_scalar::<_, i64>("SELECT id FROM users WHERE username = ?").bind(name).fetch_one(&db).await.unwrap() }
        };
        let acting = |id, username: &str, role: &str| Acting { id, username: username.into(), role: role.into() };

        // By name, whatever the case; the role is the one Playfish gives.
        let u = acting_user(&db, &acting(7, "michael", "user")).await.unwrap();
        assert_eq!((u.id, u.role.as_str()), (id_of("Michael").await, "user"));
        // Once tied, by id, even after a rename in Playfish.
        let u = acting_user(&db, &acting(7, "mike", "admin")).await.unwrap();
        assert_eq!((u.id, u.username.as_str(), u.role.as_str()), (id_of("Michael").await, "Michael", "admin"));
        // Someone new: a new user, who can't sign in here.
        let u = acting_user(&db, &acting(9, "Cleo", "user")).await.unwrap();
        assert_eq!(u.username, "Cleo");
        let hash: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = ?").bind(u.id).fetch_one(&db).await.unwrap();
        assert!(!crate::auth::verify_password("!", &hash));
        // A name that's someone else's already: a name of its own.
        let u = acting_user(&db, &acting(10, "MICHAEL", "user")).await.unwrap();
        assert_eq!(u.username, "MICHAEL (Playfish)");
        let u = acting_user(&db, &acting(11, "michael", "user")).await.unwrap();
        assert_eq!(u.username, "michael (Playfish 2)");
        // anna was never named: still untied.
        let tied: Option<i64> = sqlx::query_scalar("SELECT playfish_id FROM users WHERE username = 'anna'").fetch_one(&db).await.unwrap();
        assert_eq!(tied, None);
    }

    #[test]
    fn acting_headers() {
        use axum::http::{HeaderMap, HeaderValue};
        let mut h = HeaderMap::new();
        assert!(acting_from(&h).unwrap().is_none());
        h.insert("x-acting-user", HeaderValue::from_static("12"));
        assert!(acting_from(&h).is_err());
        h.insert("x-acting-username", HeaderValue::from_static("Anna%20Lisa"));
        assert!(acting_from(&h).is_err());
        h.insert("x-acting-role", HeaderValue::from_static("admin"));
        let a = acting_from(&h).unwrap().unwrap();
        assert_eq!((a.id, a.username.as_str(), a.role.as_str()), (12, "Anna Lisa", "admin"));
        h.insert("x-acting-role", HeaderValue::from_static("root"));
        assert!(acting_from(&h).is_err());
        h.insert("x-acting-user", HeaderValue::from_static("x"));
        assert!(acting_from(&h).is_err());
    }
}
