// crates/blofish-server/src/decision.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Decides whether a release suits a movie or episodes, and ranks releases.

//! Decide whether a release is acceptable for a movie or a set of episodes, and rank releases.

use crate::indexers::Release;
use crate::library::{EpisodeRow, MovieRow, QualityProfile, SeriesRow};
use crate::music::{AlbumFiles, AlbumRow, ArtistRow};
use crate::music_release;
use crate::parser::{self, ParsedRelease};
use crate::quality;

pub struct Blocklist {
    pub entries: Vec<(String, Option<String>, Option<String>)>, // title, guid, info_hash
}

impl Blocklist {
    pub fn contains(&self, r: &Release) -> bool {
        self.entries.iter().any(|(title, guid, hash)| {
            guid.as_deref().is_some_and(|g| g == r.guid) || (hash.is_some() && hash == &r.info_hash) || (title == &r.title && guid.is_none())
        })
    }
}

pub struct Common<'a> {
    pub profile: &'a QualityProfile,
    pub blocklist: &'a Blocklist,
    pub min_seeders: i64,
}

const MIN_SIZE: i64 = 20 * 1024 * 1024;
/// A short EP in MP3 can be this small.
const MIN_ALBUM_SIZE: i64 = 3 * 1024 * 1024;

fn common_checks(r: &Release, c: &Common, out: &mut Vec<String>) {
    common_checks_sized(r, c, MIN_SIZE, "a video", out)
}

fn common_checks_sized(r: &Release, c: &Common, min_size: i64, what: &str, out: &mut Vec<String>) {
    if !c.profile.allows(&r.quality.id) {
        out.push(format!("{} is not allowed by profile {}", r.quality.name, c.profile.name));
    }
    if r.seeders < c.min_seeders {
        out.push(format!("{} seeders (minimum {})", r.seeders, c.min_seeders));
    }
    if r.size > 0 && r.size < min_size {
        out.push(format!("release is too small to be {what}"));
    }
    if c.blocklist.contains(r) {
        out.push("release is blocklisted".into());
    }
}

/// Upgrade rule for one existing file: accept if there is no file, or the profile wants an upgrade
/// and the release is strictly better (or the same quality as a proper/repack).
fn upgrade_rejection(existing: Option<&str>, r: &Release, p: &ParsedRelease, profile: &QualityProfile) -> Option<String> {
    let existing = existing?;
    let cur = quality::by_id(existing);
    if !profile.wants_upgrade(existing) {
        return Some(format!("existing file {} meets the cutoff", cur.name));
    }
    let better = r.quality.rank > cur.rank || (r.quality.rank == cur.rank && p.proper);
    if !better {
        return Some(format!("not an upgrade over existing {}", cur.name));
    }
    None
}

pub fn titles_match(release_clean: &str, title: &str, year: Option<i64>) -> bool {
    let t = parser::clean_title(title);
    if release_clean == t {
        return true;
    }
    if let Some(y) = year {
        // "Doctor Who 2005" style series titles, and titles with the year stripped
        if release_clean == format!("{t}{y}") || format!("{release_clean}{y}") == t {
            return true;
        }
    }
    false
}

pub fn evaluate_movie(r: &Release, m: &MovieRow, c: &Common) -> Vec<String> {
    let p = parser::parse(&r.title);
    let mut out = Vec::new();
    if p.season.is_some() {
        out.push("looks like a TV release".into());
    }
    if !titles_match(&p.clean_title, &m.title, m.year) {
        out.push(format!("title \"{}\" does not match", p.title));
    }
    if let (Some(ry), Some(my)) = (p.year, m.year)
        && (ry as i64 - my).abs() > 1
    {
        out.push(format!("year {ry} does not match {my}"));
    }
    common_checks(r, c, &mut out);
    if let Some(rej) = upgrade_rejection(m.file_quality.as_deref().filter(|_| m.file_path.is_some()), r, &p, c.profile) {
        out.push(rej);
    }
    out
}

