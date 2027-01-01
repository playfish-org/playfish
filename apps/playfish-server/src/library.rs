// apps/playfish-server/src/library.rs
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Playfish's cached copy of Blofish's library lists, kept in sync from its change feed.

//! Playfish's copy of the library lists (libraries, movies, series, artists), so pages load
//! without asking the library each time. From Blofish: its change events ring a bell; Playfish
//! then asks /sync what changed and fetches the lists that did again. Details (a series'
//! episodes, an album's tracks) are fetched from Blofish when a page needs them. Playfish's own
//! library is scanned now and then (local/scan.rs), and the lists loaded again after each scan.

use crate::state::AppState;
use libfish_model::{Artist, BookEntry, ChangeEntity, Library, Movie, Series};
use serde::Serialize;
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Default, Clone, Serialize)]
pub struct Snapshot {
    pub libraries: Vec<Library>,
    pub movies: Vec<Movie>,
    pub series: Vec<Series>,
    pub artists: Vec<Artist>,
    /// Audiobooks on disk (from Blofish; Playfish's own library has none).
    pub audiobooks: Vec<BookEntry>,
    /// Blofish's change number the lists are as of (None: not loaded yet).
    #[serde(skip)]
    pub seq: Option<i64>,
    /// When the lists were last brought up to date.
    pub updated_at: Option<String>,
    /// Why the last update failed, if it did.
    pub error: Option<String>,
}

/// How often Playfish's own library is scanned (network shares don't say when files change).
const SCAN_EVERY: Duration = Duration::from_secs(2 * 3600);

