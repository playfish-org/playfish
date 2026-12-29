// apps/playfish-server/src/libraries.rs
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Playfish's settings for each library: who may watch it, and whether it's on the Home screen.

//! Settings for each library (the libraries themselves are Blofish's): who may watch it
//! (everyone, or only the people chosen: someone who signs in later isn't one of them), and
//! whether its titles are on the Home screen (they're still in the library's own tab, search and
//! lists). Admins may watch every library; a profile may watch what its account may.

use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LibrarySettings {
    #[serde(default)]
    pub library_id: i64,
    /// Account ids of the people who may watch it (None: everyone).
    pub users: Option<Vec<i64>>,
    pub on_home: bool,
}

impl LibrarySettings {
    pub fn everyone(library_id: i64) -> Self {
        LibrarySettings { library_id, users: None, on_home: true }
    }

    /// Whether this account may watch it (admins aren't asked).
    pub fn may_watch(&self, account_id: i64) -> bool {
        self.users.as_ref().is_none_or(|u| u.contains(&account_id))
    }
}

/// The settings of the libraries that have any (the others: everyone, on Home).
pub async fn all(db: &SqlitePool) -> sqlx::Result<Vec<LibrarySettings>> {
    let rows: Vec<(i64, Option<String>, bool)> = sqlx::query_as("SELECT library_id, users, on_home FROM library_settings").fetch_all(db).await?;
    Ok(rows
        .into_iter()
        .map(|(library_id, users, on_home)| LibrarySettings {
            library_id,
            // (Unreadable: no one, rather than everyone.)
            users: users.map(|j| serde_json::from_str(&j).unwrap_or_default()),
            on_home,
        })
        .collect())
}

/// Libraries whose titles stay off the Home screen.
pub async fn off_home(db: &SqlitePool) -> sqlx::Result<std::collections::HashSet<i64>> {
    Ok(all(db).await?.into_iter().filter(|l| !l.on_home).map(|l| l.library_id).collect())
}

pub async fn save(db: &SqlitePool, l: &LibrarySettings) -> sqlx::Result<()> {
    let users = l.users.as_ref().map(|u| serde_json::to_string(u).unwrap_or_else(|_| "[]".into()));
    sqlx::query(
        "INSERT INTO library_settings (library_id, users, on_home, updated_at) VALUES (?, ?, ?, ?)
         ON CONFLICT (library_id) DO UPDATE SET users = excluded.users, on_home = excluded.on_home, updated_at = excluded.updated_at",
    )
    .bind(l.library_id)
    .bind(users)
    .bind(l.on_home)
    .bind(crate::db::now())
    .execute(db)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_may_watch() {
        assert!(LibrarySettings::everyone(1).may_watch(7));
        let some = LibrarySettings { library_id: 1, users: Some(vec![2, 3]), on_home: false };
        assert!(some.may_watch(3) && !some.may_watch(7));
        assert!(!LibrarySettings { users: Some(vec![]), ..some }.may_watch(2));
    }

    #[tokio::test]
    async fn kept_to_some() {
        let dir = std::env::temp_dir().join(format!("playfish-libraries-{}", std::process::id()));
        let db = crate::db::connect(&dir).await.unwrap();
        save(&db, &LibrarySettings { library_id: 12, users: Some(vec![5]), on_home: false }).await.unwrap();
        save(&db, &LibrarySettings::everyone(3)).await.unwrap();
        assert_eq!(off_home(&db).await.unwrap(), [12].into());
        assert_eq!(crate::access::blocked(&db, 7, "user").await.unwrap(), vec![12]);
        assert!(crate::access::blocked(&db, 5, "user").await.unwrap().is_empty());
        assert!(crate::access::blocked(&db, 7, "admin").await.unwrap().is_empty());
        save(&db, &LibrarySettings::everyone(12)).await.unwrap();
        assert!(crate::access::blocked(&db, 7, "user").await.unwrap().is_empty() && off_home(&db).await.unwrap().is_empty());
        db.close().await;
        let _ = std::fs::remove_dir_all(dir);
    }
}
