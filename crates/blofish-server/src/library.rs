// crates/blofish-server/src/library.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Library data: quality profiles, root folders, movies, series and episodes.

//! Library data: quality profiles, root folders, movies, series and episodes.

use crate::db;
use crate::error::{AppError, AppResult, bad};
use crate::naming;
use crate::quality;
use crate::state::AppState;
use crate::tmdb;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::path::{Path, PathBuf};

pub use libfish_model::{Episode, EpisodeStatus, ListFacts, MediaFile, Movie, MovieStatus, RootFolder, SeasonGroup, Series, SeriesDetail};

// ------------------------------------------------------------------ profiles

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QualityProfile {
    #[serde(default)]
    pub id: i64,
    pub name: String,
    pub qualities: Vec<String>,
    pub cutoff: String,
    #[serde(default = "yes")]
    pub upgrade_allowed: bool,
    /// "video" or "audio", from its qualities (read-only).
    #[serde(default)]
    pub kind: String,
}
fn yes() -> bool {
    true
}

impl QualityProfile {
    /// The kind of its qualities: "video", "audio" (music), "ebook" or "audiobook".
    pub fn kind_of(qualities: &[String]) -> &'static str {
        qualities.first().map(|q| quality::by_id(q).kind).unwrap_or("video")
    }
    pub fn allows(&self, q: &str) -> bool {
        self.qualities.iter().any(|x| x == q)
    }
    pub fn cutoff_rank(&self) -> u32 {
        quality::by_id(&self.cutoff).rank
    }
    /// Whether a file of quality `q` still wants an upgrade.
    pub fn wants_upgrade(&self, q: &str) -> bool {
        self.upgrade_allowed && quality::by_id(q).rank < self.cutoff_rank()
    }
    pub fn validate(&self) -> AppResult<()> {
        if self.name.trim().is_empty() {
            return Err(bad("name is required"));
        }
        if self.qualities.is_empty() {
            return Err(bad("select at least one quality"));
        }
        if let Some(q) = self.qualities.iter().find(|q| !quality::is_valid_id(q)) {
            return Err(bad(format!("unknown quality {q}")));
        }
        let kind = Self::kind_of(&self.qualities);
        if self.qualities.iter().any(|q| quality::by_id(q).kind != kind) {
            return Err(bad("a profile holds qualities of one kind: video, music, ebooks or audiobooks"));
        }
        if !self.allows(&self.cutoff) {
            return Err(bad("cutoff must be one of the allowed qualities"));
        }
        Ok(())
    }
}

#[derive(sqlx::FromRow)]
struct ProfileRow {
    id: i64,
    name: String,
    qualities: String,
    cutoff: String,
    upgrade_allowed: bool,
}

impl From<ProfileRow> for QualityProfile {
    fn from(r: ProfileRow) -> Self {
        let qualities: Vec<String> = serde_json::from_str(&r.qualities).unwrap_or_default();
        QualityProfile {
            id: r.id,
            name: r.name,
            kind: QualityProfile::kind_of(&qualities).into(),
            qualities,
            cutoff: r.cutoff,
            upgrade_allowed: r.upgrade_allowed,
        }
    }
}

