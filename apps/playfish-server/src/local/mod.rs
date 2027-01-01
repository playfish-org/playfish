// apps/playfish-server/src/local/mod.rs
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Playfish's own library, for when there's no Blofish: its libraries, and the titles in them.

//! Playfish's own library, for when there's no Blofish. An admin makes libraries (movies, series
//! or music) of media folders; the scan (scan.rs) finds what's in them, the same way Blofish's
//! scan does (libfish-scan), and matches movies and series on TMDB when there's a key. What it
//! serves has the same shape as Blofish's library (libfish-model), so the rest of Playfish doesn't
//! know which one it plays.
//!
//! Titles not on TMDB (or with no key) are kept as they are: named after their file or folder,
//! with a frame from the video as their picture. Music goes by its folders and tags only.

pub mod admin;
pub mod scan;

use libfish_model::{
    Album, AlbumDetail, AlbumStatus, Artist, ArtistDetail, Episode, EpisodeStatus, Library, ListFacts, MediaFile, Movie, MovieStatus, RootFolder, SeasonGroup,
    Series, SeriesDetail, Track,
};
use libfish_scan::quality;
use libfish_scan::tmdb::{Facts, Tmdb, Trailer};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::collections::HashMap;
use std::path::PathBuf;

/// The kinds of library Playfish keeps itself.
pub const KINDS: &[&str] = &["movie", "tv", "music"];

/// A TMDB key built into the binary (`PLAYFISH_TMDB_API_KEY` when it was built), so a library
/// gets posters without one; a key in the settings (or the environment) wins.
const BUILT_IN_KEY: Option<&str> = option_env!("PLAYFISH_TMDB_API_KEY");

pub fn has_built_in_key() -> bool {
    BUILT_IN_KEY.is_some_and(|k| !k.trim().is_empty())
}

/// The TMDB key that comes with Playfish (PLAYFISH_TMDB_API_KEY, else the built-in one), if any.
pub fn given_tmdb_key() -> Option<String> {
    crate::env("TMDB_API_KEY").or_else(|| BUILT_IN_KEY.map(str::to_string)).map(|k| k.trim().to_string()).filter(|k| !k.is_empty())
}

#[derive(Clone)]
pub struct Local {
    pub db: SqlitePool,
    http: reqwest::Client,
    /// Frames from videos, as the pictures of titles that aren't on TMDB.
    pub frames: PathBuf,
}

/// Not in the library (deleted, or never was): a 404, as with Blofish.
fn not_found() -> anyhow::Error {
    anyhow::Error::new(blofish_client::NotFound)
}

fn file(path: String, size: i64, q: &str, at: &str) -> MediaFile {
    MediaFile { path, size, quality: quality::by_id(q).into(), imported_at: at.to_string() }
}

fn facts(json: &Option<String>) -> ListFacts {
    let f: Facts = json.as_deref().and_then(|j| serde_json::from_str(j).ok()).unwrap_or_default();
    ListFacts { genres: f.genres, language: f.language, certification: f.certification }
}

pub fn slug(name: &str) -> String {
    let s: String = name.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { '-' }).collect();
    s.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-")
}

#[derive(sqlx::FromRow)]
struct MovieRow {
    id: i64,
    folder_id: i64,
    path: String,
    file_path: String,
    file_size: i64,
    file_quality: String,
    title: String,
    year: Option<i64>,
    overview: String,
    poster_url: Option<String>,
    backdrop_url: Option<String>,
    tmdb_id: Option<i64>,
    imdb_id: Option<String>,
    facts: Option<String>,
    added_at: String,
}

impl From<MovieRow> for Movie {
    fn from(r: MovieRow) -> Movie {
        Movie {
            id: r.id,
            tmdb_id: r.tmdb_id,
            imdb_id: r.imdb_id,
            title: r.title,
            year: r.year,
            overview: r.overview,
            poster_url: r.poster_url,
            backdrop_url: r.backdrop_url,
            monitored: false,
            quality_profile_id: 0,
            root_folder_id: r.folder_id,
            path: r.path,
            status: MovieStatus::Downloaded,
            file: Some(file(r.file_path, r.file_size, &r.file_quality, &r.added_at)),
            added_at: r.added_at,
            facts: facts(&r.facts),
        }
    }
}

