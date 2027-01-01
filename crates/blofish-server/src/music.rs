// crates/blofish-server/src/music.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Music library data: artists, albums and tracks.

//! Music library data: artists, their albums (MusicBrainz release groups) and the albums' tracks.
//!
//! An artist is added from MusicBrainz with its official albums and EPs. Which albums are wanted
//! is per album (`monitored`); new studio albums are monitored as they appear when the artist's
//! `monitor_new` is "all". Track lists come from one official release of each album (see
//! `musicbrainz::pick_release`) and are fetched lazily: right after adding for monitored albums,
//! when an album is opened or imported, and by the nightly refresh.

use crate::db;
use crate::error::{AppError, AppResult, bad};
use crate::history;
use crate::library::{self, MediaFile};
use crate::musicbrainz::{self, MusicBrainz};
use crate::naming;
use crate::quality;
use crate::state::AppState;
use serde::Deserialize;
use sqlx::SqlitePool;
use std::collections::HashMap;

pub use libfish_model::{Album, AlbumDetail, AlbumStatus, Artist, ArtistDetail, Track};

/// Track lists older than this are fetched again by the nightly refresh.
const TRACKS_MAX_AGE_DAYS: i64 = 30;

// ------------------------------------------------------------------ rows

#[derive(Debug, Clone, sqlx::FromRow)]
#[allow(dead_code)] // full DB row
pub struct ArtistRow {
    pub id: i64,
    pub mbid: String,
    pub name: String,
    pub sort_name: String,
    pub disambiguation: String,
    pub artist_type: Option<String>,
    pub country: Option<String>,
    pub overview: String,
    pub image_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub genres: String,
    pub monitored: bool,
    pub monitor_new: String,
    pub quality_profile_id: i64,
    pub root_folder_id: i64,
    pub path: String,
    pub source: String,
    pub refreshed_at: Option<String>,
    pub added_at: String,
}

impl ArtistRow {
    pub fn genres(&self) -> Vec<String> {
        serde_json::from_str(&self.genres).unwrap_or_default()
    }
}

#[derive(Debug, Clone, sqlx::FromRow)]
#[allow(dead_code)] // full DB row
pub struct AlbumRow {
    pub id: i64,
    pub artist_id: i64,
    pub mbid: String,
    pub title: String,
    pub disambiguation: String,
    pub album_type: String,
    pub secondary_types: String,
    pub release_date: Option<String>,
    pub cover_url: Option<String>,
    pub monitored: bool,
    pub release_mbid: Option<String>,
    pub tracks_refreshed_at: Option<String>,
    pub last_search_at: Option<String>,
    pub added_at: String,
}

impl AlbumRow {
    pub fn year(&self) -> Option<i64> {
        self.release_date.as_deref().and_then(|d| d.get(..4)).and_then(|y| y.parse().ok())
    }

    pub fn secondary_types(&self) -> Vec<String> {
        serde_json::from_str(&self.secondary_types).unwrap_or_default()
    }

    /// Out already (an album without a date counts as out).
    pub fn released(&self) -> bool {
        let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
        self.release_date.as_deref().is_none_or(|d| d.is_empty() || d <= today.as_str())
    }

    pub fn display(&self) -> String {
        match self.year() {
            Some(y) => format!("{} ({y})", self.title),
            None => self.title.clone(),
        }
    }
}

#[derive(Debug, Clone, sqlx::FromRow)]
#[allow(dead_code)] // full DB row
pub struct TrackRow {
    pub id: i64,
    pub album_id: i64,
    pub mbid: Option<String>,
    pub disc: i64,
    pub number: i64,
    pub title: String,
    pub duration_ms: Option<i64>,
    pub file_path: Option<String>,
    pub file_size: Option<i64>,
    pub file_quality: Option<String>,
    pub file_imported_at: Option<String>,
    #[sqlx(default)]
    pub bit_depth: Option<i64>,
    #[sqlx(default)]
    pub sample_rate: Option<i64>,
}

pub async fn artist_row(db: &SqlitePool, id: i64) -> AppResult<ArtistRow> {
    Ok(sqlx::query_as("SELECT * FROM artists WHERE id = ?").bind(id).fetch_one(db).await?)
}

