// crates/blofish-server/src/music_requests.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Music requests: asking for artists or albums, approval and availability.

//! Music requests: a user asks for an artist (its studio albums) or some of its albums; approval
//! adds the artist to the music library its genres route it to (or monitors it, if it's there
//! already), monitors those albums and searches for them. The request is "available" once they
//! are all complete.
//!
//! Also what users see before asking: artists found on MusicBrainz and their albums, with what
//! the library has and what's been asked for.

use crate::auth::User;
use crate::db;
use crate::error::{AppError, AppResult, bad};
use crate::history;
use crate::music::{self, AlbumMonitor, AlbumRow};
use crate::musicbrainz;
use crate::requests::{self, RequestRow};
use crate::search::{self, Source};
use crate::state::AppState;
use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RequestedAlbum {
    pub mbid: String,
    pub title: String,
}

fn is_studio_row(a: &AlbumRow) -> bool {
    a.album_type == "Album" && a.secondary_types().is_empty()
}

fn requested(r: &RequestRow) -> Option<Vec<RequestedAlbum>> {
    r.albums.as_deref().and_then(|a| serde_json::from_str(a).ok())
}

// ------------------------------------------------------------------ what users see

/// An artist page for users: MusicBrainz details and albums, kept a few minutes so browsing
/// doesn't wait on MusicBrainz every time.
#[derive(Debug, Clone, Serialize)]
pub struct ArtistInfo {
    pub mbid: String,
    pub name: String,
    pub disambiguation: String,
    pub artist_type: Option<String>,
    pub country: Option<String>,
    pub overview: String,
    pub image_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub genres: Vec<String>,
    pub albums: Vec<AlbumInfo>,
    /// The artist in the library, if it's there.
    pub artist_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AlbumInfo {
    pub mbid: String,
    pub title: String,
    pub album_type: String,
    pub secondary_types: Vec<String>,
    pub year: Option<i64>,
    pub cover_url: String,
    /// "available" (complete in the library), "partial", "wanted" (monitored, not complete),
    /// "requested" (an open request asks for it) or null.
    pub status: Option<&'static str>,
}

static CACHE: Lazy<Mutex<HashMap<String, (Instant, ArtistInfo)>>> = Lazy::new(|| Mutex::new(HashMap::new()));
const CACHE_FOR: Duration = Duration::from_secs(15 * 60);

async fn artist_info_uncached(state: &AppState, mbid: &str) -> AppResult<ArtistInfo> {
    let mb = music::mb(state);
    let up = |e: anyhow::Error| AppError::Upstream(format!("{e:#}"));
    let d = mb.artist(mbid).await.map_err(up)?;
    let bio = mb.bio(&d).await;
    let mut groups = mb.release_groups(mbid).await.map_err(up)?;
    groups.sort_by(|a, b| b.first_release_date.cmp(&a.first_release_date));
    Ok(ArtistInfo {
        genres: d.genre_names(),
        albums: groups
            .into_iter()
            .map(|g| AlbumInfo {
                cover_url: musicbrainz::cover_url(&g.id),
                year: g.first_release_date.as_deref().and_then(|d| d.get(..4)).and_then(|y| y.parse().ok()),
                album_type: g.primary_type.clone().unwrap_or_else(|| "Album".into()),
                mbid: g.id,
                title: g.title,
                secondary_types: g.secondary_types,
                status: None,
            })
            .collect(),
        artist_id: None,
        mbid: d.id,
        name: d.name,
        disambiguation: d.disambiguation,
        artist_type: d.artist_type,
        country: d.country,
        overview: bio.overview,
        image_url: bio.image_url,
        backdrop_url: bio.backdrop_url,
    })
}

/// The artist with each album's state in the library and in requests.
pub async fn artist_info(state: &AppState, mbid: &str) -> AppResult<ArtistInfo> {
    let cached = CACHE.lock().unwrap().get(mbid).filter(|(at, _)| at.elapsed() < CACHE_FOR).map(|(_, i)| i.clone());
    let mut info = match cached {
        Some(i) => i,
        None => {
            let i = artist_info_uncached(state, mbid).await?;
            CACHE.lock().unwrap().insert(mbid.to_string(), (Instant::now(), i.clone()));
            i
        }
    };
    let artist: Option<music::ArtistRow> = sqlx::query_as("SELECT * FROM artists WHERE mbid = ?").bind(mbid).fetch_optional(&state.db).await?;
    let (rows, files) = match &artist {
        Some(a) => (music::albums(&state.db, a.id).await?, music::album_files(&state.db, Some(a.id)).await?),
        None => (vec![], HashMap::new()),
    };
    info.artist_id = artist.as_ref().map(|a| a.id);
    let open: Vec<RequestRow> =
        sqlx::query_as("SELECT * FROM requests WHERE mbid = ? AND status IN ('pending','approved')").bind(mbid).fetch_all(&state.db).await?;
    for album in &mut info.albums {
        let row = rows.iter().find(|r| r.mbid == album.mbid);
        let f = row.and_then(|r| files.get(&r.id)).cloned().unwrap_or_default();
        let asked = open.iter().any(|r| match requested(r) {
            Some(list) => list.iter().any(|a| a.mbid == album.mbid),
            None => album.album_type == "Album" && album.secondary_types.is_empty(),
        });
        album.status = if f.complete() {
            Some("available")
        } else if f.files > 0 {
            Some("partial")
        } else if asked {
            Some("requested")
        } else if row.is_some_and(|r| r.monitored) && artist.as_ref().is_some_and(|a| a.monitored) {
            Some("wanted")
        } else {
            None
        };
    }
    Ok(info)
}

/// Each listed album's state in the library and in requests (Discover lists).
pub async fn mark_albums(state: &AppState, list: &mut [crate::listenbrainz::TrendingAlbum]) -> AppResult<()> {
    let albums: Vec<(String, i64, bool, bool, String, String)> = sqlx::query_as(
        "SELECT al.mbid, al.id, al.monitored AND ar.monitored, al.album_type = 'Album' AND al.secondary_types = '[]', ar.mbid, ar.name
         FROM albums al JOIN artists ar ON ar.id = al.artist_id",
    )
    .fetch_all(&state.db)
    .await?;
    let files = music::album_files(&state.db, None).await?;
    let open: Vec<RequestRow> =
        sqlx::query_as("SELECT * FROM requests WHERE mbid IS NOT NULL AND status IN ('pending','approved')").fetch_all(&state.db).await?;
    for item in list.iter_mut() {
        let row = albums.iter().find(|a| a.0 == item.release_group_mbid);
        let f = row.and_then(|a| files.get(&a.1)).cloned().unwrap_or_default();
        let asked = open.iter().filter(|r| r.mbid.as_deref() == Some(item.artist_mbid.as_str())).any(|r| match requested(r) {
            Some(list) => list.iter().any(|a| a.mbid == item.release_group_mbid),
            None => row.is_some_and(|a| a.3),
        });
        item.status = if f.complete() {
            Some("available")
        } else if f.files > 0 {
            Some("partial")
        } else if asked {
            Some("requested")
        } else if row.is_some_and(|a| a.2) {
            Some("wanted")
        } else {
            None
        };
    }
    Ok(())
}

// ------------------------------------------------------------------ asking

pub async fn create(state: &AppState, user: &User, mbid: &str, albums: Option<Vec<String>>) -> AppResult<RequestRow> {
    let mbid = mbid.trim().to_lowercase();
    let info = artist_info(state, &mbid).await?;
    let albums = albums.filter(|a| !a.is_empty());
    let chosen: Option<Vec<RequestedAlbum>> = match &albums {
        Some(ids) => {
            let mut list = Vec::new();
            for id in ids {
                let a = info
                    .albums
                    .iter()
                    .find(|a| &a.mbid == id)
                    .ok_or_else(|| bad("MusicBrainz doesn't list that as one of the artist's official albums or EPs (singles can't be requested)"))?;
                list.push(RequestedAlbum { mbid: a.mbid.clone(), title: a.title.clone() });
            }
            Some(list)
        }
        None => None,
    };
    // What it asks for that isn't already here or asked for.
    let wants = |a: &AlbumInfo| match &chosen {
        Some(list) => list.iter().any(|c| c.mbid == a.mbid),
        None => a.album_type == "Album" && a.secondary_types.is_empty(),
    };
    let targets: Vec<&AlbumInfo> = info.albums.iter().filter(|a| wants(a)).collect();
    if targets.is_empty() {
        return Err(bad(format!("{} has no studio albums on MusicBrainz: pick the albums you want", info.name)));
    }
    if targets.iter().all(|a| a.status == Some("available")) {
        return Err(AppError::Conflict("those albums are already in the library".into()));
    }
    if targets.iter().all(|a| matches!(a.status, Some("available" | "requested" | "wanted"))) {
        return Err(AppError::Conflict("those albums have already been asked for".into()));
    }
    let now = db::now();
    let id = sqlx::query(
        "INSERT INTO requests (user_id, media_type, tmdb_id, title, year, poster_url, status, created_at, updated_at, mbid, albums)
         VALUES (?, 'music', 0, ?, NULL, ?, 'pending', ?, ?, ?, ?)",
    )
    .bind(user.id)
    .bind(&info.name)
    .bind(&info.image_url)
    .bind(&now)
    .bind(&now)
    .bind(&mbid)
    .bind(chosen.as_ref().map(|c| serde_json::to_string(c).unwrap()))
    .execute(&state.db)
    .await?
    .last_insert_rowid();
    let what = match &chosen {
        Some(c) => c.iter().map(|a| a.title.as_str()).collect::<Vec<_>>().join(", "),
        None => "studio albums".into(),
    };
    history::add(
        &state.db,
        history::Entry {
            event: "requested",
            media_type: Some("music"),
            title: info.name.clone(),
            message: format!("{what}, requested by {}", user.username),
            ..Default::default()
        },
    )
    .await;
    let auto: bool = sqlx::query_scalar("SELECT auto_approve FROM users WHERE id = ?").bind(user.id).fetch_optional(&state.db).await?.unwrap_or(false);
    if auto || (user.is_admin() && state.settings().await.auto_approve_admin_requests) {
        return requests::approve(state, id, None, None, None).await;
    }
    requests::row(state, id).await
}

/// Add (or monitor) the artist, monitor what was asked for, and search for it.
pub async fn approve(state: &AppState, r: &RequestRow, profile: Option<i64>, root: Option<i64>, library: Option<i64>) -> AppResult<()> {
    let mbid = r.mbid.clone().ok_or_else(|| bad("this music request names no artist"))?;
    let chosen = requested(r);
    let existing: Option<music::ArtistRow> = sqlx::query_as("SELECT * FROM artists WHERE mbid = ?").bind(&mbid).fetch_optional(&state.db).await?;
    let artist_id = match existing {
        Some(a) => {
            sqlx::query("UPDATE artists SET monitored = 1, source = CASE WHEN source = 'scan' THEN 'request' ELSE source END WHERE id = ?")
                .bind(a.id)
                .execute(&state.db)
                .await?;
            a.id
        }
        None => {
            let (root_folder_id, lib_profile) = match root {
                Some(root) => (root, crate::libraries::of_root(&state.db, root).await?.and_then(|l| l.quality_profile_id)),
                None => {
                    let info = artist_info(state, &mbid).await?;
                    music_destination(state, &info.genres, library.or(r.library_id)).await?
                }
            };
            let profile = match profile.or(lib_profile) {
                Some(p) => p,
                None => crate::library::profiles(&state.db)
                    .await?
                    .into_iter()
                    .find(|p| p.kind == "audio")
                    .map(|p| p.id)
                    .ok_or_else(|| bad("create a music quality profile first"))?,
            };
            let opts = music::AddArtist {
                mbid: mbid.clone(),
                quality_profile_id: profile,
                root_folder_id,
                monitored: true,
                monitor: if chosen.is_some() { AlbumMonitor::None } else { AlbumMonitor::All },
                path: None,
                source: "request",
                monitor_new: "all",
            };
            let a = music::add_artist(state, &opts).await?;
            a.id
        }
    };
    // Monitor what was asked for.
    let rows = music::albums(&state.db, artist_id).await?;
    let targets: Vec<i64> = rows
        .iter()
        .filter(|a| match &chosen {
            Some(list) => list.iter().any(|c| c.mbid == a.mbid),
            None => is_studio_row(a),
        })
        .map(|a| a.id)
        .collect();
    for id in &targets {
        sqlx::query("UPDATE albums SET monitored = 1 WHERE id = ?").bind(id).execute(&state.db).await?;
    }
    let st = state.clone();
    tokio::spawn(async move {
        for id in &targets {
            let _ = music::ensure_tracks(&st, *id).await;
        }
        for id in targets {
            if let Err(e) = search::search_album(&st, id, Source::Auto).await {
                tracing::warn!("search after approval: {e}");
            }
        }
    });
    Ok(())
}

/// Where a new artist goes: the chosen music library, or the first whose genre rules match,
/// else the default one. Returns the root folder and the library's quality profile.
async fn music_destination(state: &AppState, genres: &[String], library_id: Option<i64>) -> AppResult<(i64, Option<i64>)> {
    let libs = crate::libraries::all(&state.db).await?;
    let facts = crate::tmdb_details::Facts { genres: genres.to_vec(), ..Default::default() };
    let lib = match library_id {
        Some(id) => Some(libs.iter().find(|l| l.id == id && l.kind == "music").ok_or_else(|| bad("no such music library"))?),
        None => crate::libraries::route(&libs, "music", Some(&facts)),
    };
    let lib = lib.ok_or_else(|| bad("add a music root folder first (Settings → Libraries)"))?;
    let root = lib.root_folders.first().ok_or_else(|| bad(format!("{} has no root folder yet (Settings → Libraries)", lib.name)))?;
    Ok((root.id, lib.quality_profile_id))
}

// ------------------------------------------------------------------ available

/// Mark this artist's approved requests "available" once every album they ask for is complete.
pub async fn refresh_availability(state: &AppState, mbid: &str) {
    if let Err(e) = refresh_inner(state, mbid).await {
        tracing::warn!("music request availability: {e}");
    }
}

async fn refresh_inner(state: &AppState, mbid: &str) -> AppResult<()> {
    let reqs: Vec<RequestRow> = sqlx::query_as("SELECT * FROM requests WHERE mbid = ? AND status = 'approved'").bind(mbid).fetch_all(&state.db).await?;
    if reqs.is_empty() {
        return Ok(());
    }
    let Some(artist) = sqlx::query_as::<_, music::ArtistRow>("SELECT * FROM artists WHERE mbid = ?").bind(mbid).fetch_optional(&state.db).await? else {
        return Ok(());
    };
    let rows = music::albums(&state.db, artist.id).await?;
    let files = music::album_files(&state.db, Some(artist.id)).await?;
    for r in reqs {
        let targets: Vec<&AlbumRow> = rows
            .iter()
            .filter(|a| match requested(&r) {
                Some(list) => list.iter().any(|c| c.mbid == a.mbid),
                None => is_studio_row(a) && a.released(),
            })
            .collect();
        let done = !targets.is_empty() && targets.iter().all(|a| files.get(&a.id).is_some_and(|f| f.complete()));
        if done {
            sqlx::query("UPDATE requests SET status = 'available', updated_at = ? WHERE id = ?").bind(db::now()).bind(r.id).execute(&state.db).await?;
        }
    }
    Ok(())
}

/// After files for an artist arrive (import or scan).
pub async fn artist_changed(state: &AppState, artist_id: i64) {
    if let Ok(a) = music::artist_row(&state.db, artist_id).await {
        refresh_availability(state, &a.mbid).await;
    }
}