/// Starts keeping the copy up to date.
pub fn start(state: AppState) {
    // The bell: Blofish's change events. Reconnects whenever the connection drops.
    let s = state.clone();
    tokio::spawn(async move {
        loop {
            if let Some(client) = s.blofish().await {
                let woke = &s.wake;
                if let Err(e) = client.watch(|| woke.notify_one()).await {
                    tracing::debug!("Blofish events: {e:#}");
                }
                if s.stopping() {
                    return;
                }
                // Something may have changed while we weren't listening.
                s.wake.notify_one();
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    });
    // Playfish's own library: scanned at start-up, every couple of hours, and when asked.
    let s = state.clone();
    tokio::spawn(async move {
        loop {
            if let Some(local) = s.local().await {
                match crate::local::scan::run(&local).await {
                    Ok(_) => s.wake.notify_one(),
                    Err(e) => tracing::warn!("library scan: {e:#}"),
                }
            }
            let _ = tokio::time::timeout(SCAN_EVERY, s.scan_now.notified()).await;
        }
    });
    // The updater: after a ring (or every few minutes, in case a ring was missed).
    tokio::spawn(async move {
        state.wake.notify_one();
        loop {
            let _ = tokio::time::timeout(Duration::from_secs(300), state.wake.notified()).await;
            // Changes come in bursts (an import touches several rows): gather them up.
            tokio::time::sleep(Duration::from_millis(800)).await;
            if state.stopping() {
                return;
            }
            if let Err(e) = update(&state).await {
                tracing::warn!("library update: {e:#}");
                let mut snap = (**state.library.read().await).clone();
                snap.error = Some(format!("{e:#}"));
                *state.library.write().await = Arc::new(snap);
                tokio::time::sleep(Duration::from_secs(10)).await;
            }
        }
    });
}

#[derive(Default)]
struct Stale {
    libraries: bool,
    movies: bool,
    series: bool,
    artists: bool,
    audiobooks: bool,
}

impl Stale {
    fn all() -> Self {
        Stale { libraries: true, movies: true, series: true, artists: true, audiobooks: true }
    }
    fn any(&self) -> bool {
        self.libraries || self.movies || self.series || self.artists || self.audiobooks
    }
    fn mark(&mut self, e: ChangeEntity) {
        match e {
            ChangeEntity::Movie => self.movies = true,
            // An episode's file changes its series' counts.
            ChangeEntity::Series | ChangeEntity::Episode => self.series = true,
            ChangeEntity::Artist | ChangeEntity::Album | ChangeEntity::Track => self.artists = true,
            ChangeEntity::Library | ChangeEntity::RootFolder => self.libraries = true,
            // Books aren't in Playfish yet.
            ChangeEntity::Author | ChangeEntity::Book => self.audiobooks = true,
        }
    }
}

/// Brings the copy up to date with the library.
async fn update(state: &AppState) -> anyhow::Result<()> {
    let client = match state.source().await {
        None => return Ok(()),
        Some(crate::source::Source::Local(local)) => return load_local(state, &local).await,
        Some(crate::source::Source::Blofish(c)) => c,
    };
    let old = state.library.read().await.clone();
    let mut stale = Stale::default();
    let mut seq = old.seq;
    loop {
        let page = client.sync(seq).await?;
        if page.reset {
            // New, or too far behind: everything, as of this change number.
            stale = Stale::all();
            seq = Some(page.seq);
            break;
        }
        for c in &page.changes {
            stale.mark(c.entity);
        }
        seq = Some(page.seq);
        if !page.more {
            break;
        }
    }
    let mut snap = (*old).clone();
    if stale.any() {
        let (libraries, movies, series, artists, audiobooks) = tokio::try_join!(
            async { if stale.libraries { client.libraries().await.map(Some) } else { Ok(None) } },
            async { if stale.movies { client.movies().await.map(Some) } else { Ok(None) } },
            async { if stale.series { client.series().await.map(Some) } else { Ok(None) } },
            async { if stale.artists { client.artists().await.map(Some) } else { Ok(None) } },
            async { if stale.audiobooks { client.books("audiobook").await.map(Some) } else { Ok(None) } },
        )?;
        snap.libraries = libraries.unwrap_or(snap.libraries);
        snap.movies = movies.unwrap_or(snap.movies);
        snap.series = series.unwrap_or(snap.series);
        snap.artists = artists.unwrap_or(snap.artists);
        snap.audiobooks = audiobooks.unwrap_or(snap.audiobooks);
        tracing::info!(
            "library updated: {} libraries, {} movies, {} series, {} artists, {} audiobooks",
            snap.libraries.len(),
            snap.movies.len(),
            snap.series.len(),
            snap.artists.len(),
            snap.audiobooks.len()
        );
    }
    snap.seq = seq;
    snap.updated_at = Some(crate::db::now());
    snap.error = None;
    *state.library.write().await = Arc::new(snap);
    Ok(())
}

/// Loads Playfish's own library's lists (they're in its database: quick).
async fn load_local(state: &AppState, local: &crate::local::Local) -> anyhow::Result<()> {
    let (libraries, movies, series, artists) = tokio::try_join!(local.libraries(), local.movies(), local.series(), local.artists())?;
    let old = state.library.read().await.clone();
    let changed =
        old.movies.len() != movies.len() || old.series.len() != series.len() || old.artists.len() != artists.len() || old.libraries.len() != libraries.len();
    let snap = Snapshot {
        libraries,
        movies,
        series,
        artists,
        audiobooks: Vec::new(),
        seq: Some(old.seq.unwrap_or(0) + 1),
        updated_at: Some(crate::db::now()),
        error: None,
    };
    if changed {
        tracing::info!(
            "library loaded: {} libraries, {} movies, {} series, {} artists",
            snap.libraries.len(),
            snap.movies.len(),
            snap.series.len(),
            snap.artists.len()
        );
    }
    *state.library.write().await = Arc::new(snap);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_goes_stale() {
        let mut s = Stale::default();
        assert!(!s.any());
        s.mark(ChangeEntity::Book);
        assert!(s.audiobooks && !s.artists);
        s.mark(ChangeEntity::Episode);
        assert!(s.series && !s.movies);
        s.mark(ChangeEntity::Track);
        assert!(s.artists);
        s.mark(ChangeEntity::RootFolder);
        assert!(s.libraries);
    }
}