#[derive(sqlx::FromRow)]
struct SeriesRow {
    id: i64,
    folder_id: i64,
    path: String,
    title: String,
    year: Option<i64>,
    overview: String,
    poster_url: Option<String>,
    backdrop_url: Option<String>,
    status: String,
    tmdb_id: Option<i64>,
    facts: Option<String>,
    added_at: String,
    /// Episodes (without specials), and their files' bytes.
    episodes: i64,
    size: i64,
}

const SERIES: &str = "SELECT s.id, s.folder_id, s.path, s.title, s.year, s.overview, s.poster_url, s.backdrop_url, s.status, s.tmdb_id, s.facts, s.added_at,
       (SELECT COUNT(*) FROM media_episodes e WHERE e.series_id = s.id AND e.season > 0) AS episodes,
       (SELECT COALESCE(SUM(size), 0) FROM (SELECT DISTINCT file_path, file_size AS size FROM media_episodes e WHERE e.series_id = s.id)) AS size
       FROM media_series s";

impl From<SeriesRow> for Series {
    fn from(r: SeriesRow) -> Series {
        Series {
            id: r.id,
            // (Not on TMDB: 0, as Blofish never has.)
            tmdb_id: r.tmdb_id.unwrap_or(0),
            title: r.title,
            year: r.year,
            overview: r.overview,
            poster_url: r.poster_url,
            backdrop_url: r.backdrop_url,
            status: r.status,
            monitored: false,
            quality_profile_id: 0,
            root_folder_id: r.folder_id,
            path: r.path,
            episode_count: r.episodes,
            episode_file_count: r.episodes,
            added_at: r.added_at,
            facts: facts(&r.facts),
            size_on_disk: r.size,
        }
    }
}

#[derive(sqlx::FromRow)]
struct EpisodeRow {
    id: i64,
    series_id: i64,
    season: i64,
    episode: i64,
    title: String,
    overview: String,
    air_date: Option<String>,
    still_url: Option<String>,
    file_path: String,
    file_size: i64,
    file_quality: String,
    added_at: String,
}

impl From<EpisodeRow> for Episode {
    fn from(r: EpisodeRow) -> Episode {
        Episode {
            id: r.id,
            series_id: r.series_id,
            season: r.season,
            episode: r.episode,
            title: r.title,
            air_date: r.air_date,
            overview: r.overview,
            monitored: false,
            status: EpisodeStatus::Downloaded,
            file: Some(file(r.file_path, r.file_size, &r.file_quality, &r.added_at)),
            still_url: r.still_url,
        }
    }
}

const EPISODES: &str =
    "SELECT id, series_id, season, episode, title, overview, air_date, still_url, file_path, file_size, file_quality, added_at FROM media_episodes";

#[derive(sqlx::FromRow)]
struct ArtistRow {
    id: i64,
    folder_id: i64,
    name: String,
    name_key: String,
    path: String,
    added_at: String,
    albums: i64,
    tracks: i64,
    size: i64,
    /// An album of theirs, for their picture.
    first_album: Option<i64>,
}

const ARTISTS: &str = "SELECT a.id, a.folder_id, a.name, a.name_key, a.path, a.added_at,
       (SELECT COUNT(*) FROM media_albums b WHERE b.artist_id = a.id) AS albums,
       (SELECT COUNT(*) FROM media_tracks t JOIN media_albums b ON b.id = t.album_id WHERE b.artist_id = a.id) AS tracks,
       (SELECT COALESCE(SUM(t.file_size), 0) FROM media_tracks t JOIN media_albums b ON b.id = t.album_id WHERE b.artist_id = a.id) AS size,
       (SELECT b.id FROM media_albums b WHERE b.artist_id = a.id ORDER BY b.year IS NULL, b.year DESC, b.id LIMIT 1) AS first_album
       FROM media_artists a";

