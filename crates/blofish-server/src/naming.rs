// crates/blofish-server/src/naming.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// File and folder naming from user formats with Radarr and Sonarr style tokens.

//! File and folder names from user formats such as "{Movie Title} ({Release Year}) {Quality Full}",
//! the way Radarr and Sonarr name them, so a library they built keeps one naming scheme.
//!
//! A token is `{Name}` or `{Name:format}`. Names ignore case, and a `.`, `_` or `-` between
//! words ("{Movie.Title}") also replaces the spaces in the value ("The.Movie.Title").
//! Numbers take a zero-padding format: `{season:00}` → "01". Unknown tokens are left as typed
//! (and `validate` reports them). Brackets left empty by a missing value are dropped.

use crate::settings::{ColonReplacement, MultiEpisodeStyle, Settings};
use once_cell::sync::Lazy;
use regex::Regex;
use serde::Serialize;

static TOKEN: Lazy<Regex> = Lazy::new(|| Regex::new(r"\{([^{}:]+)(?::([^{}]*))?\}").unwrap());
static EMPTY_BRACKETS: Lazy<Regex> = Lazy::new(|| Regex::new(r"\(\s*\)|\[\s*\]|\{\s*\}").unwrap());
/// "S{season:00}E{episode:00}" or "{season}x{episode:00}": the part a multi-episode style repeats.
static EPISODE_CODE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)(s?)\{season(?::(0*))?\}([ex])\{episode(?::(0*))?\}").unwrap());
static PART_NUMBER: Lazy<Regex> = Lazy::new(|| Regex::new(r"\s*(?:\(\d+\)|,?\s+part\s+\d+)$").unwrap());

pub const MOVIE_TOKENS: &[&str] = &["Movie Title", "Movie CleanTitle", "Movie TitleThe", "Release Year", "Quality Full", "Quality Title", "ImdbId", "TmdbId"];
pub const SERIES_TOKENS: &[&str] = &["Series Title", "Series CleanTitle", "Series TitleThe", "Series Year", "ImdbId", "TvdbId", "TmdbId"];
pub const EPISODE_TOKENS: &[&str] =
    &["season", "episode", "absolute", "Episode Title", "Episode CleanTitle", "Air-Date", "Air Date", "Quality Full", "Quality Title"];
pub const ARTIST_TOKENS: &[&str] = &["Artist Name", "Artist CleanName", "Artist NameThe", "Artist MbId"];
pub const ALBUM_TOKENS: &[&str] = &[
    "Album Title",
    "Album CleanTitle",
    "Album TitleThe",
    "Album Type",
    "Release Year",
    "Album MbId",
    "MediaInfo AudioCodec",
    "MediaInfo AudioBitsPerSample",
    "MediaInfo AudioSampleRate",
];
pub const AUTHOR_TOKENS: &[&str] = &["Author Name", "Author CleanName", "Author NameThe", "Author SortName"];
pub const BOOK_TOKENS: &[&str] =
    &["Book Title", "Book CleanTitle", "Book TitleThe", "Book Subtitle", "Series Title", "Series Position", "Release Year", "Narrator", "Quality Full"];
pub const TRACK_TOKENS: &[&str] = &["track", "medium", "Track Title", "Track CleanTitle", "Quality Full", "Quality Title"];

pub struct Movie<'a> {
    pub title: &'a str,
    pub year: Option<i64>,
    pub imdb_id: Option<&'a str>,
    pub tmdb_id: Option<i64>,
}

pub struct Series<'a> {
    pub title: &'a str,
    pub year: Option<i64>,
    pub imdb_id: Option<&'a str>,
    pub tvdb_id: Option<i64>,
    pub tmdb_id: i64,
}

pub struct Episode<'a> {
    pub episode: i64,
    /// Anime: counted across the regular seasons.
    pub absolute: Option<i64>,
    pub title: &'a str,
    pub air_date: Option<&'a str>,
}

pub struct Artist<'a> {
    pub name: &'a str,
    pub mbid: &'a str,
}

