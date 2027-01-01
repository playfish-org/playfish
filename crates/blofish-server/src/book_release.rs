// crates/blofish-server/src/book_release.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Parses book and audiobook release names to match a book and read its format.

//! Book and audiobook release names: "Adrian Tchaikovsky - Children of Time (2015) [EPUB]",
//! "Children of Time by Adrian Tchaikovsky [Audiobook] [M4B]", "Tchaikovsky, Adrian - Children of
//! Time (Narrated by Mel Hudson)". Reads the format, and whether a name is for this book of this
//! author (not another book of theirs, not a collection).

use crate::music_release::words;
use crate::quality::{self, Quality};
use once_cell::sync::Lazy;
use regex::Regex;

static EPUB: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\bepub\b").unwrap());
static AZW: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\bazw3?\b|\bkindle\b|\bkf8\b").unwrap());
static MOBI: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\bmobi\b").unwrap());
static PDF: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\bpdf\b").unwrap());
static M4B: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\b(m4b|m4a|aac)\b").unwrap());
static FLAC: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\bflac\b").unwrap());
static MP3: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\bmp3\b|\b\d{2,3}\s?k(bps)?\b").unwrap());
static COLLECTION: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\b(collection|omnibus|box\s?set|complete\s+(series|works|collection)|books?\s+\d+\s*-\s*\d+|\d+\s+books|series\s+\d+-\d+)\b").unwrap()
});
static YEAR: Lazy<Regex> = Lazy::new(|| Regex::new(r"^(19|20)\d{2}$").unwrap());

/// Words that may follow a title without making it another book.
const FOLLOWERS: &[&str] = &[
    "unabridged",
    "abridged",
    "audiobook",
    "audio",
    "book",
    "ebook",
    "retail",
    "epub",
    "mobi",
    "azw3",
    "azw",
    "pdf",
    "m4b",
    "m4a",
    "mp3",
    "aac",
    "flac",
    "kbps",
    "narrated",
    "read",
    "by",
    "edition",
    "illustrated",
    "annotated",
    "anniversary",
    "special",
    "deluxe",
    "revised",
    "expanded",
    "novel",
    "series",
    "vol",
    "volume",
    "part",
    "english",
    "en",
    "eng",
    "kindle",
    "true",
    "dramatized",
    "dramatised",
    "full",
    "cast",
    "bbc",
    "radio",
];

/// The format a release names, for ebooks or audiobooks.
pub fn detect_quality(title: &str, audiobook: bool) -> Quality {
    let id = if audiobook {
        if M4B.is_match(title) {
            "audiobook-m4b"
        } else if FLAC.is_match(title) {
            "audiobook-flac"
        } else if MP3.is_match(title) {
            "audiobook-mp3"
        } else {
            "audiobook-unknown"
        }
    } else if EPUB.is_match(title) {
        "epub"
    } else if AZW.is_match(title) {
        "azw3"
    } else if MOBI.is_match(title) {
        "mobi"
    } else if PDF.is_match(title) {
        "pdf"
    } else {
        "ebook-unknown"
    };
    quality::by_id(id)
}

/// Where `want` occurs in `have` as consecutive words (joined words may be split: "AC/DC").
fn find(have: &[String], want: &[String]) -> Option<(usize, usize)> {
    let target = want.concat();
    if target.is_empty() {
        return None;
    }
    for start in 0..have.len() {
        let mut acc = String::new();
        for (i, w) in have[start..].iter().enumerate() {
            acc.push_str(w);
            if acc == target {
                return Some((start, start + i + 1));
            }
            if !target.starts_with(&acc) {
                break;
            }
        }
    }
    None
}

static EBOOK_WORDS: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\b(epub|azw3?|mobi|pdf|ebook|e-book|kindle|kf8)\b").unwrap());
static AUDIO_WORDS: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\b(audiobook|audio\s?book|unabridged|abridged|narrated|m4b|m4a|mp3|aac|flac|\d{2,3}\s?kbps)\b").unwrap());

/// Why a release isn't the right kind (an ebook when an audiobook is wanted, or the other way
/// round): by the format it names, then by size.
pub fn wrong_kind(release: &str, size: i64, audiobook: bool) -> Option<String> {
    const MB: i64 = 1024 * 1024;
    let (ebook, audio) = (EBOOK_WORDS.is_match(release), AUDIO_WORDS.is_match(release));
    if audiobook {
        if ebook && !audio {
            return Some("an ebook, not an audiobook".into());
        }
        if size > 0 && size < 20 * MB {
            return Some("too small for an audiobook".into());
        }
    } else {
        if audio && !ebook {
            return Some("an audiobook, not an ebook".into());
        }
        if size > 200 * MB {
            return Some("too big for an ebook".into());
        }
    }
    None
}

/// Words that mark a release in another language than English.
static FOREIGN: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\b(narrato|letto\s+da|italiano|ita|german|deutsch|h[öo]rbuch|gelesen|ungek[üu]rzt|spanish|espa[ñn]ol|castellano|narrado|french|fran[çc]ais|lu\s+par|livre\s+audio|dutch|nederlands|luisterboek|polish|polski|russian|swedish|svenska|ljudbok|norsk|dansk|portugu[êe]s|japanese|chinese)\b").unwrap()
});