impl From<ArtistRow> for Artist {
    fn from(r: ArtistRow) -> Artist {
        let sort_name = r.name.strip_prefix("The ").map(|n| format!("{n}, The")).unwrap_or_else(|| r.name.clone());
        Artist {
            id: r.id,
            mbid: format!("local:{}", r.name_key),
            name: r.name,
            sort_name,
            disambiguation: String::new(),
            artist_type: None,
            country: None,
            overview: String::new(),
            image_url: r.first_album.map(|a| format!("/api/albums/{a}/cover")),
            backdrop_url: None,
            genres: vec![],
            monitored: false,
            monitor_new: "none".into(),
            quality_profile_id: 0,
            root_folder_id: r.folder_id,
            path: r.path,
            album_count: r.albums,
            album_file_count: r.albums,
            track_file_count: r.tracks,
            size_on_disk: r.size,
            added_at: r.added_at,
        }
    }
}

#[derive(sqlx::FromRow)]
struct AlbumRow {
    id: i64,
    artist_id: i64,
    dir: String,
    title: String,
    year: Option<i64>,
    tracks: i64,
    size: i64,
}

const ALBUMS: &str = "SELECT b.id, b.artist_id, b.dir, b.title, b.year,
       (SELECT COUNT(*) FROM media_tracks t WHERE t.album_id = b.id) AS tracks,
       (SELECT COALESCE(SUM(t.file_size), 0) FROM media_tracks t WHERE t.album_id = b.id) AS size
       FROM media_albums b";

#[derive(sqlx::FromRow)]
struct TrackRow {
    id: i64,
    disc: i64,
    number: i64,
    title: String,
    duration_ms: Option<i64>,
    file_path: String,
    file_size: i64,
    file_quality: String,
    added_at: String,
}

fn album(r: AlbumRow, qualities: &[String]) -> Album {
    // The worst quality among its files.
    let worst = qualities.iter().map(|q| quality::by_id(q)).min_by_key(|q| q.rank).map(Into::into);
    Album {
        id: r.id,
        artist_id: r.artist_id,
        mbid: format!("local:{}", r.dir),
        title: r.title,
        disambiguation: String::new(),
        album_type: "Album".into(),
        secondary_types: vec![],
        release_date: r.year.map(|y| format!("{y}-01-01")),
        year: r.year,
        cover_url: Some(format!("/api/albums/{}/cover", r.id)),
        monitored: false,
        status: AlbumStatus::Downloaded,
        track_count: r.tracks,
        track_file_count: r.tracks,
        size_on_disk: r.size,
        quality: worst,
    }
}

/// A library, as an admin makes it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaLibrary {
    #[serde(default)]
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub folders: Vec<String>,
}

impl Local {
    pub fn new(db: SqlitePool, config_dir: &std::path::Path) -> Self {
        let http = reqwest::Client::builder().user_agent(crate::USER_AGENT).connect_timeout(std::time::Duration::from_secs(10)).build().unwrap_or_default();
        Local { db, http, frames: config_dir.join("cache").join("frames") }
    }

    /// The TMDB key: the settings', else the environment's (PLAYFISH_TMDB_API_KEY), else the built-in one.
    pub async fn tmdb_key(&self) -> String {
        let set = crate::db::setting(&self.db, "tmdb_api_key").await.ok().flatten().filter(|k| !k.trim().is_empty());
        set.or_else(|| crate::env("TMDB_API_KEY")).or_else(|| BUILT_IN_KEY.map(str::to_string)).unwrap_or_default().trim().to_string()
    }

    pub async fn tmdb(&self) -> Tmdb {
        let t = Tmdb::new(self.http.clone(), &self.tmdb_key().await).with_no_key_message("no TMDB API key: enter one under Libraries");
        match crate::env("TMDB_URL") {
            Some(base) => t.with_base(&base),
            None => t,
        }
    }

    /// The country whose age ratings titles get ("US" unless set).
    pub async fn region(&self) -> String {
        crate::db::setting(&self.db, "tmdb_region").await.ok().flatten().filter(|r| !r.trim().is_empty()).unwrap_or_else(|| "US".into())
    }