/// What we're looking for in a TV search.
pub enum TvTarget<'a> {
    /// Specific episodes (all in one season). Season packs are rejected.
    Episodes(&'a [EpisodeRow]),
    /// A whole season: packs preferred; single episodes accepted if they are wanted.
    Season { season: i64, wanted: &'a [EpisodeRow] },
}

pub fn evaluate_tv(r: &Release, s: &SeriesRow, target: &TvTarget, c: &Common) -> Vec<String> {
    let mut p = parser::parse(&r.title);
    // Anime: absolute numbers already mapped to season/episodes by the search (search::map_anime).
    if p.season.is_none() && r.season.is_some() && !p.absolute.is_empty() {
        p.season = r.season;
        p.episodes = r.episodes.clone();
    }
    let mut out = Vec::new();
    if !titles_match(&p.clean_title, &s.title, s.year) {
        out.push(format!("title \"{}\" does not match", p.title));
    }
    common_checks(r, c, &mut out);
    let Some(season) = p.season else {
        out.push("no season/episode in release title".into());
        return out;
    };
    if p.multi_season {
        out.push("multi-season packs are not supported".into());
        return out;
    }
    let (wanted, is_season_search): (&[EpisodeRow], bool) = match target {
        TvTarget::Episodes(e) => (e, false),
        TvTarget::Season { wanted, .. } => (wanted, true),
    };
    let target_season = match target {
        TvTarget::Episodes(e) => e.first().map(|e| e.season).unwrap_or(-1),
        TvTarget::Season { season, .. } => *season,
    };
    if season as i64 != target_season {
        out.push(format!("season {season} is not season {target_season}"));
        return out;
    }
    let covered: Vec<&EpisodeRow> = if p.full_season {
        if !is_season_search {
            out.push("season pack, but searching for single episodes".into());
            return out;
        }
        wanted.iter().collect()
    } else {
        let hits: Vec<&EpisodeRow> = wanted.iter().filter(|e| p.episodes.contains(&(e.episode as i32))).collect();
        if hits.is_empty() {
            out.push(format!("episodes {:?} are not wanted", p.episodes));
            return out;
        }
        hits
    };
    // Every covered episode must accept the release (new file or upgrade).
    for e in covered {
        if let Some(rej) = upgrade_rejection(e.file_quality.as_deref().filter(|_| e.file_path.is_some()), r, &p, c.profile) {
            out.push(format!("{}: {rej}", e.code()));
        }
    }
    out
}

/// A release for one album. `r.quality` must be the music quality
/// (`music_release::detect_quality`), which the music search sets.
pub fn evaluate_album(r: &Release, artist: &ArtistRow, album: &AlbumRow, files: &AlbumFiles, c: &Common) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(why) = music_release::mismatch(&r.title, &artist.name, &album.title) {
        out.push(why);
    }
    common_checks_sized(r, c, MIN_ALBUM_SIZE, "an album", &mut out);
    // Upgrades: only a complete album is compared, by its worst file.
    if files.complete()
        && let Some(cur) = files.quality.as_deref()
    {
        let p = parser::parse(&r.title);
        if let Some(rej) = upgrade_rejection(Some(cur), r, &p, c.profile) {
            out.push(rej);
        }
    }
    out
}

/// A release for one book. `r.quality` must be the book quality (`book_release::detect_quality`).
pub fn evaluate_book(r: &Release, author: &crate::books::AuthorRow, book: &crate::books::BookRow, c: &Common) -> Vec<String> {
    let mut out = Vec::new();
    let narrators: Vec<String> = serde_json::from_str(&book.narrators).unwrap_or_default();
    if let Some(why) = crate::book_release::mismatch(&r.title, &author.name, &book.title, &narrators) {
        out.push(why);
    }
    let audiobook = author.kind == "audiobook";
    if let Some(why) = crate::book_release::wrong_kind(&r.title, r.size, audiobook) {
        out.push(why);
    }
    if let Some(why) = crate::book_release::wrong_language(&r.title, book.language.as_deref()) {
        out.push(why);
    }
    // An audiobook below 24 kbps for its length is something else (a sample, an interview).
    if audiobook
        && let Some(min) = book.runtime_min.filter(|m| *m > 30)
        && r.size > 0
        && r.size < min * 60 * 3000
    {
        out.push(format!("too small for a {}-hour audiobook", (min + 30) / 60));
    }
    // An ebook can be a few hundred kilobytes; an audiobook is many megabytes.
    let (min, what) = if audiobook { (5 * 1024 * 1024, "an audiobook") } else { (50 * 1024, "a book") };
    common_checks_sized(r, c, min, what, &mut out);
    let p = parser::parse(&r.title);
    if let Some(rej) = upgrade_rejection(book.file_quality.as_deref().filter(|_| book.file_path.is_some()), r, &p, c.profile) {
        out.push(rej);
    }
    out
}

