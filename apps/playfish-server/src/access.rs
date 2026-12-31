// apps/playfish-server/src/access.rs
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Per-person viewing limits: allowed libraries and maximum age rating.

//! What each person may watch: which libraries, and up to which age rating, like Plex's
//! restriction profiles. Admins may watch everything. The limits are kept on the
//! server: lists leave out what someone may not see, and details, streams and conversions of
//! it are refused.

use crate::library::Snapshot;
use crate::transcode::Quality;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Access {
    /// Blofish library ids someone may see (None: all).
    pub libraries: Option<Vec<i64>>,
    /// 1 little kids … 4 everything.
    pub max_level: u8,
    /// Titles without an age rating, when someone has an age limit.
    pub allow_unrated: bool,
    /// The best quality they get (lower ones convert).
    pub max_quality: Quality,
    /// Libraries kept to other people (in the library's own settings, not the person's).
    #[serde(skip)]
    pub blocked: Vec<i64>,
}

impl Default for Access {
    fn default() -> Self {
        Access { libraries: None, max_level: 4, allow_unrated: false, max_quality: Quality::Original, blocked: vec![] }
    }
}

impl Access {
    pub fn unlimited(&self) -> bool {
        self.libraries.is_none() && self.max_level >= 4 && self.blocked.is_empty()
    }

    /// Whether a title with this age rating may be watched.
    pub fn rating_ok(&self, certification: Option<&str>) -> bool {
        if self.max_level >= 4 {
            return true;
        }
        match certification.and_then(level) {
            Some(l) => l <= self.max_level,
            None => self.allow_unrated,
        }
    }
}

/// The age level of a certification: US film and TV ratings, and the age numbers most countries
/// use ("12", "FSK 16", "12A", "K-7"). None: unknown or not rated.
pub fn level(certification: &str) -> Option<u8> {
    let c = certification.trim().to_uppercase();
    let by_name = match c.as_str() {
        "G" | "TV-Y" | "TV-G" | "U" | "ALL" | "AL" | "TP" | "L" | "0" => Some(1),
        "PG" | "TV-Y7" | "TV-Y7-FV" | "TV-PG" | "UC" => Some(2),
        "PG-13" | "TV-14" | "12A" => Some(3),
        "R" | "NC-17" | "TV-MA" | "X" | "R18" | "R21" => Some(4),
        "NR" | "NOT RATED" | "UNRATED" | "" => None,
        _ => None,
    };
    if by_name.is_some() || matches!(c.as_str(), "NR" | "NOT RATED" | "UNRATED" | "") {
        return by_name;
    }
    // An age, somewhere in it.
    let digits: String = c.chars().skip_while(|ch| !ch.is_ascii_digit()).take_while(|ch| ch.is_ascii_digit()).collect();
    let age: u8 = digits.parse().ok()?;
    Some(match age {
        0..=6 => 1,
        7..=11 => 2,
        12..=15 => 3,
        _ => 4,
    })
}

/// Someone's limits (admins: none).
pub async fn of(db: &SqlitePool, user_id: i64, role: &str) -> sqlx::Result<Access> {
    if role == "admin" {
        return Ok(Access::default());
    }
    let row: Option<(Option<String>, i64, bool, String)> =
        sqlx::query_as("SELECT libraries, max_level, allow_unrated, max_quality FROM access WHERE user_id = ?").bind(user_id).fetch_optional(db).await?;
    Ok(match row {
        None => Access::default(),
        Some((libs, level, unrated, quality)) => Access {
            libraries: libs.and_then(|j| serde_json::from_str(&j).ok()),
            max_level: level.clamp(1, 4) as u8,
            allow_unrated: unrated,
            max_quality: serde_json::from_value(serde_json::Value::String(quality)).unwrap_or_default(),
            blocked: vec![],
        },
    })
}

/// The limits for whoever is watching: an account's, or a profile's combined with its account's
/// (a profile is never allowed more than its account).
pub async fn for_user(db: &SqlitePool, u: &crate::api::User) -> sqlx::Result<Access> {
    let mut account = of(db, u.account_id, &u.account_role).await?;
    account.blocked = blocked(db, u.account_id, &u.account_role).await?;
    if u.main {
        return Ok(account);
    }
    Ok(stricter(&account, &of(db, u.user_id, "user").await?))
}

/// The libraries kept to other people than this account (admins: none). Its profiles go with it.
pub async fn blocked(db: &SqlitePool, account_id: i64, role: &str) -> sqlx::Result<Vec<i64>> {
    if role == "admin" {
        return Ok(vec![]);
    }
    Ok(crate::libraries::all(db).await?.into_iter().filter(|l| !l.may_watch(account_id)).map(|l| l.library_id).collect())
}

/// Both sets of limits at once.
pub fn stricter(a: &Access, b: &Access) -> Access {
    let libraries = match (&a.libraries, &b.libraries) {
        (None, None) => None,
        (Some(x), None) | (None, Some(x)) => Some(x.clone()),
        (Some(x), Some(y)) => Some(x.iter().copied().filter(|l| y.contains(l)).collect()),
    };
    let unrated_ok = |x: &Access| x.max_level >= 4 || x.allow_unrated;
    let max_level = a.max_level.min(b.max_level);
    // (Without an age limit, unrated titles are shown anyway: kept as the default says.)
    let mut blocked: Vec<i64> = a.blocked.iter().chain(&b.blocked).copied().collect();
    blocked.sort_unstable();
    blocked.dedup();
    Access { libraries, max_level, allow_unrated: max_level < 4 && unrated_ok(a) && unrated_ok(b), max_quality: a.max_quality.worse(b.max_quality), blocked }
}

