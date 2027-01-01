// crates/blofish-server/src/tasks.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Background task scheduler with status reporting and run-now.

//! Background tasks with status reporting and "run now".

use crate::db;
use crate::state::AppState;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;

pub const NAMES: &[(&str, &str)] = &[
    ("downloads", "Check downloads"),
    ("seeding", "Stop seeding finished downloads"),
    ("library_scan", "Scan media folders"),
    ("music_match", "Match music with MusicBrainz"),
    ("image_cache", "Cache library pictures"),
    ("book_match", "Match books with Audible and OpenLibrary"),
    ("rss", "RSS sync"),
    ("hunter", "Hunt missing & upgrades"),
    ("refresh_series", "Refresh series metadata"),
    ("refresh_artists", "Refresh artists and albums"),
    ("library_facts", "Look up titles for library sorting"),
    ("plex_sync", "Sync request availability"),
    ("definitions", "Update indexer definitions"),
    ("changes", "Forget old library changes"),
];

#[derive(Debug, Clone, Serialize)]
pub struct Task {
    pub name: String,
    pub label: String,
    pub interval_minutes: u32,
    pub last_run: Option<String>,
    pub next_run: Option<String>,
    pub running: bool,
    pub last_result: Option<String>,
}

pub struct Tasks {
    status: Mutex<HashMap<&'static str, Task>>,
    triggers: HashMap<&'static str, Arc<Notify>>,
}

impl Tasks {
    pub fn new() -> Self {
        let mut status = HashMap::new();
        let mut triggers = HashMap::new();
        for (name, label) in NAMES {
            status.insert(
                *name,
                Task {
                    name: name.to_string(),
                    label: label.to_string(),
                    interval_minutes: 0,
                    last_run: None,
                    next_run: None,
                    running: false,
                    last_result: None,
                },
            );
            triggers.insert(*name, Arc::new(Notify::new()));
        }
        Tasks { status: Mutex::new(status), triggers }
    }

    pub fn list(&self) -> Vec<Task> {
        let s = self.status.lock().unwrap();
        NAMES.iter().filter_map(|(n, _)| s.get(n).cloned()).collect()
    }

    pub fn trigger(&self, name: &str) -> bool {
        match self.triggers.get(name) {
            Some(n) => {
                n.notify_one();
                true
            }
            None => false,
        }
    }

    fn update(&self, name: &str, f: impl FnOnce(&mut Task)) {
        if let Some(t) = self.status.lock().unwrap().get_mut(name) {
            f(t);
        }
    }
}

async fn interval_minutes(state: &AppState, name: &str) -> u32 {
    let s = state.settings().await;
    match name {
        "downloads" => 1,
        "seeding" => 5,
        "rss" => s.rss_interval_minutes,
        "hunter" if s.hunter_enabled => s.hunter_interval_minutes.max(5),
        "hunter" => 0,
        "library_scan" => s.library_scan_interval_minutes,
        "refresh_series" => 12 * 60,
        "refresh_artists" => 24 * 60,
        "music_match" => 30,
        "book_match" => 6 * 60,
        "image_cache" => 6 * 60,
        "library_facts" => 60,
        "plex_sync" => 60,
        "definitions" => 24 * 60,
        "changes" => 24 * 60,
        _ => 0,
    }
}

async fn run(state: &AppState, name: &str) -> anyhow::Result<String> {
    match name {
        "downloads" => crate::downloads::process(state).await,
        "seeding" => crate::seeding::run(state).await,
        "rss" => crate::rss::sync(state).await,
        "hunter" => crate::hunter::run(state).await,
        "library_scan" => crate::scan::run(state).await,
        "refresh_series" => refresh_all_series(state).await,
        "refresh_artists" => crate::music::refresh_all(state).await,
        "music_match" => crate::music_scan::match_pending(state).await,
        "book_match" => crate::book_scan::match_pending(state).await,
        "image_cache" => crate::images::maintain(state).await,
        "library_facts" => crate::libraries::fill_facts(state).await,
        "plex_sync" => sync_requests(state).await,
        "definitions" => update_definitions(state).await,
        "changes" => crate::changes::prune(&state.db).await,
        _ => Ok(String::new()),
    }
}

/// Re-download the definition catalog and the definitions in use, only if built-in indexers exist.
async fn update_definitions(state: &AppState) -> anyhow::Result<String> {
    let used: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM indexers WHERE kind = 'definition'").fetch_one(&state.db).await?;
    if used == 0 {
        return Ok("no built-in indexers".into());
    }
    let n = crate::cardigann::catalog::refresh(&state.http).await?;
    Ok(format!("{n} definitions available"))
}

async fn refresh_all_series(state: &AppState) -> anyhow::Result<String> {
    let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM series").fetch_all(&state.db).await?;
    let mut failed = 0;
    for id in &ids {
        if let Err(e) = crate::library::refresh_series(state, *id, None).await {
            tracing::warn!(series = id, "refresh failed: {e}");
            failed += 1;
        }
    }
    Ok(format!("refreshed {} series ({failed} failed)", ids.len() - failed))
}

async fn sync_requests(state: &AppState) -> anyhow::Result<String> {
    let reqs: Vec<(String, i64)> = sqlx::query_as("SELECT DISTINCT media_type, tmdb_id FROM requests WHERE status = 'approved'").fetch_all(&state.db).await?;
    for (mt, id) in reqs.iter().filter(|(mt, _)| mt != "music") {
        crate::requests::refresh_availability(state, mt, *id).await;
    }
    let artists: Vec<String> =
        sqlx::query_scalar("SELECT DISTINCT mbid FROM requests WHERE status = 'approved' AND mbid IS NOT NULL").fetch_all(&state.db).await?;
    for m in &artists {
        crate::music_requests::refresh_availability(state, m).await;
    }
    Ok(format!("checked {} requests", reqs.len()))
}

/// Spawn one loop per task. Initial delays stagger start-up work.
pub fn start(state: AppState) {
    for (i, (name, _)) in NAMES.iter().enumerate() {
        let state = state.clone();
        let name: &'static str = name;
        tokio::spawn(async move {
            let trigger = state.tasks.triggers[name].clone();
            let mut wait = Duration::from_secs(20 + 15 * i as u64);
            loop {
                let mins = interval_minutes(&state, name).await;
                state.tasks.update(name, |t| {
                    t.interval_minutes = mins;
                    t.next_run = (mins > 0).then(|| db::from_now(chrono::Duration::from_std(wait).unwrap_or_default()));
                });
                let triggered = tokio::select! {
                    _ = tokio::time::sleep(wait) => false,
                    _ = trigger.notified() => true,
                };
                let mins = interval_minutes(&state, name).await;
                if mins == 0 && !triggered {
                    wait = Duration::from_secs(60);
                    continue;
                }
                state.tasks.update(name, |t| t.running = true);
                let result = run(&state, name).await;
                let msg = match &result {
                    Ok(m) => m.clone(),
                    Err(e) => {
                        tracing::warn!(task = name, "task failed: {e:#}");
                        format!("error: {e:#}")
                    }
                };
                if name != "downloads" || result.is_err() {
                    tracing::debug!(task = name, "{msg}");
                }
                state.tasks.update(name, |t| {
                    t.running = false;
                    t.last_run = Some(db::now());
                    t.last_result = Some(msg);
                });
                wait = Duration::from_secs(60 * mins.max(1) as u64);
            }
        });
    }
}
