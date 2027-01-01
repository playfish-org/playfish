// crates/blofish-server/src/searches.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// In-memory record of running and recent searches for the Activity queue.

//! Searches in progress and the last few that finished, for Activity → Queue. Kept in memory only:
//! a restart forgets them, which is fine for something that shows what Blofish is doing right now.

use serde::Serialize;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

const RECENT: usize = 30;

#[derive(Debug, Clone, Serialize)]
pub struct SearchItem {
    pub id: u64,
    /// "The Matrix (1999)", "Severance".
    pub title: String,
    /// What was searched for in a series: "Season 2", "S02E03", "missing episodes".
    pub scope: Option<String>,
    pub media_type: &'static str,
    pub movie_id: Option<i64>,
    pub series_id: Option<i64>,
    #[serde(default)]
    pub artist_id: Option<i64>,
    /// manual, auto (a request or a newly added title) or hunter (the missing/upgrade search).
    pub source: &'static str,
    pub started_at: String,
    pub finished_at: Option<String>,
    /// What came of it ("grabbed …", "no acceptable release among 12 results", an error).
    pub outcome: Option<String>,
    /// good (grabbed something), none (nothing suitable) or error.
    pub result: Option<&'static str>,
}

#[derive(Default)]
struct Log {
    next: u64,
    active: Vec<SearchItem>,
    recent: VecDeque<SearchItem>,
}

#[derive(Clone, Default)]
pub struct Searches(Arc<Mutex<Log>>);

pub struct NewSearch {
    pub title: String,
    pub scope: Option<String>,
    pub media_type: &'static str,
    pub movie_id: Option<i64>,
    pub series_id: Option<i64>,
    pub artist_id: Option<i64>,
    pub source: &'static str,
}

impl Searches {
    pub fn start(&self, n: NewSearch) -> Guard {
        let mut log = self.0.lock().unwrap();
        log.next += 1;
        let id = log.next;
        log.active.push(SearchItem {
            id,
            title: n.title,
            scope: n.scope,
            media_type: n.media_type,
            movie_id: n.movie_id,
            series_id: n.series_id,
            artist_id: n.artist_id,
            source: n.source,
            started_at: crate::db::now(),
            finished_at: None,
            outcome: None,
            result: None,
        });
        Guard { log: self.0.clone(), id, done: false }
    }

    /// (running now, newest first; finished, newest first)
    pub fn snapshot(&self) -> (Vec<SearchItem>, Vec<SearchItem>) {
        let log = self.0.lock().unwrap();
        (log.active.iter().rev().cloned().collect(), log.recent.iter().cloned().collect())
    }
}

/// Moves the search to the finished list when it's done (or dropped, e.g. the task was cancelled).
pub struct Guard {
    log: Arc<Mutex<Log>>,
    id: u64,
    done: bool,
}

impl Guard {
    pub fn finish(mut self, outcome: impl Into<String>, result: &'static str) {
        self.close(outcome.into(), result);
    }

    fn close(&mut self, outcome: String, result: &'static str) {
        self.done = true;
        let mut log = self.log.lock().unwrap();
        let Some(i) = log.active.iter().position(|s| s.id == self.id) else { return };
        let mut item = log.active.remove(i);
        item.finished_at = Some(crate::db::now());
        item.outcome = Some(outcome);
        item.result = Some(result);
        log.recent.push_front(item);
        log.recent.truncate(RECENT);
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        if !self.done {
            self.close("stopped".into(), "error");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new(title: &str) -> NewSearch {
        NewSearch { title: title.into(), scope: None, media_type: "movie", movie_id: Some(1), series_id: None, artist_id: None, source: "manual" }
    }

    #[test]
    fn lifecycle() {
        let s = Searches::default();
        let a = s.start(new("A"));
        let b = s.start(new("B"));
        assert_eq!(s.snapshot().0.iter().map(|x| x.title.as_str()).collect::<Vec<_>>(), ["B", "A"]);
        a.finish("grabbed x", "good");
        drop(b);
        let (active, recent) = s.snapshot();
        assert!(active.is_empty());
        assert_eq!(recent.iter().map(|x| (x.title.as_str(), x.result)).collect::<Vec<_>>(), [("B", Some("error")), ("A", Some("good"))]);
        for i in 0..40 {
            s.start(new(&i.to_string())).finish("", "none");
        }
        assert_eq!(s.snapshot().1.len(), RECENT);
    }
}