/// Why a release is in another language than the book (only English books are checked).
pub fn wrong_language(release: &str, language: Option<&str>) -> Option<String> {
    let english = language.is_none_or(|l| l.eq_ignore_ascii_case("english"));
    FOREIGN.find(release).filter(|_| english).map(|m| format!("in another language (\"{}\")", m.as_str()))
}

/// Why `release` isn't this book, or None when it is. Narrators' names may follow the title.
pub fn mismatch(release: &str, author: &str, title: &str, narrators: &[String]) -> Option<String> {
    let r = words(release);
    let a = words(author);
    let n: Vec<String> = narrators.iter().flat_map(|x| words(x)).collect();
    // "Isaac Asimov" or "Asimov, Isaac"
    let mut reversed = a.clone();
    reversed.rotate_left(a.len().saturating_sub(1).min(a.len()));
    if find(&r, &a).is_none() && find(&r, &reversed).is_none() && a.last().is_none_or(|last| !r.contains(last)) {
        return Some(format!("not by {author}"));
    }
    // The title, or its main part ("Power Moves: Lessons from Davos" → "Power Moves").
    let main = title.split([':', '(']).next().unwrap_or(title);
    let Some((_, end)) = find(&r, &words(title)).or_else(|| find(&r, &words(main))) else {
        return Some(format!("not {title}"));
    };
    // What comes right after the title: nothing, the author, a year, a number or a tag word.
    if let Some(next) = r.get(end)
        && !(FOLLOWERS.contains(&next.as_str()) || YEAR.is_match(next) || next.chars().all(|c| c.is_ascii_digit()) || a.contains(next) || n.contains(next))
    {
        return Some(format!("not {title} (\"{next}\" follows the title)"));
    }
    if COLLECTION.is_match(release) && !COLLECTION.is_match(title) {
        return Some("looks like a collection of several books".into());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        let q = |t: &str, a: bool| detect_quality(t, a).id;
        assert_eq!(q("Adrian Tchaikovsky - Children of Time (2015) [EPUB]", false), "epub");
        assert_eq!(q("Children of Time (retail) azw3", false), "azw3");
        assert_eq!(q("Children of Time PDF", false), "pdf");
        assert_eq!(q("Children of Time by Adrian Tchaikovsky [Audiobook] [M4B]", true), "audiobook-m4b");
        assert_eq!(q("Children of Time - Adrian Tchaikovsky 64kbps", true), "audiobook-mp3");
        assert_eq!(q("Children of Time Audiobook", true), "audiobook-unknown");
    }

    #[test]
    fn kinds() {
        const MB: i64 = 1024 * 1024;
        assert!(wrong_kind("Project Hail Mary by Andy Weir EPUB", 9 * MB, true).is_some());
        assert!(wrong_kind("Andy Weir - Project Hail Mary", 890 * MB, true).is_none());
        assert!(wrong_kind("Andy Weir - Project Hail Mary", 890 * MB, false).is_some());
        assert!(wrong_kind("Project Hail Mary by Andy Weir EPUB", 9 * MB, false).is_none());
        assert!(wrong_kind("Project Hail Mary - Andy Weir - 2021 (Sci-Fi) [Audiobook] (miok)", 447 * MB, false).is_some());
        assert!(wrong_kind("Andy Weir - Project Hail Mary", 3 * MB, false).is_none());
    }

    #[test]
    fn matching() {
        let ok = |r: &str, a: &str, t: &str| assert_eq!(mismatch(r, a, t, &["Ray Porter".into()]), None, "{r}");
        let no = |r: &str, a: &str, t: &str| assert!(mismatch(r, a, t, &[]).is_some(), "{r} should not match {a} - {t}");
        ok("Andy Weir Project Hail Mary Ray Porter 2021 128kbps", "Andy Weir", "Project Hail Mary");
        assert!(wrong_language("Andy Weir Project Hail Mary 2024 Narrato da William Angiuli", Some("english")).is_some());
        assert!(wrong_language("Andy Weir - Project Hail Mary [M4B]", None).is_none());
        assert!(wrong_language("Andy Weir - Der Astronaut (Hörbuch)", Some("german")).is_none());
        ok("Adrian Tchaikovsky - Children of Time (2015) [EPUB]", "Adrian Tchaikovsky", "Children of Time");
        ok("Children of Time by Adrian Tchaikovsky [Audiobook] [M4B]", "Adrian Tchaikovsky", "Children of Time");
        ok("Tchaikovsky, Adrian - Children of Time (Narrated by Mel Hudson)", "Adrian Tchaikovsky", "Children of Time");
        ok("Adam Grant - Power Moves: Lessons from Davos (Unabridged)", "Adam Grant", "Power Moves: Lessons from Davos");
        ok("Adam Grant - Power Moves [M4B]", "Adam Grant", "Power Moves: Lessons from Davos");
        ok("Isaac Asimov - Foundation 1 - Foundation (Unabridged) mp3", "Isaac Asimov", "Foundation");
        no("Isaac Asimov - Foundation and Empire (1952) EPUB", "Isaac Asimov", "Foundation");
        no("Adrian Tchaikovsky - Children of Ruin (2019) [EPUB]", "Adrian Tchaikovsky", "Children of Time");
        no("Peter F. Hamilton - Children of Time", "Adrian Tchaikovsky", "Children of Time");
        no("Isaac Asimov - Foundation Series Books 1-7 Collection", "Isaac Asimov", "Foundation");
    }
}
