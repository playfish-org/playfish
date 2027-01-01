// crates/playfish-torrent/src/store.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// JSON files in the state directory for torrent metadata and daemon settings.

//! Small JSON files in the state dir: per-torrent metadata and daemon settings.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use anyhow::Context;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use torrent_api::DaemonSettings;

use crate::logic::UploadCounter;

/// Our own data about a torrent, keyed by info hash. librqbit knows nothing about categories.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TorrentMeta {
    pub category: Option<String>,
    /// Directory the torrent's content goes under (`content_path` = save_path/name).
    pub save_path: String,
    pub added_at: i64,
    #[serde(default)]
    pub completed_at: Option<i64>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub uploaded: UploadCounter,
    /// Set when the seeding-limit task stopped the torrent.
    #[serde(default)]
    pub seeding_goal_reached: bool,
    /// Set when the user paused the torrent.
    #[serde(default)]
    pub user_paused: bool,
    /// The magnet URI while its metadata has not been fetched yet (so it survives restarts).
    #[serde(default)]
    pub pending_magnet: Option<String>,
}

impl TorrentMeta {
    pub fn new(category: Option<String>, save_path: String, added_at: i64) -> Self {
        Self {
            category,
            save_path,
            added_at,
            completed_at: None,
            name: None,
            uploaded: UploadCounter::default(),
            seeding_goal_reached: false,
            user_paused: false,
            pending_magnet: None,
        }
    }
}

pub struct MetaStore {
    path: PathBuf,
    map: BTreeMap<String, TorrentMeta>,
    dirty: bool,
}

impl MetaStore {
    pub fn load(path: PathBuf) -> anyhow::Result<Self> {
        let map = read_json(&path)?.unwrap_or_default();
        Ok(Self { path, map, dirty: false })
    }

    pub fn get(&self, hash: &str) -> Option<&TorrentMeta> {
        self.map.get(hash)
    }

    /// Mutable access; marks the store dirty only if the entry actually changes.
    pub fn update<R>(&mut self, hash: &str, f: impl FnOnce(&mut TorrentMeta) -> R) -> Option<R> {
        let entry = self.map.get_mut(hash)?;
        let before = entry.clone();
        let r = f(entry);
        if *entry != before {
            self.dirty = true;
        }
        Some(r)
    }

    pub fn insert(&mut self, hash: String, meta: TorrentMeta) {
        self.map.insert(hash, meta);
        self.dirty = true;
    }

    pub fn remove(&mut self, hash: &str) -> Option<TorrentMeta> {
        let r = self.map.remove(hash);
        if r.is_some() {
            self.dirty = true;
        }
        r
    }

    pub fn contains(&self, hash: &str) -> bool {
        self.map.contains_key(hash)
    }

    pub fn hashes(&self) -> Vec<String> {
        self.map.keys().cloned().collect()
    }

    /// Write to disk if anything changed.
    pub fn flush(&mut self) -> anyhow::Result<()> {
        if self.dirty {
            write_json(&self.path, &self.map)?;
            self.dirty = false;
        }
        Ok(())
    }
}

pub fn load_settings(path: &Path) -> anyhow::Result<Option<DaemonSettings>> {
    read_json(path)
}

pub fn save_settings(path: &Path, s: &DaemonSettings) -> anyhow::Result<()> {
    write_json(path, s)
}

fn read_json<T: DeserializeOwned>(path: &Path) -> anyhow::Result<Option<T>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes).with_context(|| format!("parsing {}", path.display()))?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

/// Write via a temp file and rename so a crash never leaves a half-written file.
fn write_json<T: Serialize>(path: &Path, value: &T) -> anyhow::Result<()> {
    let tmp = path.with_extension("json.tmp");
    let data = serde_json::to_vec_pretty(value)?;
    std::fs::write(&tmp, data).with_context(|| format!("writing {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| format!("renaming to {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meta_store_roundtrip_and_dirty_tracking() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("torrents.json");
        let mut s = MetaStore::load(path.clone()).unwrap();
        assert!(s.get("a").is_none());

        s.insert("a".into(), TorrentMeta::new(Some("movies".into()), "/data/movies".into(), 10));
        s.flush().unwrap();
        assert!(!s.dirty);

        // No-op update does not dirty the store.
        s.update("a", |m| m.category = Some("movies".into()));
        assert!(!s.dirty);
        s.update("a", |m| m.completed_at = Some(20));
        assert!(s.dirty);
        assert!(s.update("missing", |_| ()).is_none());
        s.flush().unwrap();

        let s2 = MetaStore::load(path.clone()).unwrap();
        let m = s2.get("a").unwrap();
        assert_eq!(m.category.as_deref(), Some("movies"));
        assert_eq!(m.completed_at, Some(20));
        assert_eq!(m.added_at, 10);
        assert_eq!(s2.hashes(), vec!["a".to_string()]);

        let mut s3 = s2;
        assert!(s3.remove("a").is_some());
        s3.flush().unwrap();
        assert!(MetaStore::load(path).unwrap().get("a").is_none());
    }

    #[test]
    fn meta_tolerates_missing_optional_fields() {
        let m: TorrentMeta = serde_json::from_str(r#"{"category":null,"save_path":"/x","added_at":1}"#).unwrap();
        assert_eq!(m, TorrentMeta::new(None, "/x".into(), 1));
    }

    #[test]
    fn settings_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        assert!(load_settings(&path).unwrap().is_none());
        let s = DaemonSettings {
            download_dir: "/data/torrents".into(),
            ratio_limit: Some(2.0),
            seed_time_limit_minutes: None,
            download_rate_limit: None,
            upload_rate_limit: Some(1000),
            listen_port: 6881,
        };
        save_settings(&path, &s).unwrap();
        let back = load_settings(&path).unwrap().unwrap();
        assert_eq!(back.ratio_limit, Some(2.0));
        assert_eq!(back.upload_rate_limit, Some(1000));
    }
}
