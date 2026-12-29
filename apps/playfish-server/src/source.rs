// apps/playfish-server/src/source.rs
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Where Playfish's library comes from: a Blofish, or Playfish's own folders.

//! Where the library comes from: Blofish (read with an API key), or Playfish's own media folders
//! (local/). Both answer with the same shapes (libfish-model), so the rest of Playfish plays
//! either one the same way. (The lists are loaded by library.rs.)

use crate::local::Local;
use blofish_client::BlofishClient;
use libfish_model::{AlbumDetail, ArtistDetail, Episode, Movie, SeriesDetail};

#[derive(Clone)]
pub enum Source {
    Blofish(BlofishClient),
    Local(Local),
}

/// A trailer on YouTube.
#[derive(serde::Deserialize)]
pub struct Trailer {
    pub key: String,
    pub name: String,
}

impl Source {
    /// "blofish" or "local" (the setting `library_source`).
    pub fn kind(&self) -> &'static str {
        match self {
            Source::Blofish(_) => "blofish",
            Source::Local(_) => "local",
        }
    }

    pub async fn movie(&self, id: i64) -> anyhow::Result<Movie> {
        match self {
            Source::Blofish(c) => c.movie(id).await,
            Source::Local(l) => l.movie(id).await,
        }
    }
    pub async fn series_detail(&self, id: i64) -> anyhow::Result<SeriesDetail> {
        match self {
            Source::Blofish(c) => c.series_detail(id).await,
            Source::Local(l) => l.series_detail(id).await,
        }
    }
    pub async fn episode(&self, id: i64) -> anyhow::Result<Episode> {
        match self {
            Source::Blofish(c) => c.episode(id).await,
            Source::Local(l) => l.episode(id).await,
        }
    }
    pub async fn artist(&self, id: i64) -> anyhow::Result<ArtistDetail> {
        match self {
            Source::Blofish(c) => c.artist(id).await,
            Source::Local(l) => l.artist(id).await,
        }
    }
    pub async fn album(&self, id: i64) -> anyhow::Result<AlbumDetail> {
        match self {
            Source::Blofish(c) => c.album(id).await,
            Source::Local(l) => l.album(id).await,
        }
    }

    /// A movie's ("movie") or series' ("series") trailer on YouTube, if TMDB lists one.
    pub async fn trailer(&self, kind: &str, id: i64) -> Option<Trailer> {
        match self {
            Source::Blofish(c) => c.get(&format!("/{}/{id}/trailer", if kind == "series" { "series" } else { "movies" })).await.ok(),
            Source::Local(l) => l.trailer(kind, id).await.ok().flatten().map(|t| Trailer { key: t.key, name: t.name }),
        }
    }
}
