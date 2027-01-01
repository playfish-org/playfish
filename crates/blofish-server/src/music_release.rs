// crates/blofish-server/src/music_release.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Parses music release names to read audio quality and match an album.

//! Music release names: "Radiohead - OK Computer (1997) [FLAC 24-96]",
//! "Radiohead-OK_Computer-CD-FLAC-1997-GRP", "Radiohead - Kid A [MP3 320]". Reads the audio
//! quality and whether a name is for one album of an artist (not another album, not a
//! discography).

use crate::quality::{self, Quality};
use once_cell::sync::Lazy;
use regex::Regex;

static HIRES: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\b24[ ._-]?bits?\b|\b24[ ._/-]?(44|48|88|96|176|192)(\.\d)?(k|khz)?\b|\bhi[ ._-]?res\b").unwrap());
static FLAC: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\b(flac|lossless)\b").unwrap());
static ALAC: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\balac\b").unwrap());
static WAV: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\bwav\b").unwrap());
static MP3_320: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\b320\s*(k|kbps|kbit|kb/s)?\b").unwrap());
static MP3_V0: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\bv0\b|\bvbr[ ._-]?v?0\b|\bv0[ ._-]?vbr\b").unwrap());
static MP3_V2: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\bv2\b|\bvbr[ ._-]?v?2\b").unwrap());
static MP3_256: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\b256\s*(k|kbps|kbit|kb/s)?\b").unwrap());
static MP3_192: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\b192\s*(k|kbps|kbit|kb/s)?\b").unwrap());
static MP3_128: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\b(128|160)\s*(k|kbps|kbit|kb/s)?\b").unwrap());
static AAC: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\b(aac|m4a)\b").unwrap());
static OGG: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\b(ogg|opus|vorbis)\b").unwrap());
static MP3: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\bmp3\b").unwrap());
/// Scene music releases ("Artist-Album-WEB-2020-GRP") say FLAC when they're lossless, so a scene
/// source tag on its own means MP3.
static SCENE_SOURCE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)[-(\[]\s*(web|cd|cdr|cdm|cds|cdep|vinyl|vls|lp|ep|dab|sat|fm|tape)\s*[-)\]]").unwrap());
static DISCOGRAPHY: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\b(discography|discografia|discographie|complete[ ._-]albums|all[ ._-]albums|\d+[ ._-]albums)\b").unwrap());
static YEAR_RANGE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\b(19[5-9]\d|20[0-4]\d)\s*[-–]\s*(19[5-9]\d|20[0-4]\d)\b").unwrap());
static LEADING_GROUP: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\s*\[[^\]]*\]\s*").unwrap());
static YEAR: Lazy<Regex> = Lazy::new(|| Regex::new(r"^(19\d{2}|20\d{2})$").unwrap());
static ORDINAL: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\d+(st|nd|rd|th)?$").unwrap());
/// "320kbps", "24bit", "96khz": a quality tag, glued together.
static TAG_WORD: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\d+(kbps|kbit|k|bit|bits|khz|hz)$").unwrap());

/// Words a release adds after the album title that don't make it another album.
const EDITION_WORDS: &[&str] = &[
    "deluxe",
    "edition",
    "expanded",
    "remaster",
    "remastered",
    "remasters",
    "anniversary",
    "special",
    "collector",
    "collectors",
    "bonus",
    "track",
    "tracks",
    "version",
    "versions",
    "reissue",
    "explicit",
    "clean",
    "limited",
    "super",
    "legacy",
    "ultimate",
    "definitive",
    "digital",
    "japan",
    "japanese",
    "import",
    "uk",
    "us",
    "usa",
    "eu",
    "mono",
    "stereo",
    "original",
    "disc",
    "discs",
    "cd",
    "cds",
    "lp",
    "vinyl",
    "rip",
    "web",
    "hd",
    "hq",
    "bit",
    "bits",
    "khz",
    "kbps",
    "album",
    "full",
    "repack",
    "proper",
    "rerip",
    "retail",
    "advance",
    "promo",
    "ep",
    "single",
    "box",
    "set",
    "boxset",
    "mfsl",
    "sacd",
    "dsd",
    "hdtracks",
    "qobuz",
    "tidal",
    "bandcamp",
    "itunes",
    "amazon",
    "deezer",
    "spotify",
    "release",
    "pbthal",
];