pub struct Album<'a> {
    pub title: &'a str,
    pub year: Option<i64>,
    pub album_type: &'a str,
    pub mbid: &'a str,
    /// What the album's files hold ("FLAC", 24 bit, 96 kHz), for the MediaInfo tokens.
    pub media: MediaInfo,
}

/// Audio details of an album's files (the most common among them).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MediaInfo {
    pub codec: Option<String>,
    pub bits: Option<i64>,
    pub sample_rate: Option<i64>,
}

impl MediaInfo {
    /// The codec as Lidarr names it, from a music quality id.
    pub fn codec_of(quality: &str) -> Option<String> {
        let c = match quality {
            "flac" | "flac-24" => "FLAC",
            "alac" => "ALAC",
            "wav" => "PCM",
            "aac" => "AAC",
            "ogg" => "Vorbis",
            q if q.starts_with("mp3") => "MP3",
            _ => return None,
        };
        Some(c.into())
    }
}

/// 44100 → "44.1", 96000 → "96" (kHz, as Lidarr writes it).
fn khz(hz: i64) -> String {
    let s = format!("{:.1}", hz as f64 / 1000.0);
    s.trim_end_matches(".0").to_string()
}

pub struct Track<'a> {
    pub disc: i64,
    pub number: i64,
    pub title: &'a str,
}

pub struct Author<'a> {
    pub name: &'a str,
}

pub struct Book<'a> {
    pub title: &'a str,
    pub subtitle: &'a str,
    pub series: Option<&'a str>,
    pub position: Option<&'a str>,
    pub year: Option<i64>,
    pub narrator: Option<&'a str>,
}

// ------------------------------------------------------------------ names

pub fn movie_folder(s: &Settings, m: &Movie) -> String {
    render(s, &s.movie_folder_format, |t, _| movie_value(m, None, t))
}

/// Without the extension.
pub fn movie_file(s: &Settings, m: &Movie, quality: &str) -> String {
    render(s, &s.movie_file_format, |t, _| movie_value(m, Some(quality), t))
}

pub fn series_folder(s: &Settings, x: &Series) -> String {
    render(s, &s.series_folder_format, |t, _| series_value(x, t))
}

pub fn season_folder(s: &Settings, season: i64) -> String {
    if season == 0 {
        return "Specials".into();
    }
    render(s, &s.season_folder_format, |t, f| (t == "season").then(|| pad(season, f)))
}

/// Without the extension. `episodes` are in order and all in `season`. `anime` uses the anime
/// episode format (series in an anime library).
pub fn episode_file(s: &Settings, x: &Series, season: i64, episodes: &[Episode], quality: &str, anime: bool) -> String {
    let format = if anime { &s.anime_episode_file_format } else { &s.episode_file_format };
    let format = expand_multi(format, s.multi_episode_style, season, episodes);
    let last = episodes.last().unwrap_or(&episodes[0]);
    let first = &episodes[0];
    let title = episode_title(episodes);
    render(s, &format, |t, f| match t {
        "season" => Some(pad(season, f)),
        "episode" => Some(pad(first.episode, f)),
        "absolute" => first.absolute.map(|a| match last.absolute {
            Some(l) if l != a => format!("{}-{}", pad(a, f), pad(l, f)),
            _ => pad(a, f),
        }),
        "episode title" => Some(title.clone()),
        "episode cleantitle" => Some(clean_title(&title)),
        "air-date" | "air date" => first.air_date.map(|d| if t == "air date" { d.replace('-', " ") } else { d.to_string() }),
        "quality full" | "quality title" => Some(quality.to_string()),
        _ => series_value(x, t),
    })
}

pub fn artist_folder(s: &Settings, a: &Artist) -> String {
    render(s, &s.artist_folder_format, |t, _| artist_value(a, t))
}

pub fn album_folder(s: &Settings, a: &Artist, b: &Album) -> String {
    render(s, &s.album_folder_format, |t, _| album_value(b, t).or_else(|| artist_value(a, t)))
}