/// Best first: season packs (when allowed), quality, proper, seeders, indexer priority.
pub fn rank(releases: &mut [Release]) {
    releases.sort_by(|a, b| {
        let key = |r: &Release| {
            let p = parser::parse(&r.title);
            (
                r.approved.unwrap_or(false),
                r.full_season,
                r.quality.rank,
                p.proper,
                r.seeders.min(100) / 10, // bucket so a few seeders don't beat quality signals below
                -r.priority,
                r.seeders,
            )
        };
        key(b).cmp(&key(a))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::indexers::QualityJson;

    fn rel(title: &str, seeders: i64) -> Release {
        let p = parser::parse(title);
        Release {
            guid: title.into(),
            title: title.into(),
            indexer_id: 1,
            indexer: "x".into(),
            download_url: "magnet:?".into(),
            info_url: None,
            size: 2_000_000_000,
            seeders,
            leechers: 0,
            published: None,
            quality: QualityJson::from(p.quality),
            parsed_title: p.title,
            year: p.year,
            season: p.season,
            episodes: p.episodes,
            full_season: p.full_season,
            approved: None,
            rejections: None,
            info_hash: None,
            priority: 25,
        }
    }

    fn profile() -> QualityProfile {
        QualityProfile {
            id: 1,
            name: "HD".into(),
            qualities: vec!["webdl-1080p".into(), "bluray-1080p".into()],
            cutoff: "bluray-1080p".into(),
            upgrade_allowed: true,
            kind: "video".into(),
        }
    }

    fn movie(file: Option<&str>) -> MovieRow {
        MovieRow {
            id: 1,
            tmdb_id: Some(603),
            imdb_id: None,
            title: "The Matrix".into(),
            year: Some(1999),
            overview: String::new(),
            poster_url: None,
            backdrop_url: None,
            monitored: true,
            quality_profile_id: 1,
            root_folder_id: 1,
            path: "/m".into(),
            file_path: file.map(|_| "/m/x.mkv".into()),
            file_size: None,
            file_quality: file.map(Into::into),
            file_imported_at: None,
            last_search_at: None,
            added_at: String::new(),
            source: "user".into(),
            facts: None,
        }
    }

    fn ep(season: i64, episode: i64, file: Option<&str>) -> EpisodeRow {
        EpisodeRow {
            id: episode,
            series_id: 1,
            season,
            episode,
            title: String::new(),
            overview: String::new(),
            air_date: Some("2020-01-01".into()),
            monitored: true,
            file_path: file.map(|_| "/x".into()),
            file_size: None,
            file_quality: file.map(Into::into),
            file_imported_at: None,
            last_search_at: None,
            absolute_number: Some(episode),
            still_url: None,
        }
    }

    fn series() -> SeriesRow {
        SeriesRow {
            id: 1,
            tmdb_id: 1,
            tvdb_id: None,
            imdb_id: None,
            title: "Severance".into(),
            year: Some(2022),
            overview: String::new(),
            poster_url: None,
            backdrop_url: None,
            status: "continuing".into(),
            monitored: true,
            quality_profile_id: 1,
            root_folder_id: 1,
            path: "/tv".into(),
            refreshed_at: None,
            added_at: String::new(),
            source: "user".into(),
            facts: None,
        }
    }

    #[test]
    fn movie_decisions() {
        let bl = Blocklist { entries: vec![] };
        let p = profile();
        let c = Common { profile: &p, blocklist: &bl, min_seeders: 1 };
        assert!(evaluate_movie(&rel("The.Matrix.1999.1080p.BluRay.x264", 10), &movie(None), &c).is_empty());
        assert!(!evaluate_movie(&rel("The.Matrix.Reloaded.2003.1080p.BluRay", 10), &movie(None), &c).is_empty());
        assert!(!evaluate_movie(&rel("The.Matrix.1999.720p.BluRay", 10), &movie(None), &c).is_empty());
        assert!(!evaluate_movie(&rel("The.Matrix.1999.1080p.BluRay", 0), &movie(None), &c).is_empty());
        // upgrade from webdl to bluray accepted, not the other way round
        assert!(evaluate_movie(&rel("The.Matrix.1999.1080p.BluRay", 5), &movie(Some("webdl-1080p")), &c).is_empty());
        assert!(!evaluate_movie(&rel("The.Matrix.1999.1080p.WEB-DL", 5), &movie(Some("bluray-1080p")), &c).is_empty());
    }

    #[test]
    fn tv_decisions() {
        let bl = Blocklist { entries: vec![] };
        let p = profile();
        let c = Common { profile: &p, blocklist: &bl, min_seeders: 1 };
        let s = series();
        let wanted = vec![ep(2, 3, None)];
        assert!(evaluate_tv(&rel("Severance.S02E03.1080p.WEB-DL", 5), &s, &TvTarget::Episodes(&wanted), &c).is_empty());
        assert!(!evaluate_tv(&rel("Severance.S02E04.1080p.WEB-DL", 5), &s, &TvTarget::Episodes(&wanted), &c).is_empty());
        assert!(!evaluate_tv(&rel("Severance.S02.1080p.WEB-DL", 5), &s, &TvTarget::Episodes(&wanted), &c).is_empty());
        let season = vec![ep(2, 1, None), ep(2, 2, None)];
        assert!(evaluate_tv(&rel("Severance.S02.1080p.WEB-DL", 5), &s, &TvTarget::Season { season: 2, wanted: &season }, &c).is_empty());
        assert!(!evaluate_tv(&rel("Severance.S01.1080p.WEB-DL", 5), &s, &TvTarget::Season { season: 2, wanted: &season }, &c).is_empty());
    }

    #[test]
    fn album_decisions() {
        let bl = Blocklist { entries: vec![] };
        let p = QualityProfile {
            id: 2,
            name: "Lossless".into(),
            qualities: vec!["alac".into(), "flac".into(), "flac-24".into()],
            cutoff: "flac".into(),
            upgrade_allowed: true,
            kind: "audio".into(),
        };
        let c = Common { profile: &p, blocklist: &bl, min_seeders: 1 };
        let artist = ArtistRow {
            id: 1,
            mbid: "m".into(),
            name: "Radiohead".into(),
            sort_name: String::new(),
            disambiguation: String::new(),
            artist_type: None,
            country: None,
            overview: String::new(),
            image_url: None,
            backdrop_url: None,
            genres: "[]".into(),
            monitored: true,
            monitor_new: "all".into(),
            quality_profile_id: 2,
            root_folder_id: 1,
            path: "/music/Radiohead".into(),
            source: "user".into(),
            refreshed_at: None,
            added_at: String::new(),
        };
        let album = AlbumRow {
            id: 1,
            artist_id: 1,
            mbid: "a".into(),
            title: "OK Computer".into(),
            disambiguation: String::new(),
            album_type: "Album".into(),
            secondary_types: "[]".into(),
            release_date: Some("1997-05-21".into()),
            cover_url: None,
            monitored: true,
            release_mbid: None,
            tracks_refreshed_at: None,
            last_search_at: None,
            added_at: String::new(),
        };
        let music = |title: &str, size: i64| {
            let mut r = rel(title, 10);
            r.quality = music_release::detect_quality(title).into();
            r.size = size;
            r
        };
        let none = AlbumFiles::default();
        assert!(evaluate_album(&music("Radiohead - OK Computer (1997) [FLAC]", 400_000_000), &artist, &album, &none, &c).is_empty());
        assert!(!evaluate_album(&music("Radiohead - OK Computer (1997) [MP3 320]", 100_000_000), &artist, &album, &none, &c).is_empty(), "MP3 isn't lossless");
        assert!(!evaluate_album(&music("Radiohead - Amnesiac (2001) [FLAC]", 400_000_000), &artist, &album, &none, &c).is_empty());
        assert!(!evaluate_album(&music("Radiohead - OK Computer [FLAC]", 1_000_000), &artist, &album, &none, &c).is_empty(), "too small");
        let have = |q: &str| AlbumFiles { tracks: 12, files: 12, size: 1, quality: Some(q.into()) };
        assert!(evaluate_album(&music("Radiohead - OK Computer [FLAC]", 400_000_000), &artist, &album, &have("alac"), &c).is_empty(), "upgrade");
        assert!(!evaluate_album(&music("Radiohead - OK Computer [FLAC 24bit]", 900_000_000), &artist, &album, &have("flac"), &c).is_empty(), "cutoff met");
        let partial = AlbumFiles { tracks: 12, files: 5, size: 1, quality: Some("flac".into()) };
        assert!(evaluate_album(&music("Radiohead - OK Computer [FLAC]", 400_000_000), &artist, &album, &partial, &c).is_empty(), "fills in the rest");
    }

    #[test]
    fn ranking() {
        let mut v = vec![rel("A.2020.1080p.WEB-DL", 100), rel("A.2020.1080p.BluRay", 5), rel("A.2020.720p.BluRay", 500)];
        for r in &mut v {
            r.approved = Some(true);
        }
        v[2].approved = Some(false);
        rank(&mut v);
        assert_eq!(v[0].title, "A.2020.1080p.BluRay");
        assert_eq!(v[2].title, "A.2020.720p.BluRay");
    }
}
