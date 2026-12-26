// apps/playfish-server/src/subtitles.rs
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Finds subtitle files beside videos and converts them to WebVTT.

//! Subtitles beside a video: "Movie (2008).srt", "Movie.en.forced.srt", or anything in a Subs
//! folder next to it ("Subs/2_English.srt", "Subs/<episode>/3_English.srt"), as releases come.
//! They're shown as text over the video, converted to WebVTT by ffmpeg.

use anyhow::{Context, bail};
use serde::Serialize;
use std::path::{Path, PathBuf};

const TEXT_EXTS: &[&str] = &["srt", "ass", "ssa", "vtt"];

/// A subtitle file found beside a video.
#[derive(Debug, Clone, Serialize)]
pub struct Sidecar {
    #[serde(skip)]
    pub path: PathBuf,
    pub file: String,
    pub language: Option<String>,
    pub forced: bool,
    /// For the hard of hearing.
    pub sdh: bool,
}

/// The subtitle files that go with `video`, sorted by name.
pub fn sidecars(video: &Path) -> Vec<Sidecar> {
    let Some(dir) = video.parent() else { return vec![] };
    let stem = video.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
    let is_text = |p: &Path| p.extension().and_then(|e| e.to_str()).is_some_and(|e| TEXT_EXTS.contains(&e.to_ascii_lowercase().as_str()));
    let files =
        |d: &Path| -> Vec<PathBuf> { std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_file() && is_text(p)).collect() };
    let mut found: Vec<PathBuf> =
        files(dir).into_iter().filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase().starts_with(&stem))).collect();
    // A Subs folder: its files when it's the video's own folder; for a season folder full of
    // episodes, only the folder named after this episode.
    let sub_dirs = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir() && p.file_name().is_some_and(|n| matches!(n.to_string_lossy().to_lowercase().as_str(), "subs" | "subtitles")));
    for subs in sub_dirs {
        let own = subs.join(video.file_stem().unwrap_or_default());
        if own.is_dir() {
            found.extend(files(&own));
        } else if videos_in(dir) <= 1 {
            found.extend(files(&subs));
        }
    }
    found.sort();
    found.dedup();
    found.sort_by_key(|p| p.file_name().map(|n| n.to_os_string()));
    found
        .into_iter()
        .map(|path| {
            let file = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let words = words_after(&file, &stem);
            Sidecar {
                language: words.iter().find_map(|w| language_code(w)),
                forced: words.iter().any(|w| w == "forced" || w == "foreign"),
                sdh: words.iter().any(|w| w == "sdh" || w == "hi" || w == "cc"),
                file,
                path,
            }
        })
        .collect()
}

fn videos_in(dir: &Path) -> usize {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            e.path()
                .extension()
                .and_then(|x| x.to_str())
                .is_some_and(|x| matches!(x.to_ascii_lowercase().as_str(), "mkv" | "mp4" | "m4v" | "avi" | "mov" | "ts" | "webm"))
        })
        .count()
}

/// The words of a subtitle file's name after the video's name: "Movie.en.forced.srt" → [en, forced];
/// "2_English.srt" → [2, english].
fn words_after(file: &str, stem: &str) -> Vec<String> {
    let lower = file.to_lowercase();
    let rest = lower.strip_prefix(stem).unwrap_or(&lower);
    let rest = rest.rsplit_once('.').map_or(rest, |(a, _)| a);
    rest.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect()
}

/// ISO 639-2 code for a language as file names and tags spell it ("en", "eng", "English").
pub fn language_code(word: &str) -> Option<String> {
    let w = word.to_lowercase();
    LANGUAGES
        .iter()
        .find(|(code2, code3, alt, name)| w == *code2 || w == *code3 || (!alt.is_empty() && w == *alt) || w == name.to_lowercase())
        .map(|(_, c3, _, _)| c3.to_string())
}

/// A language's English name from its ISO 639-1/639-2 code (bibliographic or terminology).
pub fn language_name(code: &str) -> Option<&'static str> {
    let c = code.to_lowercase();
    LANGUAGES.iter().find(|(c2, c3, alt, _)| c == *c2 || c == *c3 || (!alt.is_empty() && c == *alt)).map(|(_, _, _, name)| *name)
}