pub async fn album_row(db: &SqlitePool, id: i64) -> AppResult<AlbumRow> {
    Ok(sqlx::query_as("SELECT * FROM albums WHERE id = ?").bind(id).fetch_one(db).await?)
}

pub async fn albums(db: &SqlitePool, artist_id: i64) -> AppResult<Vec<AlbumRow>> {
    Ok(sqlx::query_as("SELECT * FROM albums WHERE artist_id = ? ORDER BY release_date IS NULL, release_date, title").bind(artist_id).fetch_all(db).await?)
}

pub async fn tracks(db: &SqlitePool, album_id: i64) -> AppResult<Vec<TrackRow>> {
    Ok(sqlx::query_as("SELECT * FROM tracks WHERE album_id = ? ORDER BY disc, number").bind(album_id).fetch_all(db).await?)
}

/// Albums in downloads that are still running.
pub async fn downloading_album_ids(db: &SqlitePool) -> AppResult<Vec<i64>> {
    let rows: Vec<String> = sqlx::query_scalar("SELECT album_ids FROM downloads WHERE status IN ('queued','downloading','importing')").fetch_all(db).await?;
    Ok(rows.iter().flat_map(|r| serde_json::from_str::<Vec<i64>>(r).unwrap_or_default()).collect())
}

// ------------------------------------------------------------------ what the API returns

/// How far along an album is, from its tracks.
#[derive(Debug, Clone, Default)]
pub struct AlbumFiles {
    pub tracks: i64,
    pub files: i64,
    pub size: i64,
    /// The worst quality among its files: what an upgrade has to beat.
    pub quality: Option<String>,
}

impl AlbumFiles {
    pub fn complete(&self) -> bool {
        self.tracks > 0 && self.files >= self.tracks
    }
}

/// Files per album, for every album (or one artist's).
pub async fn album_files(db: &SqlitePool, artist_id: Option<i64>) -> AppResult<HashMap<i64, AlbumFiles>> {
    let rows: Vec<(i64, Option<i64>, Option<String>)> = sqlx::query_as(
        "SELECT t.album_id, t.file_size, CASE WHEN t.file_path IS NULL THEN NULL ELSE COALESCE(t.file_quality, 'unknown') END
         FROM tracks t JOIN albums a ON a.id = t.album_id WHERE ?1 IS NULL OR a.artist_id = ?1",
    )
    .bind(artist_id)
    .fetch_all(db)
    .await?;
    let mut out: HashMap<i64, AlbumFiles> = HashMap::new();
    for (album, size, q) in rows {
        let f = out.entry(album).or_default();
        f.tracks += 1;
        if let Some(q) = q {
            f.files += 1;
            f.size += size.unwrap_or(0);
            if f.quality.as_deref().is_none_or(|cur| quality::by_id(&q).rank < quality::by_id(cur).rank) {
                f.quality = Some(q);
            }
        }
    }
    Ok(out)
}

pub fn album_status(a: &AlbumRow, f: &AlbumFiles, downloading: bool) -> AlbumStatus {
    if f.complete() {
        AlbumStatus::Downloaded
    } else if downloading {
        AlbumStatus::Downloading
    } else if f.files > 0 {
        AlbumStatus::Partial
    } else if !a.released() {
        AlbumStatus::Unreleased
    } else {
        AlbumStatus::Missing
    }
}

pub fn artist_api(r: ArtistRow, albums: &[AlbumRow], files: &HashMap<i64, AlbumFiles>) -> Artist {
    let mine: Vec<&AlbumRow> = albums.iter().filter(|a| a.artist_id == r.id).collect();
    let counted: Vec<&&AlbumRow> = mine.iter().filter(|a| a.monitored || files.get(&a.id).is_some_and(|f| f.files > 0)).collect();
    let file = |a: &AlbumRow| files.get(&a.id).cloned().unwrap_or_default();
    Artist {
        genres: r.genres(),
        album_count: counted.iter().filter(|a| a.released() || file(a).files > 0).count() as i64,
        album_file_count: counted.iter().filter(|a| file(a).complete()).count() as i64,
        track_file_count: mine.iter().map(|a| file(a).files).sum(),
        size_on_disk: mine.iter().map(|a| file(a).size).sum(),
        id: r.id,
        mbid: r.mbid,
        name: r.name,
        sort_name: r.sort_name,
        disambiguation: r.disambiguation,
        artist_type: r.artist_type,
        country: r.country,
        overview: r.overview,
        image_url: r.image_url,
        backdrop_url: r.backdrop_url,
        monitored: r.monitored,
        monitor_new: r.monitor_new,
        quality_profile_id: r.quality_profile_id,
        root_folder_id: r.root_folder_id,
        path: r.path,
        added_at: r.added_at,
    }
}