/// Words that end the album part of a name: quality and source tags.
const STOP_WORDS: &[&str] = &[
    "flac", "mp3", "aac", "m4a", "alac", "ogg", "opus", "wav", "lossless", "320", "256", "192", "128", "v0", "v2", "vbr", "cbr", "24bit", "16bit", "kbps",
    "web", "cd", "cdr", "vinyl", "lp", "hi", "res", "hires", "vorbis", "wma", "ape", "dsd", "sacd",
];

pub fn detect_quality(title: &str) -> Quality {
    let t = title.replace('_', " ");
    let id = if (FLAC.is_match(&t) || !(MP3.is_match(&t) || AAC.is_match(&t))) && HIRES.is_match(&t) && !ALAC.is_match(&t) {
        "flac-24"
    } else if FLAC.is_match(&t) {
        "flac"
    } else if ALAC.is_match(&t) {
        "alac"
    } else if WAV.is_match(&t) {
        "wav"
    } else if MP3_320.is_match(&t) {
        "mp3-320"
    } else if MP3_V0.is_match(&t) {
        "mp3-vbr-v0"
    } else if MP3_256.is_match(&t) && !AAC.is_match(&t) {
        "mp3-256"
    } else if AAC.is_match(&t) {
        "aac"
    } else if OGG.is_match(&t) {
        "ogg"
    } else if MP3_V2.is_match(&t) {
        "mp3-vbr-v2"
    } else if MP3_192.is_match(&t) {
        "mp3-192"
    } else if MP3_128.is_match(&t) {
        "mp3-128"
    } else if MP3.is_match(&t) || SCENE_SOURCE.is_match(title) {
        "mp3"
    } else {
        "audio-unknown"
    };
    quality::by_id(id)
}

pub use libfish_scan::music::words;

/// How many of `have`'s first words spell `want` (words may be split or joined differently:
/// "AC/DC" against "ACDC").
fn prefix_len(have: &[String], want: &[String]) -> Option<usize> {
    let target: String = want.concat();
    if target.is_empty() {
        return None;
    }
    let mut acc = String::new();
    for (i, w) in have.iter().enumerate() {
        acc.push_str(w);
        if acc == target {
            return Some(i + 1);
        }
        if !target.starts_with(&acc) {
            return None;
        }
    }
    None
}

/// Why `title` isn't a release of this artist's album, or None when it is. Names are read as
/// "Artist - Album", "Artist - Year - Album", "Year - Artist - Album" or "Album - Artist".
pub fn mismatch(title: &str, artist: &str, album: &str) -> Option<String> {
    let name = LEADING_GROUP.replace(title, "");
    let mut r = words(&name);
    let a = words(artist);
    let b = words(album);
    if b.is_empty() {
        return Some("album title has no letters to match".into());
    }
    // "1997 - Radiohead - OK Computer"
    if r.first().is_some_and(|w| YEAR.is_match(w)) && prefix_len(&r, &a).is_none() {
        r.remove(0);
    }
    let rest = match follows(&r, &a, &b) {
        Ok(i) => &r[i..],
        // "OK Computer - Radiohead"
        Err(why) => match follows(&r, &b, &a) {
            Ok(i) => &r[i..],
            Err(_) => return Some(why.replace("{artist}", artist).replace("{album}", album)),
        },
    };
    // Whatever follows, up to the year or the quality tags, must be edition words: "Kid A
    // Mnesia" is not "Kid A".
    if let Some(w) = extra_word(rest) {
        return Some(format!("not the album {album} (\"{w}\" follows the title)"));
    }
    let album_has_digits = album.chars().any(|c| c.is_ascii_digit());
    if DISCOGRAPHY.is_match(&name) && !DISCOGRAPHY.is_match(album) || (!album_has_digits && YEAR_RANGE.is_match(&name)) {
        return Some("looks like a discography or collection".into());
    }
    None
}

/// The first word after a title that makes it another title (not a year, a quality tag or an
/// edition word), if any.
fn extra_word(rest: &[String]) -> Option<&String> {
    for w in rest {
        if YEAR.is_match(w) || STOP_WORDS.contains(&w.as_str()) || TAG_WORD.is_match(w) {
            return None;
        }
        if !(EDITION_WORDS.contains(&w.as_str()) || ORDINAL.is_match(w)) {
            return Some(w);
        }
    }
    None
}