pub async fn profiles(db: &SqlitePool) -> AppResult<Vec<QualityProfile>> {
    let rows: Vec<ProfileRow> = sqlx::query_as("SELECT * FROM quality_profiles ORDER BY id").fetch_all(db).await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

pub async fn profile(db: &SqlitePool, id: i64) -> AppResult<QualityProfile> {
    let row: ProfileRow = sqlx::query_as("SELECT * FROM quality_profiles WHERE id = ?").bind(id).fetch_one(db).await?;
    Ok(row.into())
}

/// A profile for movies or series (not a music one).
pub async fn video_profile(db: &SqlitePool, id: i64) -> AppResult<QualityProfile> {
    let p = profile(db, id).await.map_err(|_| bad("unknown quality profile"))?;
    if p.kind != "video" {
        return Err(bad(format!("{} is a music profile: pick a video profile", p.name)));
    }
    Ok(p)
}

/// Seed default profiles: the video ones on first start, the music ones when there are none yet
/// (first start, or the upgrade that added music, which also gives the Music library its default).
pub async fn seed_defaults(db: &SqlitePool) -> anyhow::Result<()> {
    let existing = profiles(db).await?;
    type Defaults<'a> = [(&'a str, &'a [&'a str], &'a str)];
    let insert = |list: &'static Defaults<'static>| async move {
        let mut ids = Vec::new();
        for (name, qs, cutoff) in list {
            let id = sqlx::query("INSERT INTO quality_profiles (name, qualities, cutoff, upgrade_allowed) VALUES (?, ?, ?, 1)")
                .bind(name)
                .bind(serde_json::to_string(qs)?)
                .bind(cutoff)
                .execute(db)
                .await?
                .last_insert_rowid();
            ids.push(id);
        }
        anyhow::Ok(ids)
    };
    if !existing.iter().any(|p| p.kind == "video") {
        const VIDEO: &Defaults = &[
            ("HD-1080p", &["webdl-1080p", "webrip-1080p", "bluray-1080p", "hdtv-1080p"], "bluray-1080p"),
            (
                "HD - 720p/1080p",
                &["hdtv-720p", "webrip-720p", "webdl-720p", "bluray-720p", "hdtv-1080p", "webrip-1080p", "webdl-1080p", "bluray-1080p"],
                "webdl-1080p",
            ),
            ("Ultra-HD", &["webdl-2160p", "webrip-2160p", "bluray-2160p", "remux-2160p"], "remux-2160p"),
        ];
        insert(VIDEO).await?;
    }
    if !existing.iter().any(|p| p.kind == "audio") {
        const AUDIO: &Defaults = &[
            ("Lossless", &["alac", "wav", "flac", "flac-24"], "flac"),
            (
                "Any music",
                &["audio-unknown", "mp3-192", "mp3-vbr-v2", "mp3", "aac", "ogg", "mp3-256", "mp3-vbr-v0", "mp3-320", "alac", "wav", "flac", "flac-24"],
                "flac",
            ),
            ("MP3", &["mp3", "mp3-256", "mp3-vbr-v0", "mp3-320"], "mp3-320"),
        ];
        let ids = insert(AUDIO).await?;
        sqlx::query("UPDATE libraries SET quality_profile_id = ? WHERE kind = 'music' AND quality_profile_id IS NULL").bind(ids[1]).execute(db).await?;
    }
    if !existing.iter().any(|p| p.kind == "ebook") {
        const EBOOK: &Defaults = &[("Ebooks", &["ebook-unknown", "pdf", "mobi", "azw3", "epub"], "epub")];
        let ids = insert(EBOOK).await?;
        sqlx::query("UPDATE libraries SET quality_profile_id = ? WHERE kind = 'book' AND quality_profile_id IS NULL").bind(ids[0]).execute(db).await?;
    }
    if !existing.iter().any(|p| p.kind == "audiobook") {
        const AUDIOBOOK: &Defaults = &[("Audiobooks", &["audiobook-unknown", "audiobook-mp3", "audiobook-m4b", "audiobook-flac"], "audiobook-m4b")];
        let ids = insert(AUDIOBOOK).await?;
        sqlx::query("UPDATE libraries SET quality_profile_id = ? WHERE kind = 'audiobook' AND quality_profile_id IS NULL").bind(ids[0]).execute(db).await?;
    }
    Ok(())
}

// ------------------------------------------------------------------ root folders

pub async fn root_folder(db: &SqlitePool, id: i64) -> AppResult<RootFolder> {
    Ok(sqlx::query_as("SELECT id, path, media_type, library_id FROM root_folders WHERE id = ?").bind(id).fetch_one(db).await?)
}

pub fn free_space(path: &str) -> Option<u64> {
    // Walk up to the nearest existing ancestor so a not-yet-created folder still reports its disk.
    let mut p = Path::new(path);
    loop {
        if p.exists() {
            return fs4::available_space(p).ok();
        }
        p = p.parent()?;
    }
}

// ------------------------------------------------------------------ where entries came from

/// Record that an entry came from somewhere other than a hand-added one ('request' or 'scan').
pub async fn set_source(db: &SqlitePool, media_type: &str, id: i64, source: &str) -> AppResult<()> {
    let table = if media_type == "movie" { "movies" } else { "series" };
    sqlx::query(&format!("UPDATE {table} SET source = ? WHERE id = ?")).bind(source).bind(id).execute(db).await?;
    Ok(())
}