pub async fn artist(db: &SqlitePool, id: i64) -> AppResult<Artist> {
    let r = artist_row(db, id).await?;
    let albums = albums(db, id).await?;
    let files = album_files(db, Some(id)).await?;
    Ok(artist_api(r, &albums, &files))
}

pub fn album_api(a: AlbumRow, f: &AlbumFiles, downloading: bool) -> Album {
    Album {
        status: album_status(&a, f, downloading),
        year: a.year(),
        secondary_types: a.secondary_types(),
        track_count: f.tracks,
        track_file_count: f.files,
        size_on_disk: f.size,
        quality: f.quality.as_deref().map(|q| quality::by_id(q).into()),
        id: a.id,
        artist_id: a.artist_id,
        mbid: a.mbid,
        title: a.title,
        disambiguation: a.disambiguation,
        album_type: a.album_type,
        release_date: a.release_date,
        cover_url: a.cover_url,
        monitored: a.monitored,
    }
}

pub async fn artist_detail(db: &SqlitePool, id: i64) -> AppResult<ArtistDetail> {
    let r = artist_row(db, id).await?;
    let rows = albums(db, id).await?;
    let files = album_files(db, Some(id)).await?;
    let dl = downloading_album_ids(db).await?;
    let artist = artist_api(r, &rows, &files);
    let albums = rows
        .into_iter()
        .rev() // newest first
        .map(|a| {
            let f = files.get(&a.id).cloned().unwrap_or_default();
            let busy = dl.contains(&a.id);
            album_api(a, &f, busy)
        })
        .collect();
    Ok(ArtistDetail { artist, albums })
}

pub async fn album_detail(db: &SqlitePool, id: i64) -> AppResult<AlbumDetail> {
    let a = album_row(db, id).await?;
    let artist = artist_row(db, a.artist_id).await?;
    let ts = tracks(db, id).await?;
    let files = album_files(db, Some(a.artist_id)).await?;
    let f = files.get(&id).cloned().unwrap_or_default();
    let busy = downloading_album_ids(db).await?.contains(&id);
    Ok(AlbumDetail {
        album: album_api(a, &f, busy),
        artist_name: artist.name,
        tracks: ts
            .into_iter()
            .map(|t| Track {
                file: t.file_path.as_ref().map(|p| MediaFile {
                    path: p.clone(),
                    size: t.file_size.unwrap_or(0),
                    quality: quality::by_id(t.file_quality.as_deref().unwrap_or("unknown")).into(),
                    imported_at: t.file_imported_at.clone().unwrap_or_default(),
                }),
                id: t.id,
                disc: t.disc,
                number: t.number,
                title: t.title,
                duration_ms: t.duration_ms,
            })
            .collect(),
    })
}

// ------------------------------------------------------------------ adding

/// Which of a new artist's albums to monitor.
#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum AlbumMonitor {
    /// Every studio album (EPs, live albums and compilations can be picked by hand).
    #[default]
    All,
    /// Only the newest studio album.
    Latest,
    /// Only albums that aren't out yet.
    Future,
    None,
}

pub struct AddArtist {
    pub mbid: String,
    pub quality_profile_id: i64,
    pub root_folder_id: i64,
    pub monitored: bool,
    pub monitor: AlbumMonitor,
    /// Use this folder instead of "<root>/<Artist>" (for folders already on disk).
    pub path: Option<String>,
    /// How it got here: "user", "request" or "scan" (see migrations/0004_library_source.sql).
    pub source: &'static str,
    /// New albums later: "all" (studio albums) or "none".
    pub monitor_new: &'static str,
}

pub fn mb(state: &AppState) -> MusicBrainz {
    MusicBrainz::new(state.http.clone())
}