    // ------------------------------------------------------------------ libraries

    pub async fn media_libraries(&self) -> sqlx::Result<Vec<MediaLibrary>> {
        let libs: Vec<(i64, String, String)> = sqlx::query_as("SELECT id, name, kind FROM media_libraries ORDER BY position, id").fetch_all(&self.db).await?;
        let folders: Vec<(i64, String)> = sqlx::query_as("SELECT library_id, path FROM media_folders ORDER BY id").fetch_all(&self.db).await?;
        Ok(libs
            .into_iter()
            .map(|(id, name, kind)| MediaLibrary { id, name, kind, folders: folders.iter().filter(|f| f.0 == id).map(|f| f.1.clone()).collect() })
            .collect())
    }

    pub async fn libraries(&self) -> anyhow::Result<Vec<Library>> {
        let libs: Vec<(i64, String, String, i64)> =
            sqlx::query_as("SELECT id, name, kind, position FROM media_libraries ORDER BY position, id").fetch_all(&self.db).await?;
        let folders: Vec<(i64, i64, String)> = sqlx::query_as("SELECT id, library_id, path FROM media_folders ORDER BY id").fetch_all(&self.db).await?;
        let mut first_of_kind = std::collections::HashSet::new();
        Ok(libs
            .into_iter()
            .map(|(id, name, kind, position)| Library {
                id,
                slug: slug(&name),
                icon: match kind.as_str() {
                    "tv" => "tv",
                    "music" => "music",
                    _ => "movies",
                }
                .into(),
                is_default: first_of_kind.insert(kind.clone()),
                root_folders: folders
                    .iter()
                    .filter(|f| f.1 == id)
                    .map(|f| RootFolder { id: f.0, path: f.2.clone(), media_type: kind.clone(), library_id: Some(id), free_space: None })
                    .collect(),
                name,
                kind,
                position,
                anime: false,
                quality_profile_id: None,
                rules: vec![],
                built_in: false,
            })
            .collect())
    }

    // ------------------------------------------------------------------ movies and series

    pub async fn movies(&self) -> anyhow::Result<Vec<Movie>> {
        let rows: Vec<MovieRow> = sqlx::query_as("SELECT * FROM media_movies ORDER BY title COLLATE NOCASE").fetch_all(&self.db).await?;
        Ok(rows.into_iter().map(Movie::from).collect())
    }

    pub async fn movie(&self, id: i64) -> anyhow::Result<Movie> {
        let r: Option<MovieRow> = sqlx::query_as("SELECT * FROM media_movies WHERE id = ?").bind(id).fetch_optional(&self.db).await?;
        r.map(Movie::from).ok_or_else(not_found)
    }

    pub async fn series(&self) -> anyhow::Result<Vec<Series>> {
        let rows: Vec<SeriesRow> = sqlx::query_as(&format!("{SERIES} ORDER BY s.title COLLATE NOCASE")).fetch_all(&self.db).await?;
        Ok(rows.into_iter().map(Series::from).collect())
    }

    pub async fn series_detail(&self, id: i64) -> anyhow::Result<SeriesDetail> {
        let r: Option<SeriesRow> = sqlx::query_as(&format!("{SERIES} WHERE s.id = ?")).bind(id).fetch_optional(&self.db).await?;
        let series = Series::from(r.ok_or_else(not_found)?);
        let eps: Vec<EpisodeRow> = sqlx::query_as(&format!("{EPISODES} WHERE series_id = ? ORDER BY season, episode")).bind(id).fetch_all(&self.db).await?;
        let mut seasons: Vec<SeasonGroup> = vec![];
        for e in eps {
            let e = Episode::from(e);
            match seasons.last_mut() {
                Some(g) if g.season == e.season => g.episodes.push(e),
                _ => seasons.push(SeasonGroup { season: e.season, monitored: false, episodes: vec![e] }),
            }
        }
        Ok(SeriesDetail { series, seasons })
    }