/// Someone changed or searched for an entry the scan added: it's theirs now, so the scan
/// keeps it even after its folder is gone.
pub async fn adopt(db: &SqlitePool, media_type: &str, id: i64) -> AppResult<()> {
    let table = if media_type == "movie" { "movies" } else { "series" };
    sqlx::query(&format!("UPDATE {table} SET source = 'user' WHERE id = ? AND source = 'scan'")).bind(id).execute(db).await?;
    Ok(())
}

pub fn join(root: &str, name: &str) -> String {
    PathBuf::from(root).join(name).to_string_lossy().into_owned()
}

// ------------------------------------------------------------------ movies

#[derive(Debug, Clone, sqlx::FromRow)]
#[allow(dead_code)] // full DB row
pub struct MovieRow {
    pub id: i64,
    /// None: a video on disk that isn't on TMDB (the scan added it as it is).
    pub tmdb_id: Option<i64>,
    pub imdb_id: Option<String>,
    pub title: String,
    pub year: Option<i64>,
    pub overview: String,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub monitored: bool,
    pub quality_profile_id: i64,
    pub root_folder_id: i64,
    pub path: String,
    pub file_path: Option<String>,
    pub file_size: Option<i64>,
    pub file_quality: Option<String>,
    pub file_imported_at: Option<String>,
    pub last_search_at: Option<String>,
    pub added_at: String,
    /// 'user', 'request' or 'scan': see migrations/0004_library_source.sql.
    pub source: String,
    /// TMDB facts as JSON (tmdb_details::Facts); NULL until looked up.
    #[sqlx(default)]
    pub facts: Option<String>,
}

pub fn list_facts(json: &Option<String>) -> ListFacts {
    let f: crate::tmdb_details::Facts = json.as_deref().and_then(|j| serde_json::from_str(j).ok()).unwrap_or_default();
    ListFacts { genres: f.genres, language: f.language, certification: f.certification }
}

impl MovieRow {
    pub fn display(&self) -> String {
        match self.year {
            Some(y) => format!("{} ({y})", self.title),
            None => self.title.clone(),
        }
    }
}

fn media_file(path: &Option<String>, size: Option<i64>, q: &Option<String>, at: &Option<String>) -> Option<MediaFile> {
    path.as_ref().map(|p| MediaFile {
        path: p.clone(),
        size: size.unwrap_or(0),
        quality: quality::by_id(q.as_deref().unwrap_or("unknown")).into(),
        imported_at: at.clone().unwrap_or_default(),
    })
}

pub async fn active_download_movie_ids(db: &SqlitePool) -> AppResult<Vec<i64>> {
    Ok(sqlx::query_scalar("SELECT DISTINCT movie_id FROM downloads WHERE movie_id IS NOT NULL AND status IN ('queued','downloading','importing')")
        .fetch_all(db)
        .await?)
}

pub fn movie_api(r: MovieRow, downloading: &[i64]) -> Movie {
    let status = if downloading.contains(&r.id) {
        MovieStatus::Downloading
    } else if r.file_path.is_some() {
        MovieStatus::Downloaded
    } else {
        MovieStatus::Missing
    };
    Movie {
        facts: list_facts(&r.facts),
        file: media_file(&r.file_path, r.file_size, &r.file_quality, &r.file_imported_at),
        id: r.id,
        tmdb_id: r.tmdb_id,
        imdb_id: r.imdb_id,
        title: r.title,
        year: r.year,
        overview: r.overview,
        poster_url: r.poster_url,
        backdrop_url: r.backdrop_url,
        monitored: r.monitored,
        quality_profile_id: r.quality_profile_id,
        root_folder_id: r.root_folder_id,
        path: r.path,
        status,
        added_at: r.added_at,
    }
}

pub async fn movie_row(db: &SqlitePool, id: i64) -> AppResult<MovieRow> {
    Ok(sqlx::query_as("SELECT * FROM movies WHERE id = ?").bind(id).fetch_one(db).await?)
}