/// (639-1, 639-2/B, 639-2/T when different, English name)
const LANGUAGES: &[(&str, &str, &str, &str)] = &[
    ("en", "eng", "", "English"),
    ("es", "spa", "", "Spanish"),
    ("fr", "fre", "fra", "French"),
    ("de", "ger", "deu", "German"),
    ("it", "ita", "", "Italian"),
    ("pt", "por", "", "Portuguese"),
    ("nl", "dut", "nld", "Dutch"),
    ("sv", "swe", "", "Swedish"),
    ("no", "nor", "nob", "Norwegian"),
    ("da", "dan", "", "Danish"),
    ("fi", "fin", "", "Finnish"),
    ("is", "ice", "isl", "Icelandic"),
    ("pl", "pol", "", "Polish"),
    ("cs", "cze", "ces", "Czech"),
    ("sk", "slo", "slk", "Slovak"),
    ("hu", "hun", "", "Hungarian"),
    ("ro", "rum", "ron", "Romanian"),
    ("bg", "bul", "", "Bulgarian"),
    ("hr", "hrv", "", "Croatian"),
    ("sr", "srp", "", "Serbian"),
    ("sl", "slv", "", "Slovenian"),
    ("el", "gre", "ell", "Greek"),
    ("tr", "tur", "", "Turkish"),
    ("ru", "rus", "", "Russian"),
    ("uk", "ukr", "", "Ukrainian"),
    ("et", "est", "", "Estonian"),
    ("lv", "lav", "", "Latvian"),
    ("lt", "lit", "", "Lithuanian"),
    ("ar", "ara", "", "Arabic"),
    ("he", "heb", "", "Hebrew"),
    ("fa", "per", "fas", "Persian"),
    ("hi", "hin", "", "Hindi"),
    ("th", "tha", "", "Thai"),
    ("vi", "vie", "", "Vietnamese"),
    ("id", "ind", "", "Indonesian"),
    ("ms", "may", "msa", "Malay"),
    ("zh", "chi", "zho", "Chinese"),
    ("ja", "jpn", "", "Japanese"),
    ("ko", "kor", "", "Korean"),
    ("ca", "cat", "", "Catalan"),
    ("eu", "baq", "eus", "Basque"),
    ("gl", "glg", "", "Galician"),
    ("cy", "wel", "cym", "Welsh"),
    ("ga", "gle", "", "Irish"),
    ("la", "lat", "", "Latin"),
];

/// A subtitle file (or a text track inside a video) as WebVTT.
pub async fn to_vtt(input: &Path, stream: Option<u32>) -> anyhow::Result<String> {
    let mut cmd = tokio::process::Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-i"]).arg(input);
    if let Some(i) = stream {
        cmd.args(["-map", &format!("0:{i}")]);
    }
    let out = cmd.args(["-f", "webvtt", "-"]).kill_on_drop(true).output().await.context("can't run ffmpeg")?;
    if !out.status.success() {
        bail!("ffmpeg: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages() {
        assert_eq!(language_code("en").as_deref(), Some("eng"));
        assert_eq!(language_code("English").as_deref(), Some("eng"));
        assert_eq!(language_code("fra").as_deref(), Some("fre"));
        assert_eq!(language_code("2"), None);
        assert_eq!(language_name("ger"), Some("German"));
        assert_eq!(language_name("deu"), Some("German"));
        assert_eq!(language_name("xx"), None);
    }

    #[test]
    fn names() {
        assert_eq!(words_after("Movie (2008).en.forced.srt", "movie (2008)"), vec!["en", "forced"]);
        assert_eq!(words_after("2_English.srt", "movie"), vec!["2", "english"]);
    }

    #[test]
    fn finds_sidecars() {
        let d = std::env::temp_dir().join(format!("pf-subs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("Movie/Subs")).unwrap();
        for f in ["Movie/Movie.mkv", "Movie/Movie.en.srt", "Movie/Movie.eng.forced.srt", "Movie/Other.srt", "Movie/Subs/3_Swedish.srt", "Movie/Movie.nfo"] {
            std::fs::write(d.join(f), b"x").unwrap();
        }
        let s = sidecars(&d.join("Movie/Movie.mkv"));
        let names: Vec<&str> = s.iter().map(|x| x.file.as_str()).collect();
        assert_eq!(names, vec!["3_Swedish.srt", "Movie.en.srt", "Movie.eng.forced.srt"], "not another video's");
        assert_eq!(s[0].language.as_deref(), Some("swe"));
        assert!(s[2].forced && s[2].language.as_deref() == Some("eng"));
        // A season folder: Subs/<episode>/ only.
        std::fs::create_dir_all(d.join("S1/Subs/E01")).unwrap();
        for f in ["S1/E01.mkv", "S1/E02.mkv", "S1/Subs/E01/2_English.srt", "S1/Subs/stray.srt"] {
            std::fs::write(d.join(f), b"x").unwrap();
        }
        let s = sidecars(&d.join("S1/E01.mkv"));
        assert_eq!(s.iter().map(|x| x.file.as_str()).collect::<Vec<_>>(), vec!["2_English.srt"]);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