    pub async fn episode(&self, id: i64) -> anyhow::Result<Episode> {
        let r: Option<EpisodeRow> = sqlx::query_as(&format!("{EPISODES} WHERE id = ?")).bind(id).fetch_optional(&self.db).await?;
        r.map(Episode::from).ok_or_else(not_found)
    }

    // ------------------------------------------------------------------ music

    pub async fn artists(&self) -> anyhow::Result<Vec<Artist>> {
        let rows: Vec<ArtistRow> = sqlx::query_as(&format!("{ARTISTS} ORDER BY a.name COLLATE NOCASE")).fetch_all(&self.db).await?;
        Ok(rows.into_iter().map(Artist::from).collect())
    }

    async fn album_qualities(&self, album_ids: &[i64]) -> sqlx::Result<HashMap<i64, Vec<String>>> {
        let mut out: HashMap<i64, Vec<String>> = HashMap::new();
        for id in album_ids {
            let qs: Vec<String> = sqlx::query_scalar("SELECT DISTINCT file_quality FROM media_tracks WHERE album_id = ?").bind(id).fetch_all(&self.db).await?;
            out.insert(*id, qs);
        }
        Ok(out)
    }

    pub async fn artist(&self, id: i64) -> anyhow::Result<ArtistDetail> {
        let r: Option<ArtistRow> = sqlx::query_as(&format!("{ARTISTS} WHERE a.id = ?")).bind(id).fetch_optional(&self.db).await?;
        let artist = Artist::from(r.ok_or_else(not_found)?);
        let rows: Vec<AlbumRow> = sqlx::query_as(&format!("{ALBUMS} WHERE b.artist_id = ? ORDER BY b.year IS NULL, b.year, b.title COLLATE NOCASE"))
            .bind(id)
            .fetch_all(&self.db)
            .await?;
        let qualities = self.album_qualities(&rows.iter().map(|r| r.id).collect::<Vec<_>>()).await?;
        let albums = rows
            .into_iter()
            .map(|r| {
                let qs = qualities.get(&r.id).cloned().unwrap_or_default();
                album(r, &qs)
            })
            .collect();
        Ok(ArtistDetail { artist, albums })
    }

    pub async fn album(&self, id: i64) -> anyhow::Result<AlbumDetail> {
        let r: Option<AlbumRow> = sqlx::query_as(&format!("{ALBUMS} WHERE b.id = ?")).bind(id).fetch_optional(&self.db).await?;
        let r = r.ok_or_else(not_found)?;
        let artist_name: String = sqlx::query_scalar("SELECT name FROM media_artists WHERE id = ?").bind(r.artist_id).fetch_one(&self.db).await?;
        let tracks: Vec<TrackRow> = sqlx::query_as(
            "SELECT id, disc, number, title, duration_ms, file_path, file_size, file_quality, added_at FROM media_tracks WHERE album_id = ? ORDER BY disc, number, file_path",
        )
        .bind(id)
        .fetch_all(&self.db)
        .await?;
        let qualities: Vec<String> = tracks.iter().map(|t| t.file_quality.clone()).collect();
        Ok(AlbumDetail {
            album: album(r, &qualities),
            artist_name,
            tracks: tracks
                .into_iter()
                .map(|t| Track {
                    id: t.id,
                    disc: t.disc,
                    number: t.number,
                    title: t.title,
                    duration_ms: t.duration_ms,
                    file: Some(file(t.file_path, t.file_size, &t.file_quality, &t.added_at)),
                })
                .collect(),
        })
    }

    /// An album's folder (its cover is in it).
    pub async fn album_dir(&self, id: i64) -> anyhow::Result<PathBuf> {
        let dir: Option<String> = sqlx::query_scalar("SELECT dir FROM media_albums WHERE id = ?").bind(id).fetch_optional(&self.db).await?;
        dir.map(PathBuf::from).ok_or_else(not_found)
    }

    // ------------------------------------------------------------------ pictures and trailers