pub async fn add_artist(state: &AppState, o: &AddArtist) -> AppResult<ArtistRow> {
    if let Some(id) = sqlx::query_scalar::<_, i64>("SELECT id FROM artists WHERE mbid = ?").bind(&o.mbid).fetch_optional(&state.db).await? {
        return Err(AppError::Conflict(format!("artist is already in the library (id {id})")));
    }
    let profile = library::profile(&state.db, o.quality_profile_id).await.map_err(|_| bad("unknown quality profile"))?;
    if profile.kind != "audio" {
        return Err(bad(format!("{} is a video profile: pick a music profile", profile.name)));
    }
    let root = library::root_folder(&state.db, o.root_folder_id).await.map_err(|_| bad("unknown root folder"))?;
    if root.media_type != "music" {
        return Err(bad("that root folder isn't for music"));
    }
    let mb = mb(state);
    let d = mb.artist(&o.mbid).await.map_err(|e| AppError::Upstream(format!("{e:#}")))?;
    let bio = mb.bio(&d).await;
    let path = match &o.path {
        Some(p) => p.clone(),
        None => library::join(&root.path, &naming::artist_folder(&state.settings().await, &naming::Artist { name: &d.name, mbid: &d.id })),
    };
    // Everything from MusicBrainz first, then the artist and its albums in one go: an artist
    // without its albums (a restart in between) would match nothing.
    let groups = mb.release_groups(&d.id).await.map_err(|e| AppError::Upstream(format!("{e:#}")))?;
    let mut tx = state.db.begin().await?;
    let id = sqlx::query(
        "INSERT INTO artists (mbid, name, sort_name, disambiguation, artist_type, country, overview, image_url, backdrop_url, genres,
         monitored, quality_profile_id, root_folder_id, path, added_at, source, monitor_new, refreshed_at) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
    )
    .bind(&d.id)
    .bind(&d.name)
    .bind(&d.sort_name)
    .bind(&d.disambiguation)
    .bind(&d.artist_type)
    .bind(&d.country)
    .bind(&bio.overview)
    .bind(&bio.image_url)
    .bind(&bio.backdrop_url)
    .bind(serde_json::to_string(&d.genre_names()).unwrap())
    .bind(o.monitored)
    .bind(o.quality_profile_id)
    .bind(o.root_folder_id)
    .bind(&path)
    .bind(db::now())
    .bind(o.source)
    .bind(o.monitor_new)
    .bind(db::now())
    .execute(&mut *tx)
    .await?
    .last_insert_rowid();
    write_albums(&mut tx, id, o.monitored, o.monitor_new, &[], &groups, Some(o.monitor)).await?;
    tx.commit().await?;
    artist_row(&state.db, id).await
}

// ------------------------------------------------------------------ refreshing

/// Refresh an artist from MusicBrainz and Wikipedia: details, then albums. An artist found on
/// disk that isn't linked with MusicBrainz yet is left to the linking (music_scan).
pub async fn refresh_artist(state: &AppState, id: i64) -> AppResult<()> {
    let a = artist_row(&state.db, id).await?;
    if crate::music_scan::is_local(&a.mbid) {
        return Ok(());
    }
    let mb = mb(state);
    let d = mb.artist(&a.mbid).await.map_err(|e| AppError::Upstream(format!("{e:#}")))?;
    let bio = mb.bio(&d).await;
    sqlx::query(
        "UPDATE artists SET name = ?, sort_name = ?, disambiguation = ?, artist_type = ?, country = ?, genres = ?,
         overview = CASE WHEN ? = '' THEN overview ELSE ? END, image_url = COALESCE(?, image_url), backdrop_url = COALESCE(?, backdrop_url)
         WHERE id = ?",
    )
    .bind(&d.name)
    .bind(&d.sort_name)
    .bind(&d.disambiguation)
    .bind(&d.artist_type)
    .bind(&d.country)
    .bind(serde_json::to_string(&d.genre_names()).unwrap())
    .bind(&bio.overview)
    .bind(&bio.overview)
    .bind(&bio.image_url)
    .bind(&bio.backdrop_url)
    .bind(id)
    .execute(&state.db)
    .await?;
    refresh_albums(state, id, None).await
}

