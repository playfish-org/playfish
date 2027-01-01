// crates/blofish-server/src/settings.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Application settings structure, defaults and naming options.

use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub tmdb_api_key: String,
    pub torrent_url: String,
    pub torrent_api_key: String,
    pub plex_url: String,
    pub plex_token: String,
    /// Where people open Playfish (e.g. "http://nas:7980"): Blofish's own page links there.
    pub playfish_url: String,
    /// Audiobookshelf (books and audiobooks): rescanned after imports. Empty URL = off.
    pub audiobookshelf_url: String,
    pub audiobookshelf_token: String,
    pub import_mode: ImportMode,
    pub rss_interval_minutes: u32,
    pub hunter_enabled: bool,
    pub hunter_interval_minutes: u32,
    pub hunter_missing_per_run: u32,
    pub hunter_upgrades_per_run: u32,
    pub hunter_max_searches_per_hour: u32,
    pub auto_approve_admin_requests: bool,
    pub min_seeders: u32,
    /// Where the torrent client saves downloads (a folder per category inside it), as the torrent
    /// client's container sees it; empty = its own default (/data/torrents). Put it on the same
    /// share as the library, or imports have to copy instead of hardlink.
    pub download_folder: String,
    /// Seeding limits for imported downloads: when one is reached the torrent is removed and its
    /// downloaded files deleted (the library copy stays). None = no limit.
    /// Defaults: ratio 2, one week (168 h), no upload limit.
    pub seed_ratio_limit: Option<f64>,
    pub seed_time_limit_hours: Option<u32>,
    pub seed_upload_limit_gb: Option<f64>,
    /// FlareSolverr address for sites behind Cloudflare/DDoS-Guard bot checks; empty = off.
    pub flaresolverr_url: String,
    /// ISO 3166-1 country for age ratings, release dates and where to stream.
    pub region: String,
    /// How often to scan the root folders for files added or removed outside Blofish; 0 = never.
    pub library_scan_interval_minutes: u32,
    /// Add folders the scan doesn't know to the library (matched on TMDB by name).
    pub library_scan_add_new: bool,

    // Naming (see naming.rs). Formats use Radarr/Sonarr tokens.
    /// Name imported movie files with `movie_file_format`; off keeps the release's file name.
    pub rename_movies: bool,
    /// Name imported episode files with `episode_file_format`; off keeps the release's file name.
    pub rename_episodes: bool,
    /// Swap characters Windows shares refuse for look-alikes (/ → +, ? → !); off removes them.
    pub replace_illegal_characters: bool,
    pub colon_replacement: ColonReplacement,
    pub movie_folder_format: String,
    pub movie_file_format: String,
    pub series_folder_format: String,
    pub season_folder_format: String,
    pub episode_file_format: String,
    /// Series in an anime library (absolute numbers).
    pub anime_episode_file_format: String,
    pub multi_episode_style: MultiEpisodeStyle,
    /// Name imported music with the formats below; off keeps the release's file names.
    pub rename_tracks: bool,
    pub artist_folder_format: String,
    pub album_folder_format: String,
    pub track_file_format: String,
    /// Albums of more than one disc.
    pub multi_disc_track_file_format: String,
    /// Name imported books with the formats below; off keeps the release's names.
    pub rename_books: bool,
    pub author_folder_format: String,
    pub book_folder_format: String,
    /// An ebook's file, or an audiobook that is a single file.
    pub book_file_format: String,

    /// Library kinds whose pictures go through Blofish's image cache (see images.rs); the others
    /// are loaded straight from TMDB, MusicBrainz, Audible and the like.
    pub image_cache_kinds: Vec<String>,
}