    /// The frame that is a movie's picture (made the first time), if ffmpeg can make one.
    pub async fn movie_frame(&self, id: i64) -> anyhow::Result<Option<PathBuf>> {
        let f: Option<String> = sqlx::query_scalar("SELECT file_path FROM media_movies WHERE id = ?").bind(id).fetch_optional(&self.db).await?;
        let f = f.ok_or_else(not_found)?;
        libfish_scan::frame::frame(&self.frames, &libfish_images::key(&format!("movie:{f}")), std::path::Path::new(&f)).await
    }

    /// The picture of a series that isn't on TMDB: a frame of its first episode.
    pub async fn series_frame(&self, id: i64) -> anyhow::Result<Option<PathBuf>> {
        let f: Option<String> = sqlx::query_scalar("SELECT file_path FROM media_episodes WHERE series_id = ? ORDER BY season = 0, season, episode LIMIT 1")
            .bind(id)
            .fetch_optional(&self.db)
            .await?;
        let f = f.ok_or_else(not_found)?;
        libfish_scan::frame::frame(&self.frames, &libfish_images::key(&format!("series:{f}")), std::path::Path::new(&f)).await
    }

    /// A movie's ("movie") or series' ("series") trailer on YouTube, from TMDB.
    pub async fn trailer(&self, kind: &str, id: i64) -> anyhow::Result<Option<Trailer>> {
        let (table, tmdb_kind) = if kind == "series" { ("media_series", "tv") } else { ("media_movies", "movie") };
        let tmdb_id: Option<Option<i64>> = sqlx::query_scalar(&format!("SELECT tmdb_id FROM {table} WHERE id = ?")).bind(id).fetch_optional(&self.db).await?;
        match tmdb_id.ok_or_else(not_found)? {
            Some(t) => self.tmdb().await.trailer(tmdb_kind, t).await,
            None => Ok(None),
        }
    }
}

/// Checks a library before it's saved: a name, a kind, and folders that are there and don't
/// overlap (with each other, or another library's).
pub async fn check_library(db: &SqlitePool, l: &MediaLibrary) -> Result<MediaLibrary, String> {
    let name = l.name.trim();
    if name.is_empty() || name.chars().count() > 60 {
        return Err("a library's name is 1 to 60 characters".into());
    }
    if !KINDS.contains(&l.kind.as_str()) {
        return Err("a library holds movies, series or music".into());
    }
    let mut folders: Vec<String> = vec![];
    for f in &l.folders {
        let f = libfish_scan::disk::norm(f.trim());
        if f.is_empty() {
            continue;
        }
        if !f.starts_with('/') {
            return Err(format!("{f}: give the whole path, from /"));
        }
        if !tokio::fs::metadata(&f).await.is_ok_and(|m| m.is_dir()) {
            return Err(format!("{f} isn't a folder Playfish can see"));
        }
        if !folders.contains(&f) {
            folders.push(f);
        }
    }
    if folders.is_empty() {
        return Err("choose at least one folder".into());
    }
    let others: Vec<(String, String)> =
        sqlx::query_as("SELECT f.path, l.name FROM media_folders f JOIN media_libraries l ON l.id = f.library_id WHERE l.id != ?")
            .bind(l.id)
            .fetch_all(db)
            .await
            .map_err(|e| e.to_string())?;
    let overlap = |a: &str, b: &str| a == b || libfish_scan::disk::under(a, b) || libfish_scan::disk::under(b, a);
    for (i, f) in folders.iter().enumerate() {
        if let Some(g) = folders[i + 1..].iter().find(|g| overlap(f, g)) {
            return Err(format!("{f} and {g} overlap: choose one of them"));
        }
        if let Some((g, lib)) = others.iter().find(|(g, _)| overlap(f, g)) {
            return Err(format!("{f} overlaps {g}, in {lib}"));
        }
    }
    Ok(MediaLibrary { id: l.id, name: name.to_string(), kind: l.kind.clone(), folders })
}