/// Without the extension. `discs` is how many discs the album has: albums of more than one use
/// the multi-disc format.
pub fn track_file(s: &Settings, a: &Artist, b: &Album, t: &Track, discs: i64, quality: &str) -> String {
    let format = if discs > 1 { &s.multi_disc_track_file_format } else { &s.track_file_format };
    render(s, format, |k, f| match k {
        "track" => Some(pad(t.number, f)),
        "medium" => Some(pad(t.disc, f)),
        "track title" => Some(t.title.to_string()),
        "track cleantitle" => Some(clean_title(t.title)),
        "quality full" | "quality title" => Some(quality.to_string()),
        _ => album_value(b, k).or_else(|| artist_value(a, k)),
    })
}

pub fn author_folder(s: &Settings, a: &Author) -> String {
    render(s, &s.author_folder_format, |t, _| author_value(a, t))
}

pub fn book_folder(s: &Settings, a: &Author, b: &Book) -> String {
    render(s, &s.book_folder_format, |t, f| book_value(b, None, t, f).or_else(|| author_value(a, t)))
}

/// Without the extension: an ebook's file, or an audiobook that is one file.
pub fn book_file(s: &Settings, a: &Author, b: &Book, quality: &str) -> String {
    render(s, &s.book_file_format, |t, f| book_value(b, Some(quality), t, f).or_else(|| author_value(a, t)))
}

fn author_value(a: &Author, t: &str) -> Option<String> {
    match t {
        "author name" => Some(a.name.to_string()),
        "author cleanname" => Some(clean_title(a.name)),
        "author namethe" => Some(title_the(a.name)),
        // "Isaac Asimov" → "Asimov, Isaac"
        "author sortname" => Some(match a.name.rsplit_once(' ') {
            Some((first, last)) => format!("{last}, {first}"),
            None => a.name.to_string(),
        }),
        _ => None,
    }
}

fn book_value(b: &Book, quality: Option<&str>, t: &str, f: Option<&str>) -> Option<String> {
    match t {
        "book title" => Some(b.title.to_string()),
        "book cleantitle" => Some(clean_title(b.title)),
        "book titlethe" => Some(title_the(b.title)),
        "book subtitle" => Some(b.subtitle.to_string()).filter(|s| !s.is_empty()),
        "series title" => b.series.map(String::from),
        "series position" => b.position.map(|p| match (p.parse::<i64>(), f) {
            (Ok(n), Some(_)) => pad(n, f),
            _ => p.to_string(),
        }),
        "release year" => b.year.map(|y| y.to_string()),
        "narrator" => b.narrator.map(String::from),
        "quality full" | "quality title" => quality.map(String::from),
        _ => None,
    }
}

fn artist_value(a: &Artist, t: &str) -> Option<String> {
    match t {
        "artist name" => Some(a.name.to_string()),
        "artist cleanname" => Some(clean_title(a.name)),
        "artist namethe" => Some(title_the(a.name)),
        "artist mbid" => Some(a.mbid.to_string()),
        _ => None,
    }
}

fn album_value(b: &Album, t: &str) -> Option<String> {
    match t {
        "album title" => Some(b.title.to_string()),
        "album cleantitle" => Some(clean_title(b.title)),
        "album titlethe" => Some(title_the(b.title)),
        "album type" => Some(b.album_type.to_string()),
        "mediainfo audiocodec" => b.media.codec.clone(),
        "mediainfo audiobitspersample" => b.media.bits.map(|n| n.to_string()),
        "mediainfo audiosamplerate" => b.media.sample_rate.map(khz),
        "release year" => b.year.map(|y| y.to_string()),
        "album mbid" => Some(b.mbid.to_string()),
        _ => None,
    }
}

fn movie_value(m: &Movie, quality: Option<&str>, t: &str) -> Option<String> {
    match t {
        "movie title" => Some(m.title.to_string()),
        "movie cleantitle" => Some(clean_title(m.title)),
        "movie titlethe" => Some(title_the(m.title)),
        "release year" => m.year.map(|y| y.to_string()),
        "quality full" | "quality title" => quality.map(String::from),
        "imdbid" => m.imdb_id.map(String::from),
        "tmdbid" => m.tmdb_id.map(|t| t.to_string()),
        _ => None,
    }
}