/// Pull the artist's albums. New albums are monitored per `initial` when the artist is first
/// added; later, new studio albums are monitored when the artist is monitored and its
/// `monitor_new` is "all". Albums MusicBrainz dropped are removed unless they have files.
pub async fn refresh_albums(state: &AppState, artist_id: i64, initial: Option<AlbumMonitor>) -> AppResult<()> {
    let a = artist_row(&state.db, artist_id).await?;
    let groups = mb(state).release_groups(&a.mbid).await.map_err(|e| AppError::Upstream(format!("{e:#}")))?;
    let existing = albums(&state.db, artist_id).await?;
    let mut tx = state.db.begin().await?;
    sqlx::query("UPDATE artists SET refreshed_at = ? WHERE id = ?").bind(db::now()).bind(artist_id).execute(&mut *tx).await?;
    write_albums(&mut tx, artist_id, a.monitored, &a.monitor_new, &existing, &groups, initial).await?;
    // Folders of this artist that matched none of its albums: try them again with these.
    sqlx::query("UPDATE music_files SET status = 'new', reason = NULL WHERE status = 'unmatched' AND top = ?").bind(&a.path).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

/// Merge the artist's albums found on disk (local ids) into its MusicBrainz albums of the same
/// title that have no files: the disk's album takes over the MusicBrainz id, title and dates and
/// keeps its tracks and files (MusicBrainz's track list replaces its own later).
pub async fn adopt_albums(state: &AppState, artist_id: i64) -> AppResult<usize> {
    let artist = artist_row(&state.db, artist_id).await?;
    let rows = albums(&state.db, artist_id).await?;
    let files = album_files(&state.db, Some(artist_id)).await?;
    let has_files = |a: &AlbumRow| files.get(&a.id).is_some_and(|f| f.files > 0);
    let mut taken: Vec<i64> = Vec::new();
    let mut adopted = 0;
    for local in rows.iter().filter(|a| crate::music_scan::is_local(&a.mbid) && has_files(a)) {
        let Some(mb) = rows
            .iter()
            .filter(|r| !crate::music_scan::is_local(&r.mbid) && !has_files(r) && !taken.contains(&r.id))
            .filter(|r| crate::music_release::album_matches(&local.title, &r.title, &artist.name))
            .min_by_key(|r| (r.secondary_types != "[]", r.album_type != "Album", r.release_date.clone()))
        else {
            continue;
        };
        taken.push(mb.id);
        let mut tx = state.db.begin().await?;
        sqlx::query("DELETE FROM albums WHERE id = ?").bind(mb.id).execute(&mut *tx).await?;
        sqlx::query(
            "UPDATE albums SET mbid = ?, title = ?, disambiguation = ?, album_type = ?, secondary_types = ?, release_date = COALESCE(?, release_date),
               cover_url = ?, tracks_refreshed_at = NULL WHERE id = ?",
        )
        .bind(&mb.mbid)
        .bind(&mb.title)
        .bind(&mb.disambiguation)
        .bind(&mb.album_type)
        .bind(&mb.secondary_types)
        .bind(&mb.release_date)
        .bind(musicbrainz::cover_url(&mb.mbid))
        .bind(local.id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        adopted += 1;
    }
    Ok(adopted)
}

/// Save an artist's albums (release groups). New albums are monitored per `initial` when the
/// artist is first added; later, new studio albums when the artist is monitored and its
/// `monitor_new` is "all". Albums MusicBrainz dropped are removed unless they have files.
async fn write_albums(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    artist_id: i64,
    artist_monitored: bool,
    monitor_new: &str,
    existing: &[AlbumRow],
    groups: &[musicbrainz::ReleaseGroup],
    initial: Option<AlbumMonitor>,
) -> AppResult<()> {
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let is_studio = |g: &musicbrainz::ReleaseGroup| g.primary_type.as_deref() == Some("Album") && g.secondary_types.is_empty();
    let latest_studio = groups
        .iter()
        .filter(|g| is_studio(g))
        .filter(|g| g.first_release_date.as_deref().is_some_and(|d| !d.is_empty() && d <= today.as_str()))
        .max_by(|x, y| x.first_release_date.cmp(&y.first_release_date))
        .map(|g| g.id.clone());
    for g in groups {
        let date = g.first_release_date.clone().filter(|d| !d.is_empty());
        let upcoming = date.as_deref().is_none_or(|d| d > today.as_str());
        let monitored = match initial {
            Some(AlbumMonitor::All) => is_studio(g),
            Some(AlbumMonitor::Latest) => latest_studio.as_deref() == Some(g.id.as_str()),
            Some(AlbumMonitor::Future) => is_studio(g) && upcoming,
            Some(AlbumMonitor::None) => false,
            None => artist_monitored && monitor_new == "all" && is_studio(g),
        };
        sqlx::query(
            "INSERT INTO albums (artist_id, mbid, title, disambiguation, album_type, secondary_types, release_date, cover_url, monitored, added_at)
             VALUES (?,?,?,?,?,?,?,?,?,?)
             ON CONFLICT(artist_id, mbid) DO UPDATE SET title = excluded.title, disambiguation = excluded.disambiguation,
               album_type = excluded.album_type, secondary_types = excluded.secondary_types, release_date = excluded.release_date",
        )
        .bind(artist_id)
        .bind(&g.id)
        .bind(&g.title)
        .bind(&g.disambiguation)
        .bind(g.primary_type.as_deref().unwrap_or("Album"))
        .bind(serde_json::to_string(&g.secondary_types).unwrap())
        .bind(&date)
        .bind(musicbrainz::cover_url(&g.id))
        .bind(monitored)
        .bind(db::now())
        .execute(&mut **tx)
        .await?;
    }
    for gone in existing.iter().filter(|x| !groups.iter().any(|g| g.id == x.mbid)) {
        sqlx::query("DELETE FROM albums WHERE id = ? AND NOT EXISTS (SELECT 1 FROM tracks WHERE album_id = albums.id AND file_path IS NOT NULL)")
            .bind(gone.id)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

/// Fetch an album's track list. Tracks that keep their disc and number keep their files; tracks
/// gone from the list are dropped unless they have a file.
pub async fn refresh_tracks(state: &AppState, album_id: i64) -> AppResult<()> {
    let a = album_row(&state.db, album_id).await?;
    // Found on disk, not on MusicBrainz: its files' track list is all there is.
    if crate::music_scan::is_local(&a.mbid) {
        return Ok(());
    }
    let found = mb(state).tracks(&a.mbid).await.map_err(|e| AppError::Upstream(format!("{e:#}")))?;
    store_tracks(state, album_id, found.as_ref()).await
}

/// Fetch several of an artist's track lists: by the artist's releases when that's fewer
/// requests (see `MusicBrainz::tracks_by_artist`), else album by album. Returns how many
/// MusicBrainz requests it may have used at most (for the scan's budget).
pub async fn refresh_track_lists(state: &AppState, artist_id: i64, album_ids: &[i64], max_requests: usize) -> AppResult<usize> {
    if album_ids.is_empty() {
        return Ok(0);
    }
    let artist = artist_row(&state.db, artist_id).await?;
    let mut rows = Vec::new();
    for id in album_ids {
        rows.push(album_row(&state.db, *id).await?);
    }
    if rows.len() >= 3 {
        let wanted: Vec<String> = rows.iter().map(|a| a.mbid.clone()).collect();
        let bulk =
            mb(state).tracks_by_artist(&artist.mbid, &wanted, max_requests.min(rows.len() - 1)).await.map_err(|e| AppError::Upstream(format!("{e:#}")))?;
        if let Some(found) = bulk {
            for a in &rows {
                store_tracks(state, a.id, found.get(&a.mbid)).await?;
            }
            return Ok(rows.len() - 1);
        }
    }
    let mut used = 1; // the page tracks_by_artist may have asked for
    for a in rows.iter().take(max_requests.saturating_sub(1).max(1)) {
        refresh_tracks(state, a.id).await?;
        used += 1;
    }
    Ok(used)
}

/// Save an album's track list: tracks that keep their disc and number keep their files; tracks
/// gone from the list are dropped unless they have a file.
async fn store_tracks(state: &AppState, album_id: i64, found: Option<&(String, Vec<musicbrainz::TrackInfo>)>) -> AppResult<()> {
    let mut tx = state.db.begin().await?;
    if let Some((release, list)) = found {
        for t in list {
            sqlx::query(
                "INSERT INTO tracks (album_id, mbid, disc, number, title, duration_ms) VALUES (?,?,?,?,?,?)
                 ON CONFLICT(album_id, disc, number) DO UPDATE SET mbid = excluded.mbid, title = excluded.title, duration_ms = excluded.duration_ms",
            )
            .bind(album_id)
            .bind(&t.mbid)
            .bind(t.disc)
            .bind(t.number)
            .bind(&t.title)
            .bind(t.duration_ms)
            .execute(&mut *tx)
            .await?;
        }
        let keep: Vec<(i64, i64)> = list.iter().map(|t| (t.disc, t.number)).collect();
        let current: Vec<(i64, i64, i64, bool)> =
            sqlx::query_as("SELECT id, disc, number, file_path IS NOT NULL FROM tracks WHERE album_id = ?").bind(album_id).fetch_all(&mut *tx).await?;
        for (id, disc, number, has_file) in current {
            if !has_file && !keep.contains(&(disc, number)) {
                sqlx::query("DELETE FROM tracks WHERE id = ?").bind(id).execute(&mut *tx).await?;
            }
        }
        sqlx::query("UPDATE albums SET release_mbid = ? WHERE id = ?").bind(release).bind(album_id).execute(&mut *tx).await?;
    }
    sqlx::query("UPDATE albums SET tracks_refreshed_at = ? WHERE id = ?").bind(db::now()).bind(album_id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

/// Fetch the track list if it has never been fetched.
pub async fn ensure_tracks(state: &AppState, album_id: i64) -> AppResult<()> {
    let a = album_row(&state.db, album_id).await?;
    if a.tracks_refreshed_at.is_none() && !crate::music_scan::is_local(&a.mbid) {
        refresh_tracks(state, album_id).await?;
    }
    Ok(())
}

/// Albums whose track lists are wanted (monitored, or with files) and missing or old.
async fn stale_track_lists(db: &SqlitePool, artist_id: Option<i64>) -> AppResult<Vec<i64>> {
    Ok(sqlx::query_scalar(
        "SELECT a.id FROM albums a WHERE (?1 IS NULL OR a.artist_id = ?1) AND a.mbid NOT LIKE 'local:%'
           AND (a.monitored = 1 OR EXISTS (SELECT 1 FROM tracks t WHERE t.album_id = a.id AND t.file_path IS NOT NULL))
           AND (a.tracks_refreshed_at IS NULL OR a.tracks_refreshed_at < ?2)
         ORDER BY a.tracks_refreshed_at IS NOT NULL, a.release_date DESC",
    )
    .bind(artist_id)
    .bind(db::ago(chrono::Duration::days(TRACKS_MAX_AGE_DAYS)))
    .fetch_all(db)
    .await?)
}

/// Fetch the track lists an artist's albums need, in the background (one MusicBrainz request a
/// second, so a big discography takes a while).
pub fn fetch_tracks_later(state: &AppState, artist_id: i64) {
    let state = state.clone();
    tokio::spawn(async move {
        let ids = match stale_track_lists(&state.db, Some(artist_id)).await {
            Ok(ids) => ids,
            Err(e) => return tracing::warn!("track lists for artist {artist_id}: {e}"),
        };
        if let Err(e) = refresh_track_lists(&state, artist_id, &ids, usize::MAX).await {
            tracing::warn!(artist = artist_id, "track lists: {e}");
        }
    });
}

/// Task: refresh the artists not refreshed for a day (details and albums), then the track lists
/// that need it. (The task also runs soon after every start; this keeps restarts from asking
/// MusicBrainz about the whole library again.)
pub async fn refresh_all(state: &AppState) -> anyhow::Result<String> {
    // (Artists found on disk and not linked yet are the linking's: see music_scan.)
    let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM artists WHERE refreshed_at < ? AND mbid NOT LIKE 'local:%' ORDER BY refreshed_at")
        .bind(db::ago(chrono::Duration::hours(20)))
        .fetch_all(&state.db)
        .await?;
    let mut failed = 0;
    for id in &ids {
        if let Err(e) = refresh_artist(state, *id).await {
            tracing::warn!(artist = id, "refresh failed: {e}");
            failed += 1;
        }
    }
    let albums = stale_track_lists(&state.db, None).await?;
    let mut by_artist: HashMap<i64, Vec<i64>> = HashMap::new();
    for id in &albums {
        if let Ok(a) = album_row(&state.db, *id).await {
            by_artist.entry(a.artist_id).or_default().push(*id);
        }
    }
    let mut track_lists = 0;
    for (artist_id, ids) in by_artist {
        match refresh_track_lists(state, artist_id, &ids, usize::MAX).await {
            Ok(_) => track_lists += ids.len(),
            Err(e) => tracing::warn!(artist = artist_id, "track lists: {e}"),
        }
    }
    Ok(format!("refreshed {} artists ({failed} failed), {track_lists} track lists", ids.len() - failed))
}

// ------------------------------------------------------------------ wanted

/// Whether an album still needs files: missing tracks, or a profile that wants better.
pub fn album_wanted(f: &AlbumFiles, profile: &library::QualityProfile) -> bool {
    !f.complete() || f.quality.as_deref().is_some_and(|q| profile.wants_upgrade(q))
}

/// Monitored, released albums of monitored artists that need files (missing or upgrades), with
/// their artist.
pub async fn wanted_albums(db: &SqlitePool, upgrades: bool) -> AppResult<Vec<(AlbumRow, ArtistRow, AlbumFiles)>> {
    let artists: Vec<ArtistRow> = sqlx::query_as("SELECT * FROM artists WHERE monitored = 1").fetch_all(db).await?;
    let profiles: HashMap<i64, library::QualityProfile> = library::profiles(db).await?.into_iter().map(|p| (p.id, p)).collect();
    let rows: Vec<AlbumRow> = sqlx::query_as(
        "SELECT a.* FROM albums a JOIN artists ar ON ar.id = a.artist_id WHERE ar.monitored = 1 AND a.monitored = 1 ORDER BY a.release_date DESC",
    )
    .fetch_all(db)
    .await?;
    let files = album_files(db, None).await?;
    let mut out = Vec::new();
    for a in rows.into_iter().filter(|a| a.released()) {
        let Some(artist) = artists.iter().find(|x| x.id == a.artist_id) else { continue };
        let Some(p) = profiles.get(&artist.quality_profile_id) else { continue };
        let f = files.get(&a.id).cloned().unwrap_or_default();
        let missing = f.files == 0 || !f.complete();
        let include = if upgrades { !missing && album_wanted(&f, p) } else { missing };
        if include {
            out.push((a, artist.clone(), f));
        }
    }
    Ok(out)
}

// ------------------------------------------------------------------ deleting

pub async fn delete_artist(state: &AppState, id: i64, delete_files: bool) -> AppResult<()> {
    let a = artist_row(&state.db, id).await?;
    sqlx::query("DELETE FROM artists WHERE id = ?").bind(id).execute(&state.db).await?;
    if delete_files
        && !a.path.is_empty()
        && a.path != "/"
        && let Err(e) = tokio::fs::remove_dir_all(&a.path).await
        && e.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!("delete {}: {e}", a.path);
    }
    history::add(&state.db, history::Entry { event: "deleted", media_type: Some("music"), title: a.name, ..Default::default() }).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn album(date: Option<&str>, kind: &str, secondary: &str) -> AlbumRow {
        AlbumRow {
            id: 1,
            artist_id: 1,
            mbid: "x".into(),
            title: "OK Computer".into(),
            disambiguation: String::new(),
            album_type: kind.into(),
            secondary_types: secondary.into(),
            release_date: date.map(Into::into),
            cover_url: None,
            monitored: true,
            release_mbid: None,
            tracks_refreshed_at: None,
            last_search_at: None,
            added_at: String::new(),
        }
    }

    #[test]
    fn albums() {
        let a = album(Some("1997-05-21"), "Album", "[]");
        assert!(a.released());
        assert_eq!(a.display(), "OK Computer (1997)");
        assert_eq!(album(None, "Album", "[\"Live\"]").secondary_types(), vec!["Live"]);
        assert!(!album(Some("2999-01-01"), "Album", "[]").released());
        assert!(album(None, "EP", "[]").released());
    }

    #[test]
    fn statuses() {
        let a = album(Some("1997"), "Album", "[]");
        let f = |tracks, files| AlbumFiles { tracks, files, size: 0, quality: None };
        assert_eq!(album_status(&a, &f(12, 12), false), AlbumStatus::Downloaded);
        assert_eq!(album_status(&a, &f(12, 3), false), AlbumStatus::Partial);
        assert_eq!(album_status(&a, &f(12, 3), true), AlbumStatus::Downloading);
        assert_eq!(album_status(&a, &f(0, 0), false), AlbumStatus::Missing);
        assert_eq!(album_status(&album(Some("2999"), "Album", "[]"), &f(0, 0), false), AlbumStatus::Unreleased);
    }
}