impl Settings {
    pub fn caches_images(&self, kind: &str) -> bool {
        self.image_cache_kinds.iter().any(|k| k == kind)
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ColonReplacement {
    Delete,
    Dash,
    SpaceDash,
    SpaceDashSpace,
    Smart,
}

/// How a file holding several episodes is named: S01E01-02-03 (extend), S01E01.S01E02 (duplicate),
/// S01E01E02 (repeat), S01E01-E02 (scene), S01E01-03 (range), S01E01-E03 (prefixed range).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MultiEpisodeStyle {
    Extend,
    Duplicate,
    Repeat,
    Scene,
    Range,
    PrefixedRange,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ImportMode {
    Hardlink,
    Copy,
    Move,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            tmdb_api_key: String::new(),
            torrent_url: crate::env("TORRENT_URL").unwrap_or_else(|_| "http://localhost:9091".into()),
            torrent_api_key: crate::env("TORRENT_API_KEY").unwrap_or_default(),
            plex_url: String::new(),
            plex_token: String::new(),
            playfish_url: String::new(),
            audiobookshelf_url: String::new(),
            audiobookshelf_token: String::new(),
            import_mode: ImportMode::Copy,
            rss_interval_minutes: 15,
            hunter_enabled: true,
            hunter_interval_minutes: 30,
            hunter_missing_per_run: 2,
            hunter_upgrades_per_run: 1,
            hunter_max_searches_per_hour: 20,
            auto_approve_admin_requests: true,
            min_seeders: 1,
            download_folder: String::new(),
            seed_ratio_limit: Some(2.0),
            seed_time_limit_hours: Some(168),
            seed_upload_limit_gb: None,
            flaresolverr_url: crate::env("FLARESOLVERR_URL").unwrap_or_default(),
            region: "US".into(),
            library_scan_interval_minutes: 30,
            library_scan_add_new: true,
            rename_movies: true,
            rename_episodes: true,
            replace_illegal_characters: true,
            colon_replacement: ColonReplacement::Smart,
            movie_folder_format: "{Movie Title} ({Release Year})".into(),
            movie_file_format: "{Movie Title} ({Release Year}) {Quality Full}".into(),
            series_folder_format: "{Series Title} ({Series Year})".into(),
            season_folder_format: "Season {season:00}".into(),
            episode_file_format: "{Series Title} - S{season:00}E{episode:00} - {Episode Title} {Quality Full}".into(),
            anime_episode_file_format: "{Series Title} - S{season:00}E{episode:00} - {absolute:000} - {Episode Title} {Quality Full}".into(),
            multi_episode_style: MultiEpisodeStyle::Extend,
            rename_tracks: true,
            artist_folder_format: "{Artist Name}".into(),
            album_folder_format: "{Album Title} ({Release Year})".into(),
            track_file_format: "{track:00} - {Track Title}".into(),
            multi_disc_track_file_format: "{medium}-{track:00} - {Track Title}".into(),
            rename_books: true,
            author_folder_format: "{Author Name}".into(),
            book_folder_format: "{Book Title} ({Release Year})".into(),
            book_file_format: "{Book Title} - {Author Name}".into(),
            image_cache_kinds: crate::libraries::KINDS.iter().map(|k| k.to_string()).collect(),
        }
    }
}

pub async fn load(db: &SqlitePool) -> anyhow::Result<Settings> {
    let row: Option<(String,)> = sqlx::query_as("SELECT data FROM settings WHERE id = 1").fetch_optional(db).await?;
    let mut s: Settings = match &row {
        Some((data,)) => serde_json::from_str(data).unwrap_or_default(),
        None => Settings::default(),
    };
    // The torrent client's container was argus-torrent before the rename.
    let renamed = s.torrent_url.contains("//argus-torrent:");
    if renamed {
        s.torrent_url = s.torrent_url.replace("//argus-torrent:", "//playfish-torrent:");
    }
    if renamed || row.is_none() {
        save(db, &s).await?;
    }
    Ok(s)
}

pub async fn save(db: &SqlitePool, s: &Settings) -> anyhow::Result<()> {
    sqlx::query("INSERT INTO settings (id, data) VALUES (1, ?) ON CONFLICT(id) DO UPDATE SET data = excluded.data")
        .bind(serde_json::to_string(s)?)
        .execute(db)
        .await?;
    Ok(())
}