fn series_value(x: &Series, t: &str) -> Option<String> {
    match t {
        "series title" => Some(x.title.to_string()),
        "series cleantitle" => Some(clean_title(x.title)),
        "series titlethe" => Some(title_the(x.title)),
        "series year" => x.year.map(|y| y.to_string()),
        "imdbid" => x.imdb_id.map(String::from),
        "tvdbid" => x.tvdb_id.map(|i| i.to_string()),
        "tmdbid" => Some(x.tmdb_id.to_string()),
        _ => None,
    }
}

/// "Pilot (1)" + "Pilot (2)" → "Pilot"; different titles → "One + Two".
fn episode_title(episodes: &[Episode]) -> String {
    let base: Vec<String> = episodes.iter().map(|e| PART_NUMBER.replace(e.title, "").into_owned()).collect();
    if episodes.len() > 1 && base.iter().all(|b| b == &base[0]) {
        return base[0].clone();
    }
    let mut titles: Vec<&str> = episodes.iter().map(|e| e.title).filter(|t| !t.is_empty()).collect();
    titles.dedup();
    titles.join(" + ")
}

/// Repeat the episode code for each episode of a multi-episode file, in the chosen style.
fn expand_multi(format: &str, style: MultiEpisodeStyle, season: i64, episodes: &[Episode]) -> String {
    if episodes.len() < 2 {
        return format.to_string();
    }
    let Some(c) = EPISODE_CODE.captures(format) else { return format.to_string() };
    let (s_prefix, sep) = (&c[1], &c[3]);
    let ep_pad = |n: i64| pad(n, c.get(4).map(|m| m.as_str()));
    let season_s = pad(season, c.get(2).map(|m| m.as_str()));
    let code = |n: i64| format!("{s_prefix}{season_s}{sep}{}", ep_pad(n));
    let nums: Vec<i64> = episodes.iter().map(|e| e.episode).collect();
    let (first, last) = (nums[0], *nums.last().unwrap());
    let rest = &nums[1..];
    let expanded = match style {
        MultiEpisodeStyle::Extend => std::iter::once(code(first)).chain(rest.iter().map(|&n| ep_pad(n))).collect::<Vec<_>>().join("-"),
        MultiEpisodeStyle::Duplicate => nums.iter().map(|&n| code(n)).collect::<Vec<_>>().join("."),
        MultiEpisodeStyle::Repeat => code(first) + &rest.iter().map(|&n| format!("{sep}{}", ep_pad(n))).collect::<String>(),
        MultiEpisodeStyle::Scene => code(first) + &rest.iter().map(|&n| format!("-{sep}{}", ep_pad(n))).collect::<String>(),
        MultiEpisodeStyle::Range => format!("{}-{}", code(first), ep_pad(last)),
        MultiEpisodeStyle::PrefixedRange => format!("{}-{sep}{}", code(first), ep_pad(last)),
    };
    format.replacen(&c[0], &expanded, 1)
}

// ------------------------------------------------------------------ rendering

fn render(s: &Settings, format: &str, value: impl Fn(&str, Option<&str>) -> Option<String>) -> String {
    let out = TOKEN.replace_all(format, |c: &regex::Captures| {
        let raw = c[1].trim();
        let key = normalise(raw);
        match value(&key, c.get(2).map(|m| m.as_str())) {
            Some(v) => {
                let v = clean_value(s, &v);
                match separator(raw) {
                    Some(sep) => v.split_whitespace().collect::<Vec<_>>().join(&sep.to_string()),
                    None => v,
                }
            }
            // Known but empty (no year, no IMDb id): nothing. Unknown: as typed.
            None if known(&key) => String::new(),
            None => c[0].to_string(),
        }
    });
    tidy(s, &out)
}

fn normalise(token: &str) -> String {
    let t = token.trim().to_lowercase();
    if t == "air-date" {
        return t;
    }
    t.replace(['.', '_', '-'], " ")
}

/// The separator a token asks for: "{Movie.Title}" → '.'.
fn separator(token: &str) -> Option<char> {
    if token.eq_ignore_ascii_case("air-date") {
        return None;
    }
    token.chars().find(|c| matches!(c, '.' | '_' | '-'))
}