pub async fn movie(db: &SqlitePool, id: i64) -> AppResult<Movie> {
    let row = movie_row(db, id).await?;
    Ok(movie_api(row, &active_download_movie_ids(db).await?))
}

pub struct AddOptions {
    pub tmdb_id: i64,
    pub quality_profile_id: i64,
    pub root_folder_id: i64,
    pub monitored: bool,
    /// Use this folder instead of "<root>/<Title> (<Year>)" (for folders already on disk).
    pub path: Option<String>,
}

pub async fn add_movie(state: &AppState, o: &AddOptions) -> AppResult<MovieRow> {
    if let Some(id) = sqlx::query_scalar::<_, i64>("SELECT id FROM movies WHERE tmdb_id = ?").bind(o.tmdb_id).fetch_optional(&state.db).await? {
        return Err(AppError::Conflict(format!("movie is already in the library (id {id})")));
    }
    video_profile(&state.db, o.quality_profile_id).await?;
    let root = root_folder(&state.db, o.root_folder_id).await.map_err(|_| bad("unknown root folder"))?;
    if root.media_type != "movie" {
        return Err(bad("that root folder isn't for movies"));
    }
    let d = state.tmdb().await.movie(o.tmdb_id).await.map_err(|e| AppError::Upstream(e.to_string()))?;
    let year = tmdb::year_of(&d.release_date);
    let path = match &o.path {
        Some(p) => p.clone(),
        None => {
            let m = naming::Movie { title: &d.title, year, imdb_id: d.imdb_id.as_deref(), tmdb_id: Some(d.id) };
            join(&root.path, &naming::movie_folder(&state.settings().await, &m))
        }
    };
    let id = sqlx::query(
        "INSERT INTO movies (tmdb_id, imdb_id, title, year, overview, poster_url, backdrop_url, monitored,
         quality_profile_id, root_folder_id, path, added_at) VALUES (?,?,?,?,?,?,?,?,?,?,?,?)",
    )
    .bind(d.id)
    .bind(&d.imdb_id)
    .bind(&d.title)
    .bind(year)
    .bind(d.overview.clone().unwrap_or_default())
    .bind(tmdb::poster(&d.poster_path))
    .bind(tmdb::backdrop(&d.backdrop_path))
    .bind(o.monitored)
    .bind(o.quality_profile_id)
    .bind(o.root_folder_id)
    .bind(&path)
    .bind(db::now())
    .execute(&state.db)
    .await?
    .last_insert_rowid();
    movie_row(&state.db, id).await
}

// ------------------------------------------------------------------ series