/// Saves a library (checked: `check_library`): a new one (id 0), or its name and folders. A folder
/// taken out takes its titles with it. Returns its id.
pub async fn save_library(db: &SqlitePool, l: &MediaLibrary) -> sqlx::Result<i64> {
    let mut tx = db.begin().await?;
    let id = if l.id == 0 {
        let position: i64 = sqlx::query_scalar("SELECT COALESCE(MAX(position), 0) + 1 FROM media_libraries").fetch_one(&mut *tx).await?;
        sqlx::query("INSERT INTO media_libraries (name, kind, position, created_at) VALUES (?, ?, ?, ?)")
            .bind(&l.name)
            .bind(&l.kind)
            .bind(position)
            .bind(crate::db::now())
            .execute(&mut *tx)
            .await?
            .last_insert_rowid()
    } else {
        sqlx::query("UPDATE media_libraries SET name = ? WHERE id = ?").bind(&l.name).bind(l.id).execute(&mut *tx).await?;
        l.id
    };
    let had: Vec<(i64, String)> = sqlx::query_as("SELECT id, path FROM media_folders WHERE library_id = ?").bind(id).fetch_all(&mut *tx).await?;
    for (fid, path) in &had {
        if !l.folders.contains(path) {
            sqlx::query("DELETE FROM media_folders WHERE id = ?").bind(fid).execute(&mut *tx).await?;
        }
    }
    for f in &l.folders {
        if !had.iter().any(|(_, p)| p == f) {
            sqlx::query("INSERT INTO media_folders (library_id, path) VALUES (?, ?)").bind(id).bind(f).execute(&mut *tx).await?;
        }
    }
    tx.commit().await?;
    Ok(id)
}

/// Deletes a library, with its titles and its settings.
pub async fn delete_library(db: &SqlitePool, id: i64) -> sqlx::Result<bool> {
    let n = sqlx::query("DELETE FROM media_libraries WHERE id = ?").bind(id).execute(db).await?.rows_affected();
    sqlx::query("DELETE FROM library_settings WHERE library_id = ?").bind(id).execute(db).await?;
    Ok(n > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn libraries_and_their_folders() {
        let root = std::env::temp_dir().join(format!("playfish-media-libs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for d in ["a", "a/b", "c"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        let p = |d: &str| root.join(d).to_string_lossy().into_owned();
        let db = crate::db::connect(&root.join("config")).await.unwrap();
        let lib = |name: &str, kind: &str, folders: Vec<String>| MediaLibrary { id: 0, name: name.into(), kind: kind.into(), folders };
        assert!(check_library(&db, &lib("", "movie", vec![p("a")])).await.is_err());
        assert!(check_library(&db, &lib("X", "book", vec![p("a")])).await.is_err());
        assert!(check_library(&db, &lib("X", "movie", vec![p("nope")])).await.is_err());
        assert!(check_library(&db, &lib("X", "movie", vec!["a".into()])).await.is_err());
        assert!(check_library(&db, &lib("X", "movie", vec![p("a"), p("a/b")])).await.unwrap_err().contains("overlap"));
        let ok = check_library(&db, &lib(" Movies ", "movie", vec![format!("{}/", p("a")), p("a")])).await.unwrap();
        assert_eq!((ok.name.as_str(), ok.folders.clone()), ("Movies", vec![p("a")]));
        let id = save_library(&db, &ok).await.unwrap();
        assert!(check_library(&db, &lib("Kids", "movie", vec![p("a/b")])).await.unwrap_err().contains("in Movies"));
        save_library(&db, &MediaLibrary { id, name: "Films".into(), kind: "movie".into(), folders: vec![p("c")] }).await.unwrap();
        let local = Local::new(db.clone(), &root);
        let libs = local.libraries().await.unwrap();
        assert_eq!(
            (libs[0].name.as_str(), libs[0].slug.as_str(), libs[0].root_folders.len(), libs[0].root_folders[0].path.clone()),
            ("Films", "films", 1, p("c"))
        );
        assert!(delete_library(&db, id).await.unwrap());
        assert!(local.libraries().await.unwrap().is_empty());
        db.close().await;
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn slugs() {
        assert_eq!(slug("Kids' Movies"), "kids-movies");
        assert_eq!(slug("  TV  "), "tv");
    }
}