/// Whether a folder name or album tag names this album: "OK Computer", "OK Computer (1997)",
/// "1997 - OK Computer [FLAC]", "OK Computer (Collector's Edition)", "Radiohead - OK Computer".
pub fn album_matches(name: &str, title: &str, artist: &str) -> bool {
    let mut r = words(&LEADING_GROUP.replace(name, ""));
    let b = words(title);
    if b.is_empty() {
        return false;
    }
    if r.first().is_some_and(|w| YEAR.is_match(w)) && prefix_len(&r, &b).is_none() {
        r.remove(0);
    }
    // "Album …", else "Artist - Album …" (which also covers a self-titled "Aerosmith - Aerosmith").
    prefix_len(&r, &b).is_some_and(|j| extra_word(&r[j..]).is_none()) || mismatch(name, artist, title).is_none()
}

/// Where the words after `first` then `second` (with an optional year between) end.
fn follows(r: &[String], first: &[String], second: &[String]) -> Result<usize, &'static str> {
    let i = prefix_len(r, first).ok_or("not by {artist}")?;
    if let Some(j) = prefix_len(&r[i..], second) {
        return Ok(i + j);
    }
    if r.get(i).is_some_and(|w| YEAR.is_match(w))
        && let Some(j) = prefix_len(&r[i + 1..], second)
    {
        return Ok(i + 1 + j);
    }
    Err("not the album {album}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qualities() {
        let q = |t: &str| detect_quality(t).id;
        assert_eq!(q("Radiohead - OK Computer (1997) [FLAC]"), "flac");
        assert_eq!(q("Radiohead - OK Computer (1997) [FLAC 24-96]"), "flac-24");
        assert_eq!(q("Radiohead - In Rainbows 2007 24bit Lossless"), "flac-24");
        assert_eq!(q("Radiohead - Kid A [MP3 320]"), "mp3-320");
        assert_eq!(q("Radiohead - Kid A (2000) Mp3 320kbps"), "mp3-320");
        assert_eq!(q("Radiohead - Kid A [V0]"), "mp3-vbr-v0");
        assert_eq!(q("Radiohead - Kid A (MP3 VBR V2)"), "mp3-vbr-v2");
        assert_eq!(q("Radiohead - Kid A [AAC 256]"), "aac");
        assert_eq!(q("Radiohead - Kid A [M4A]"), "aac");
        assert_eq!(q("Radiohead - Kid A [ALAC 24-96]"), "alac");
        assert_eq!(q("Radiohead - Kid A [MP3]"), "mp3");
        assert_eq!(q("Radiohead-Kid_A-CD-FLAC-2000-GRP"), "flac");
        assert_eq!(q("Radiohead-Kid_A-WEB-2000-GRP"), "mp3");
        assert_eq!(q("Radiohead - Kid A"), "audio-unknown");
        assert_eq!(q("Radiohead - Kid A [Opus]"), "ogg");
    }

    #[test]
    fn album_names() {
        let m = |n: &str, t: &str| album_matches(n, t, "Radiohead");
        assert!(m("OK Computer", "OK Computer"));
        assert!(m("OK Computer (1997)", "OK Computer"));
        assert!(m("1997 - OK Computer [FLAC]", "OK Computer"));
        assert!(m("OK Computer (Collector's Edition)", "OK Computer"));
        assert!(m("Radiohead - OK Computer (1997) [FLAC]", "OK Computer"));
        assert!(m("Exit Music (For a Film)", "Exit Music (for a Film)"));
        assert!(!m("Kid A Mnesia (2021)", "Kid A"));
        assert!(!m("Amnesiac", "Kid A"));
        assert!(!m("OK Computer OKNOTOK 1997 2017", "OK Computer"));
        let a = |n: &str, t: &str, ar: &str| album_matches(n, t, ar);
        assert!(a("(1974) Aerosmith - Get Your Wings [24Bit-96kHz]", "Get Your Wings", "Aerosmith"));
        assert!(a("(1973) ABBA - Ring Ring (Deluxe Edition) [16Bit-44.1kHz]", "Ring Ring", "ABBA"));
        assert!(a(" (1967) Al Green - Back Up Train [FLAC 16 bit-44100Hz]", "Back Up Train", "Al Green"));
        assert!(a("(1975) Aerosmith - Toys In The Attic [24Bit-96kHz]", "Toys in the Attic", "Aerosmith"));
        assert!(!a("(1973) Aerosmith - Aerosmith [24Bit-96kHz]", "Get Your Wings", "Aerosmith"));
        assert!(a("(1973) Aerosmith - Aerosmith [24Bit-96kHz]", "Aerosmith", "Aerosmith"));
        assert!(a("(1976) ABBA - Arrival [16Bit-44.1kHz]", "Arrival", "ABBA"));
        assert!(a("(1979) ABBA - Voulez-Vous [16Bit-44.1kHz]", "Voulez‐vous", "ABBA"));
        assert!(a("(1981) ABBA - The Visitors (Deluxe Edition) [16Bit-44.1kHz]", "The Visitors", "ABBA"));
        assert!(a("(1975) ABBA - Abba [16Bit-44.1kHz]", "ABBA", "ABBA"));
    }

    #[test]
    fn matching() {
        let ok = |t: &str, ar: &str, al: &str| assert_eq!(mismatch(t, ar, al), None, "{t}");
        let no = |t: &str, ar: &str, al: &str| assert!(mismatch(t, ar, al).is_some(), "{t} should not match {ar} - {al}");
        ok("Radiohead - OK Computer (1997) [FLAC]", "Radiohead", "OK Computer");
        ok("Radiohead-OK_Computer-CD-FLAC-1997-GRP", "Radiohead", "OK Computer");
        ok("Radiohead - OK Computer (Collector's Edition) [FLAC]", "Radiohead", "OK Computer");
        ok("Radiohead - OK Computer 20th Anniversary Remastered 2017 FLAC", "Radiohead", "OK Computer");
        ok("[TFM] Radiohead - Kid A (2000) [MP3 320]", "Radiohead", "Kid A");
        ok("AC DC - Back in Black (1980) FLAC", "AC/DC", "Back in Black");
        ok("ACDC - Back In Black [FLAC]", "AC/DC", "Back in Black");
        ok("Björk - Homogenic (1997) [FLAC]", "Björk", "Homogenic");
        ok("Bjork - Homogenic (1997) [FLAC]", "Björk", "Homogenic");
        ok("Simon & Garfunkel - Bookends [FLAC]", "Simon & Garfunkel", "Bookends");
        ok("Simon and Garfunkel - Bookends [FLAC]", "Simon & Garfunkel", "Bookends");
        ok("The Beatles - 1969 - Abbey Road [FLAC]", "The Beatles", "Abbey Road");
        ok("Beatles - Abbey Road", "The Beatles", "Abbey Road");
        no("Radiohead - Kid A Mnesia (2021) [FLAC]", "Radiohead", "Kid A");
        no("Radiohead - Amnesiac [FLAC]", "Radiohead", "Kid A");
        no("Radiohead - Discography (1993-2016) [FLAC]", "Radiohead", "Pablo Honey");
        no("Radiohead - Pablo Honey + The Bends + OK Computer 1993-1997", "Radiohead", "Pablo Honey");
        no("Thom Yorke - Anima [FLAC]", "Radiohead", "Anima");
        no("Radioheads - OK Computer", "Radiohead", "OK Computer");
        ok("Blink-182 - Enema of the State (1999) [FLAC]", "blink‐182", "Enema of the State");
        ok("2Pac - All Eyez On Me [FLAC]", "2Pac", "All Eyez on Me");
        ok("Radiohead - 1997 - OK Computer 320Kbps [RockersBR]", "Radiohead", "OK Computer");
        ok("Radiohead - 1997 - OK Computer [Vorbis q5]-VoE", "Radiohead", "OK Computer");
        ok("1997 - Radiohead - OK Computer", "Radiohead", "OK Computer");
        ok("OK Computer - Radiohead", "Radiohead", "OK Computer");
        ok("Radiohead: OK Computer", "Radiohead", "OK Computer");
        no("BBC Radio International - Radiohead - OK Computer", "Radiohead", "OK Computer");
        no("Radiohead - OK Computer (Instrumentals) (1997) [FLAC 16-44]", "Radiohead", "OK Computer");
        no("Radiohead - OK Computer OKNOTOK 1997 2017 (2017) [FLAC 24-96]", "Radiohead", "OK Computer");
    }
}