#[derive(Debug, Clone, sqlx::FromRow)]
#[allow(dead_code)] // full DB row
pub struct SeriesRow {
    pub id: i64,
    pub tmdb_id: i64,
    pub tvdb_id: Option<i64>,
    pub imdb_id: Option<String>,
    pub title: String,
    pub year: Option<i64>,
    pub overview: String,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub status: String,
    pub monitored: bool,
    pub quality_profile_id: i64,
    pub root_folder_id: i64,
    pub path: String,
    pub refreshed_at: Option<String>,
    pub added_at: String,
    /// 'user', 'request' or 'scan': see migrations/0004_library_source.sql.
    pub source: String,
    #[sqlx(default)]
    pub facts: Option<String>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
#[allow(dead_code)] // full DB row
pub struct EpisodeRow {
    pub id: i64,
    pub series_id: i64,
    pub season: i64,
    pub episode: i64,
    pub title: String,
    pub overview: String,
    pub air_date: Option<String>,
    pub monitored: bool,
    pub file_path: Option<String>,
    pub file_size: Option<i64>,
    pub file_quality: Option<String>,
    pub file_imported_at: Option<String>,
    pub last_search_at: Option<String>,
    /// Counted across the regular seasons (anime); set when the series is refreshed.
    #[sqlx(default)]
    pub absolute_number: Option<i64>,
    #[sqlx(default)]
    pub still_url: Option<String>,
}

impl EpisodeRow {
    pub fn aired(&self) -> bool {
        let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
        self.air_date.as_deref().is_some_and(|d| d <= today.as_str())
    }
    pub fn code(&self) -> String {
        format!("S{:02}E{:02}", self.season, self.episode)
    }
}

pub fn series_api(r: SeriesRow, counts: (i64, i64)) -> Series {
    Series {
        facts: list_facts(&r.facts),
        size_on_disk: 0,
        id: r.id,
        tmdb_id: r.tmdb_id,
        title: r.title,
        year: r.year,
        overview: r.overview,
        poster_url: r.poster_url,
        backdrop_url: r.backdrop_url,
        status: r.status,
        monitored: r.monitored,
        quality_profile_id: r.quality_profile_id,
        root_folder_id: r.root_folder_id,
        path: r.path,
        episode_count: counts.0,
        episode_file_count: counts.1,
        added_at: r.added_at,
    }
}

pub async fn downloading_episode_ids(db: &SqlitePool) -> AppResult<Vec<i64>> {
    let rows: Vec<String> = sqlx::query_scalar("SELECT episode_ids FROM downloads WHERE status IN ('queued','downloading','importing')").fetch_all(db).await?;
    Ok(rows.iter().flat_map(|r| serde_json::from_str::<Vec<i64>>(r).unwrap_or_default()).collect())
}

pub fn episode_api(e: EpisodeRow, downloading: &[i64]) -> Episode {
    let status = if e.file_path.is_some() {
        EpisodeStatus::Downloaded
    } else if downloading.contains(&e.id) {
        EpisodeStatus::Downloading
    } else if !e.aired() {
        EpisodeStatus::Unaired
    } else {
        EpisodeStatus::Missing
    };
    Episode {
        file: media_file(&e.file_path, e.file_size, &e.file_quality, &e.file_imported_at),
        id: e.id,
        series_id: e.series_id,
        season: e.season,
        episode: e.episode,
        title: e.title,
        air_date: e.air_date,
        overview: e.overview,
        monitored: e.monitored,
        status,
        still_url: e.still_url,
    }
}

pub async fn series_row(db: &SqlitePool, id: i64) -> AppResult<SeriesRow> {
    Ok(sqlx::query_as("SELECT * FROM series WHERE id = ?").bind(id).fetch_one(db).await?)
}

pub async fn episodes(db: &SqlitePool, series_id: i64) -> AppResult<Vec<EpisodeRow>> {
    Ok(sqlx::query_as("SELECT * FROM episodes WHERE series_id = ? ORDER BY season, episode").bind(series_id).fetch_all(db).await?)
}

pub async fn episode_row(db: &SqlitePool, id: i64) -> AppResult<EpisodeRow> {
    Ok(sqlx::query_as("SELECT * FROM episodes WHERE id = ?").bind(id).fetch_one(db).await?)
}

/// The episodes a series' "6/12" counts: regular-season episodes that have aired (or already
/// have a file). Upcoming episodes aren't missing yet, so they don't count.
pub const COUNTED_EPISODES: &str = "season > 0 AND (file_path IS NOT NULL OR air_date <= date('now'))";

pub async fn episode_counts(db: &SqlitePool, series_id: i64) -> AppResult<(i64, i64)> {
    Ok(sqlx::query_as(&format!("SELECT COUNT(*), COUNT(file_path) FROM episodes WHERE series_id = ? AND {COUNTED_EPISODES}"))
        .bind(series_id)
        .fetch_one(db)
        .await?)
}

pub async fn series_detail(db: &SqlitePool, id: i64) -> AppResult<SeriesDetail> {
    let row = series_row(db, id).await?;
    let counts = episode_counts(db, id).await?;
    let dl = downloading_episode_ids(db).await?;
    let mut seasons: Vec<SeasonGroup> = Vec::new();
    for e in episodes(db, id).await? {
        let ep = episode_api(e, &dl);
        match seasons.last_mut() {
            Some(g) if g.season == ep.season => g.episodes.push(ep),
            _ => seasons.push(SeasonGroup { season: ep.season, monitored: false, episodes: vec![ep] }),
        }
    }
    for g in &mut seasons {
        g.monitored = g.episodes.iter().any(|e| e.monitored);
    }
    Ok(SeriesDetail { series: series_api(row, counts), seasons })
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MonitorMode {
    All,
    Future,
    None,
    Seasons,
}

pub struct AddSeriesOptions {
    pub base: AddOptions,
    pub monitor: MonitorMode,
    pub seasons: Vec<i64>,
}

pub async fn add_series(state: &AppState, o: &AddSeriesOptions) -> AppResult<SeriesRow> {
    if let Some(id) = sqlx::query_scalar::<_, i64>("SELECT id FROM series WHERE tmdb_id = ?").bind(o.base.tmdb_id).fetch_optional(&state.db).await? {
        return Err(AppError::Conflict(format!("series is already in the library (id {id})")));
    }
    video_profile(&state.db, o.base.quality_profile_id).await?;
    let root = root_folder(&state.db, o.base.root_folder_id).await.map_err(|_| bad("unknown root folder"))?;
    if root.media_type != "tv" {
        return Err(bad("that root folder isn't for series"));
    }
    let d = state.tmdb().await.tv(o.base.tmdb_id).await.map_err(|e| AppError::Upstream(e.to_string()))?;
    let year = tmdb::year_of(&d.first_air_date);
    let path = match &o.base.path {
        Some(p) => p.clone(),
        None => {
            let x = naming::Series { title: &d.name, year, imdb_id: d.external_ids.imdb_id.as_deref(), tvdb_id: d.external_ids.tvdb_id, tmdb_id: d.id };
            join(&root.path, &naming::series_folder(&state.settings().await, &x))
        }
    };
    let id = sqlx::query(
        "INSERT INTO series (tmdb_id, tvdb_id, imdb_id, title, year, overview, poster_url, backdrop_url, status, monitored,
         quality_profile_id, root_folder_id, path, added_at) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
    )
    .bind(d.id)
    .bind(d.external_ids.tvdb_id)
    .bind(&d.external_ids.imdb_id)
    .bind(&d.name)
    .bind(year)
    .bind(d.overview.clone().unwrap_or_default())
    .bind(tmdb::poster(&d.poster_path))
    .bind(tmdb::backdrop(&d.backdrop_path))
    .bind(d.series_status())
    .bind(o.base.monitored)
    .bind(o.base.quality_profile_id)
    .bind(o.base.root_folder_id)
    .bind(&path)
    .bind(db::now())
    .execute(&state.db)
    .await?
    .last_insert_rowid();
    if let Err(e) = refresh_series(state, id, Some((o.monitor, &o.seasons))).await {
        sqlx::query("DELETE FROM series WHERE id = ?").bind(id).execute(&state.db).await?;
        return Err(e);
    }
    series_row(&state.db, id).await
}

/// Pull seasons and episodes from TMDB. New episodes get monitored per `monitor`
/// (on first add) or, on later refreshes, when the series is monitored and the
/// episode's season already has monitored episodes (or it is a new season).
pub async fn refresh_series(state: &AppState, id: i64, initial: Option<(MonitorMode, &[i64])>) -> AppResult<()> {
    let s = series_row(&state.db, id).await?;
    let tmdb = state.tmdb().await;
    let d = tmdb.tv(s.tmdb_id).await.map_err(|e| AppError::Upstream(e.to_string()))?;
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let existing = episodes(&state.db, id).await?;
    let max_known_season = existing.iter().map(|e| e.season).max().unwrap_or(0);
    let mut tx = state.db.begin().await?;
    sqlx::query("UPDATE series SET title = ?, overview = ?, poster_url = ?, backdrop_url = ?, status = ?, tvdb_id = COALESCE(?, tvdb_id), imdb_id = COALESCE(?, imdb_id), refreshed_at = ? WHERE id = ?")
        .bind(&d.name)
        .bind(d.overview.clone().unwrap_or_default())
        .bind(tmdb::poster(&d.poster_path))
        .bind(tmdb::backdrop(&d.backdrop_path))
        .bind(d.series_status())
        .bind(d.external_ids.tvdb_id)
        .bind(&d.external_ids.imdb_id)
        .bind(db::now())
        .bind(id)
        .execute(&mut *tx)
        .await?;
    for season in &d.seasons {
        let sd = tmdb.season(s.tmdb_id, season.season_number).await.map_err(|e| AppError::Upstream(e.to_string()))?;
        let season_monitored = existing.iter().any(|e| e.season == season.season_number && e.monitored);
        for ep in sd.episodes {
            let known = existing.iter().find(|e| e.season == season.season_number && e.episode == ep.episode_number);
            let air = ep.air_date.clone().filter(|d| !d.is_empty());
            let monitored = match (known, initial) {
                (Some(k), _) => k.monitored,
                (None, Some((mode, seasons))) => match mode {
                    MonitorMode::All => season.season_number > 0,
                    MonitorMode::Future => air.as_deref().is_none_or(|a| a > today.as_str()),
                    MonitorMode::None => false,
                    MonitorMode::Seasons => seasons.contains(&season.season_number),
                },
                (None, None) => s.monitored && season.season_number > 0 && (season_monitored || season.season_number > max_known_season),
            };
            sqlx::query(
                "INSERT INTO episodes (series_id, season, episode, title, overview, air_date, monitored, still_url) VALUES (?,?,?,?,?,?,?,?)
                 ON CONFLICT(series_id, season, episode) DO UPDATE SET title = excluded.title, overview = excluded.overview, air_date = excluded.air_date, still_url = excluded.still_url",
            )
            .bind(id)
            .bind(season.season_number)
            .bind(ep.episode_number)
            .bind(ep.name.unwrap_or_default())
            .bind(ep.overview.unwrap_or_default())
            .bind(air)
            .bind(monitored)
            .bind(tmdb::still(&ep.still_path))
            .execute(&mut *tx)
            .await?;
        }
    }
    // Absolute numbers (anime): episodes counted across the regular seasons in order.
    sqlx::query(
        "UPDATE episodes SET absolute_number = (
             SELECT n FROM (SELECT id, ROW_NUMBER() OVER (ORDER BY season, episode) AS n FROM episodes WHERE series_id = ?1 AND season > 0) x
             WHERE x.id = episodes.id)
         WHERE series_id = ?1 AND season > 0",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// The season and episode numbers that anime absolute numbers stand for, if they are all
/// known and in one season.
pub fn map_absolute(eps: &[EpisodeRow], absolute: &[i32]) -> Option<(i32, Vec<i32>)> {
    let hits: Vec<&EpisodeRow> = absolute.iter().map(|a| eps.iter().find(|e| e.absolute_number == Some(*a as i64))).collect::<Option<_>>()?;
    let season = hits.first()?.season;
    hits.iter().all(|e| e.season == season).then(|| (season as i32, hits.iter().map(|e| e.episode as i32).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absolute_numbers_map_to_seasons() {
        let ep = |id: i64, season: i64, episode: i64, abs: i64| EpisodeRow {
            id,
            series_id: 1,
            season,
            episode,
            title: String::new(),
            overview: String::new(),
            air_date: None,
            monitored: true,
            file_path: None,
            file_size: None,
            file_quality: None,
            file_imported_at: None,
            last_search_at: None,
            absolute_number: Some(abs),
            still_url: None,
        };
        // Season 1 has 12 episodes, so absolute 13 is S02E01.
        let eps: Vec<EpisodeRow> = (1..=12).map(|e| ep(e, 1, e, e)).chain((1..=12).map(|e| ep(100 + e, 2, e, 12 + e))).collect();
        assert_eq!(map_absolute(&eps, &[13]), Some((2, vec![1])));
        assert_eq!(map_absolute(&eps, &[3, 4]), Some((1, vec![3, 4])));
        assert_eq!(map_absolute(&eps, &[12, 13]), None, "a file across two seasons isn't mapped");
        assert_eq!(map_absolute(&eps, &[99]), None);
        assert_eq!(map_absolute(&eps, &[]), None);
    }

    #[test]
    fn profile_logic() {
        let p = QualityProfile {
            id: 1,
            name: "x".into(),
            qualities: vec!["webdl-1080p".into(), "bluray-1080p".into()],
            cutoff: "bluray-1080p".into(),
            upgrade_allowed: true,
            kind: String::new(),
        };
        assert!(p.validate().is_ok());
        let mixed = QualityProfile { qualities: vec!["webdl-1080p".into(), "flac".into()], ..p.clone() };
        assert!(mixed.validate().is_err());
        assert!(p.wants_upgrade("webdl-1080p"));
        assert!(!p.wants_upgrade("bluray-1080p"));
        assert!(!p.wants_upgrade("remux-1080p"));
    }
}