pub async fn save(db: &SqlitePool, user_id: i64, a: &Access) -> sqlx::Result<()> {
    let libs = a.libraries.as_ref().map(|l| serde_json::to_string(l).unwrap_or_else(|_| "[]".into()));
    let quality = serde_json::to_value(a.max_quality).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_else(|| "original".into());
    sqlx::query(
        "INSERT INTO access (user_id, libraries, max_level, allow_unrated, max_quality, updated_at) VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT (user_id) DO UPDATE SET libraries = excluded.libraries, max_level = excluded.max_level,
             allow_unrated = excluded.allow_unrated, max_quality = excluded.max_quality, updated_at = excluded.updated_at",
    )
    .bind(user_id)
    .bind(libs)
    .bind(i64::from(a.max_level))
    .bind(a.allow_unrated)
    .bind(quality)
    .bind(crate::db::now())
    .execute(db)
    .await?;
    Ok(())
}

/// What someone may see of the library copy.
pub struct View<'a> {
    access: &'a Access,
    /// Root folder → library.
    library_of: HashMap<i64, i64>,
    allowed_libraries: Option<HashSet<i64>>,
    blocked: HashSet<i64>,
}

impl<'a> View<'a> {
    pub fn new(access: &'a Access, snap: &Snapshot) -> Self {
        let library_of = snap.libraries.iter().flat_map(|l| l.root_folders.iter().map(move |r| (r.id, l.id))).collect();
        View {
            access,
            library_of,
            allowed_libraries: access.libraries.as_ref().map(|l| l.iter().copied().collect()),
            blocked: access.blocked.iter().copied().collect(),
        }
    }

    pub fn library_ok(&self, library_id: i64) -> bool {
        !self.blocked.contains(&library_id) && self.allowed_libraries.as_ref().is_none_or(|l| l.contains(&library_id))
    }

    fn folder_ok(&self, root_folder_id: i64) -> bool {
        match self.library_of.get(&root_folder_id) {
            Some(lib) => self.library_ok(*lib),
            None => self.allowed_libraries.is_none() && self.blocked.is_empty(),
        }
    }

    pub fn title_ok(&self, root_folder_id: i64, certification: Option<&str>) -> bool {
        self.folder_ok(root_folder_id) && self.access.rating_ok(certification)
    }

    pub fn movie_ok(&self, snap: &Snapshot, id: i64) -> bool {
        snap.movies.iter().find(|m| m.id == id).is_some_and(|m| self.title_ok(m.root_folder_id, m.facts.certification.as_deref()))
    }

    pub fn series_ok(&self, snap: &Snapshot, id: i64) -> bool {
        snap.series.iter().find(|s| s.id == id).is_some_and(|s| self.title_ok(s.root_folder_id, s.facts.certification.as_deref()))
    }

    pub fn artist_ok(&self, snap: &Snapshot, id: i64) -> bool {
        snap.artists.iter().find(|a| a.id == id).is_some_and(|a| self.folder_ok(a.root_folder_id))
    }
    /// An audiobook (books have no age ratings: their library decides).
    pub fn audiobook_ok(&self, book: &libfish_model::BookEntry) -> bool {
        self.folder_ok(book.root_folder_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels() {
        assert_eq!(level("G"), Some(1));
        assert_eq!(level("TV-Y7"), Some(2));
        assert_eq!(level("PG-13"), Some(3));
        assert_eq!(level("TV-MA"), Some(4));
        assert_eq!(level("12A"), Some(3));
        assert_eq!(level("15"), Some(3));
        assert_eq!(level("18"), Some(4));
        assert_eq!(level("FSK 6"), Some(1));
        assert_eq!(level("K-7"), Some(2));
        assert_eq!(level("NR"), None);
        assert_eq!(level(""), None);
    }

    #[test]
    fn stricter_of_two() {
        let account = Access { libraries: Some(vec![1, 2, 3]), max_level: 3, allow_unrated: true, max_quality: Quality::P1080, blocked: vec![9] };
        let kid = Access { libraries: Some(vec![2, 3, 4]), max_level: 2, allow_unrated: false, max_quality: Quality::Original, blocked: vec![4] };
        let s = stricter(&account, &kid);
        assert_eq!(s.libraries, Some(vec![2, 3]));
        assert_eq!((s.max_level, s.allow_unrated, s.max_quality), (2, false, Quality::P1080));
        assert_eq!(s.blocked, vec![4, 9]);
        assert_eq!(stricter(&Access::default(), &Access::default()), Access::default());
        assert_eq!(stricter(&Access::default(), &kid), kid);
    }

    #[test]
    fn limits() {
        let teen = Access { max_level: 3, ..Default::default() };
        assert!(teen.rating_ok(Some("PG-13")) && !teen.rating_ok(Some("R")));
        assert!(!teen.rating_ok(None), "not rated: hidden unless allowed");
        assert!(Access { allow_unrated: true, ..teen.clone() }.rating_ok(None));
        assert!(Access::default().rating_ok(Some("NC-17")) && Access::default().rating_ok(None));
        assert!(Access::default().unlimited() && !teen.unlimited());
        assert!(!Access { blocked: vec![3], ..Default::default() }.unlimited());
    }
}