fn known(key: &str) -> bool {
    MOVIE_TOKENS
        .iter()
        .chain(SERIES_TOKENS)
        .chain(EPISODE_TOKENS)
        .chain(ARTIST_TOKENS)
        .chain(ALBUM_TOKENS)
        .chain(TRACK_TOKENS)
        .chain(AUTHOR_TOKENS)
        .chain(BOOK_TOKENS)
        .any(|t| normalise(t) == key)
}

fn pad(n: i64, format: Option<&str>) -> String {
    let width = format.map(|f| f.chars().filter(|c| *c == '0').count()).unwrap_or(1);
    format!("{n:0width$}")
}

fn title_the(title: &str) -> String {
    for article in ["The ", "A ", "An "] {
        if let Some(rest) = title.strip_prefix(article) {
            return format!("{rest}, {}", article.trim());
        }
    }
    title.to_string()
}

fn clean_title(title: &str) -> String {
    let t: String = title.replace('&', "and").chars().filter(|c| c.is_alphanumeric() || c.is_whitespace()).collect();
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Colons as chosen, then characters Windows/SMB shares refuse.
fn clean_value(s: &Settings, v: &str) -> String {
    let v = match s.colon_replacement {
        ColonReplacement::Delete => v.replace(':', ""),
        ColonReplacement::Dash => v.replace(':', "-"),
        ColonReplacement::SpaceDash => v.replace(':', " -"),
        ColonReplacement::SpaceDashSpace => v.replace(':', " - "),
        // "Mission: Impossible" → "Mission - Impossible", "10:30" → "10-30".
        ColonReplacement::Smart => v.replace(": ", " - ").replace(':', "-"),
    };
    v.chars()
        .filter_map(|c| match c {
            '\\' | '/' => Some(if s.replace_illegal_characters { '+' } else { ' ' }),
            '?' => s.replace_illegal_characters.then_some('!'),
            '*' => s.replace_illegal_characters.then_some('-'),
            '<' | '>' | '|' | '"' => None,
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect()
}

/// Drop brackets a missing value left empty, double spaces and dangling separators.
fn tidy(s: &Settings, name: &str) -> String {
    let mut out = clean_value(s, name);
    loop {
        let next = EMPTY_BRACKETS.replace_all(&out, "").into_owned();
        if next == out {
            break;
        }
        out = next;
    }
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let out = out.replace(" - - ", " - ");
    // Trailing dots and spaces are invalid on Windows shares.
    out.trim_matches(|c: char| c.is_whitespace() || c == '.' || c == '-' || c == '_').trim().to_string()
}

// ------------------------------------------------------------------ checks and examples

/// What's wrong with the formats, if anything.
pub fn validate(s: &Settings) -> Vec<String> {
    let mut errors = Vec::new();
    let mut check = |label: &str, format: &str, allowed: &[&[&str]], needs: &[&[&str]]| {
        if format.trim().is_empty() {
            errors.push(format!("{label} is empty"));
            return;
        }
        if format.contains('/') || format.contains('\\') {
            errors.push(format!("{label} can't contain / or \\: it names one file or folder"));
        }
        let keys: Vec<String> = TOKEN.captures_iter(format).map(|c| normalise(&c[1])).collect();
        for (c, key) in TOKEN.captures_iter(format).zip(&keys) {
            if !allowed.iter().any(|set| set.iter().any(|t| &normalise(t) == key)) {
                errors.push(format!("{label}: unknown token {}", &c[0]));
            }
        }
        for group in needs {
            if !keys.iter().any(|k| group.iter().any(|t| &normalise(t) == k)) {
                errors.push(format!("{label} needs {}", group.iter().map(|t| format!("{{{t}}}")).collect::<Vec<_>>().join(" or ")));
            }
        }
    };
    const MOVIE_TITLE: &[&str] = &["Movie Title", "Movie CleanTitle", "Movie TitleThe"];
    const SERIES_TITLE: &[&str] = &["Series Title", "Series CleanTitle", "Series TitleThe"];
    let movie_folder: Vec<&str> = MOVIE_TOKENS.iter().copied().filter(|t| !t.starts_with("Quality")).collect();
    check("Movie folder format", &s.movie_folder_format, &[movie_folder.as_slice()], &[MOVIE_TITLE]);
    check("Movie file format", &s.movie_file_format, &[MOVIE_TOKENS], &[MOVIE_TITLE]);
    check("Series folder format", &s.series_folder_format, &[SERIES_TOKENS], &[SERIES_TITLE]);
    check("Season folder format", &s.season_folder_format, &[&["season"]], &[&["season"]]);
    check("Episode file format", &s.episode_file_format, &[SERIES_TOKENS, EPISODE_TOKENS], &[&["season"], &["episode"]]);
    check("Anime episode file format", &s.anime_episode_file_format, &[SERIES_TOKENS, EPISODE_TOKENS], &[&["season", "absolute"], &["episode", "absolute"]]);
    const ARTIST_NAME: &[&str] = &["Artist Name", "Artist CleanName", "Artist NameThe"];
    const ALBUM_TITLE: &[&str] = &["Album Title", "Album CleanTitle", "Album TitleThe"];
    check("Artist folder format", &s.artist_folder_format, &[ARTIST_TOKENS], &[ARTIST_NAME]);
    check("Album folder format", &s.album_folder_format, &[ARTIST_TOKENS, ALBUM_TOKENS], &[ALBUM_TITLE]);
    check("Track file format", &s.track_file_format, &[ARTIST_TOKENS, ALBUM_TOKENS, TRACK_TOKENS], &[&["track"]]);
    const AUTHOR_NAME: &[&str] = &["Author Name", "Author CleanName", "Author NameThe", "Author SortName"];
    const BOOK_TITLE: &[&str] = &["Book Title", "Book CleanTitle", "Book TitleThe"];
    check("Author folder format", &s.author_folder_format, &[AUTHOR_TOKENS], &[AUTHOR_NAME]);
    check("Book folder format", &s.book_folder_format, &[AUTHOR_TOKENS, BOOK_TOKENS], &[BOOK_TITLE]);
    check("Book file format", &s.book_file_format, &[AUTHOR_TOKENS, BOOK_TOKENS], &[BOOK_TITLE]);
    check("Multi-disc track file format", &s.multi_disc_track_file_format, &[ARTIST_TOKENS, ALBUM_TOKENS, TRACK_TOKENS], &[&["track"], &["medium"]]);
    errors
}

#[derive(Serialize)]
pub struct Examples {
    pub movie_folder: String,
    pub movie_file: String,
    pub series_folder: String,
    pub season_folder: String,
    pub single_episode: String,
    pub multi_episode: String,
    pub anime_episode: String,
    pub artist_folder: String,
    pub album_folder: String,
    pub track_file: String,
    pub multi_disc_track_file: String,
    pub author_folder: String,
    pub book_folder: String,
    pub book_file: String,
    pub errors: Vec<String>,
}

/// The formats applied to made-up titles with awkward characters, for the settings page.
pub fn examples(s: &Settings) -> Examples {
    let movie = Movie { title: "The Movie: Title", year: Some(2010), imdb_id: Some("tt0066921"), tmdb_id: Some(345691) };
    let series = Series { title: "The Series Title's!", year: Some(2010), imdb_id: Some("tt12345"), tvdb_id: Some(12345), tmdb_id: 54321 };
    let eps = [
        Episode { episode: 1, absolute: Some(1), title: "Episode Title (1)", air_date: Some("2013-10-30") },
        Episode { episode: 2, absolute: Some(2), title: "Episode Title (2)", air_date: Some("2013-10-30") },
        Episode { episode: 3, absolute: Some(3), title: "Episode Title (3)", air_date: Some("2013-10-30") },
    ];
    let q = "WEBDL-1080p";
    let artist = Artist { name: "The Artist Name", mbid: "f46bd570-5768-462e-b84c-c7c993bbf47e" };
    let album = Album {
        title: "Album: Title",
        year: Some(2017),
        album_type: "Album",
        mbid: "d5e8abd1-a4e8-3b58-8ad5-52d8bf4d2a4f",
        media: MediaInfo { codec: Some("FLAC".into()), bits: Some(24), sample_rate: Some(96000) },
    };
    let track = Track { disc: 2, number: 3, title: "Track Title (Live)" };
    let author = Author { name: "Isaac Asimov" };
    let book = Book {
        title: "The Book: Title",
        subtitle: "A Novel",
        series: Some("The Series"),
        position: Some("2"),
        year: Some(1951),
        narrator: Some("Scott Brick"),
    };
    Examples {
        author_folder: author_folder(s, &author),
        book_folder: book_folder(s, &author, &book),
        book_file: book_file(s, &author, &book, "EPUB") + ".epub",
        artist_folder: artist_folder(s, &artist),
        album_folder: album_folder(s, &artist, &album),
        track_file: track_file(s, &artist, &album, &track, 1, "FLAC") + ".flac",
        multi_disc_track_file: track_file(s, &artist, &album, &track, 2, "FLAC") + ".flac",
        movie_folder: movie_folder(s, &movie),
        movie_file: movie_file(s, &movie, "Bluray-1080p") + ".mkv",
        series_folder: series_folder(s, &series),
        season_folder: season_folder(s, 1),
        single_episode: episode_file(s, &series, 1, &eps[..1], q, false) + ".mkv",
        multi_episode: episode_file(s, &series, 1, &eps, q, false) + ".mkv",
        anime_episode: episode_file(s, &series, 1, &eps[..1], q, true) + ".mkv",
        errors: validate(s),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> Settings {
        Settings::default()
    }

    #[test]
    fn radarr_and_sonarr_defaults() {
        let e = examples(&settings());
        assert_eq!(e.movie_folder, "The Movie - Title (2010)");
        assert_eq!(e.movie_file, "The Movie - Title (2010) Bluray-1080p.mkv");
        assert_eq!(e.series_folder, "The Series Title's! (2010)");
        assert_eq!(e.season_folder, "Season 01");
        assert_eq!(e.single_episode, "The Series Title's! - S01E01 - Episode Title (1) WEBDL-1080p.mkv");
        assert_eq!(e.multi_episode, "The Series Title's! - S01E01-02-03 - Episode Title WEBDL-1080p.mkv");
        assert_eq!(e.anime_episode, "The Series Title's! - S01E01 - 001 - Episode Title (1) WEBDL-1080p.mkv");
        assert_eq!(e.artist_folder, "The Artist Name");
        assert_eq!(e.album_folder, "Album - Title (2017)");
        assert_eq!(e.track_file, "03 - Track Title (Live).flac");
        assert_eq!(e.multi_disc_track_file, "2-03 - Track Title (Live).flac");
        assert_eq!(e.author_folder, "Isaac Asimov");
        assert_eq!(e.book_folder, "The Book - Title (1951)");
        assert_eq!(e.book_file, "The Book - Title - Isaac Asimov.epub");
        let s = Settings {
            book_folder_format: "{Series Title} {Series Position:00} - {Book Title}".into(),
            author_folder_format: "{Author SortName}".into(),
            ..settings()
        };
        let ex = examples(&s);
        assert_eq!((ex.author_folder.as_str(), ex.book_folder.as_str()), ("Asimov, Isaac", "The Series 02 - The Book - Title"));
        let s = Settings {
            album_folder_format: "({Release Year}) {Artist Name} - {Album Title} [{MediaInfo AudioBitsPerSample}Bit-{MediaInfo AudioSampleRate}kHz]".into(),
            track_file_format: "{track:00}. {Track Title}".into(),
            ..settings()
        };
        let e = examples(&s);
        assert!(e.errors.is_empty(), "{:?}", e.errors);
        assert_eq!(e.album_folder, "(2017) The Artist Name - Album - Title [24Bit-96kHz]");
        assert_eq!(e.track_file, "03. Track Title (Live).flac");
        assert_eq!(khz(44100), "44.1");
        assert_eq!(khz(192000), "192");
        assert_eq!(khz(88200), "88.2");
        assert!(e.errors.is_empty(), "{:?}", e.errors);
    }

    #[test]
    fn colons_and_illegal_characters() {
        let mut s = settings();
        let m = Movie { title: "Mission: Impossible / Fallout?", year: Some(2018), imdb_id: None, tmdb_id: Some(1) };
        s.movie_file_format = "{Movie Title}".into();
        assert_eq!(movie_file(&s, &m, "x"), "Mission - Impossible + Fallout!");
        s.colon_replacement = ColonReplacement::Delete;
        s.replace_illegal_characters = false;
        assert_eq!(movie_file(&s, &m, "x"), "Mission Impossible Fallout");
        s.colon_replacement = ColonReplacement::Dash;
        assert_eq!(movie_file(&s, &m, "x"), "Mission- Impossible Fallout");
    }

    #[test]
    fn separators_padding_and_empty_values() {
        let s = Settings { movie_file_format: "{Movie.Title}.{Release.Year} [imdbid-{ImdbId}] ({TmdbId})".into(), ..settings() };
        let m = Movie { title: "The Matrix", year: Some(1999), imdb_id: None, tmdb_id: Some(603) };
        assert_eq!(movie_file(&s, &m, "x"), "The.Matrix.1999 [imdbid-] (603)");
        let s = Settings { movie_file_format: "{Movie TitleThe} ({Release Year}) [{ImdbId}]".into(), ..settings() };
        let m = Movie { title: "The Matrix", year: None, imdb_id: None, tmdb_id: Some(603) };
        assert_eq!(movie_file(&s, &m, "x"), "Matrix, The");
        let s = Settings { season_folder_format: "S{season:000}".into(), ..settings() };
        assert_eq!(season_folder(&s, 7), "S007");
        assert_eq!(season_folder(&s, 0), "Specials");
    }

    #[test]
    fn multi_episode_styles() {
        let x = Series { title: "Show", year: None, imdb_id: None, tvdb_id: None, tmdb_id: 1 };
        let eps = [
            Episode { episode: 1, absolute: None, title: "A", air_date: None },
            Episode { episode: 2, absolute: None, title: "B", air_date: None },
            Episode { episode: 3, absolute: None, title: "C", air_date: None },
        ];
        let name = |style| episode_file(&Settings { multi_episode_style: style, ..settings() }, &x, 1, &eps, "HDTV-720p", false);
        assert_eq!(name(MultiEpisodeStyle::Extend), "Show - S01E01-02-03 - A + B + C HDTV-720p");
        assert_eq!(name(MultiEpisodeStyle::Duplicate), "Show - S01E01.S01E02.S01E03 - A + B + C HDTV-720p");
        assert_eq!(name(MultiEpisodeStyle::Repeat), "Show - S01E01E02E03 - A + B + C HDTV-720p");
        assert_eq!(name(MultiEpisodeStyle::Scene), "Show - S01E01-E02-E03 - A + B + C HDTV-720p");
        assert_eq!(name(MultiEpisodeStyle::Range), "Show - S01E01-03 - A + B + C HDTV-720p");
        assert_eq!(name(MultiEpisodeStyle::PrefixedRange), "Show - S01E01-E03 - A + B + C HDTV-720p");
        let s = Settings { episode_file_format: "{Series Title} {season}x{episode:00}".into(), ..settings() };
        assert_eq!(episode_file(&s, &x, 1, &eps[..2], "q", false), "Show 1x01-02");
    }

    #[test]
    fn validation() {
        let s =
            Settings { movie_file_format: "{Release Year} {Movie Titel}".into(), episode_file_format: "{Series Title} - {Episode Title}".into(), ..settings() };
        let e = validate(&s);
        assert!(e.iter().any(|x| x.contains("unknown token {Movie Titel}")), "{e:?}");
        assert!(e.iter().any(|x| x.starts_with("Movie file format needs")), "{e:?}");
        assert!(e.iter().any(|x| x == "Episode file format needs {season}"), "{e:?}");
        assert!(validate(&Settings { season_folder_format: "Season {season:00}/x".into(), ..settings() }).iter().any(|x| x.contains("can't contain /")));
    }
}
