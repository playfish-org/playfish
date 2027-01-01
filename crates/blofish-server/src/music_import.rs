// crates/blofish-server/src/music_import.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Imports finished album downloads, matching files to tracks and renaming them.

//! Import a finished album download: match its audio files to the album's tracks (by the files'
//! tags, else their names), name them by the music formats and move them into
//! "<artist folder>/<album folder>/", with the release's cover image.

use crate::db;
use crate::downloads::DownloadRow;
use crate::history;
use crate::import;
use crate::music::{self, TrackRow};
use crate::music_release;
use crate::naming;
use crate::quality::{self, Quality};
use crate::settings::ImportMode;
use crate::state::AppState;
use anyhow::{anyhow, bail};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use torrent_api::TorrentInfo;

pub use libfish_scan::music::{FileInfo, is_audio, read_file};
#[cfg(test)]
use libfish_scan::music::{file_quality, numbers_from_name};

const IMAGE_EXT: &[&str] = &["jpg", "jpeg", "png"];

fn ext(p: &Path) -> Option<String> {
    p.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase())
}

/// The album's audio details for naming: the most common among its files.
pub fn album_media<'a>(files: impl Iterator<Item = (Option<i64>, Option<i64>, Option<&'a str>)>) -> naming::MediaInfo {
    let mut counts: std::collections::HashMap<(Option<i64>, Option<i64>, Option<String>), usize> = Default::default();
    for (bits, rate, quality) in files {
        *counts.entry((bits, rate, quality.and_then(naming::MediaInfo::codec_of))).or_default() += 1;
    }
    counts
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0)))
        .map(|((bits, sample_rate, codec), _)| naming::MediaInfo { codec, bits, sample_rate })
        .unwrap_or_default()
}

/// The quality recorded for a file: the release's when it names one of the file's own kind
/// (a "V0" release's MP3s are V0 whatever their average bitrate), else what the file says.
pub(crate) fn pick_quality(release: Quality, file: Option<Quality>) -> Quality {
    let family = |q: &Quality| match q.id {
        "flac" | "flac-24" => "flac",
        id if id.starts_with("mp3") => "mp3",
        id => id,
    };
    match file {
        Some(f) if f.id != "audio-unknown" => {
            if release.kind == "audio"
                && release.id != "mp3"
                && release.id != "audio-unknown"
                && family(&release) == family(&f)
                && !(f.id == "flac-24" && release.id == "flac")
            {
                release
            } else {
                f
            }
        }
        _ if release.kind == "audio" => release,
        _ => quality::by_id("audio-unknown"),
    }
}

fn same_title(a: &str, b: &str) -> bool {
    let (x, y) = (music_release::words(a).concat(), music_release::words(b).concat());
    !x.is_empty() && (x == y || (x.len() >= 4 && y.len() >= 4 && (x.starts_with(&y) || y.starts_with(&x))))
}

/// Which file is which track: by disc and number (when the title agrees or there's no title to
/// check), then by title, then — when there are exactly as many files as tracks — in order.
/// Returns (file index, track index) pairs.
pub fn match_tracks(tracks: &[TrackRow], files: &[FileInfo]) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    let mut used_files: HashSet<usize> = HashSet::new();
    let mut used_tracks: HashSet<usize> = HashSet::new();
    let discs = tracks.iter().map(|t| t.disc).max().unwrap_or(1);
    let same_count = files.len() == tracks.len();
    // A single-disc album whose files say "disc 2 of 2" (a box set's rip) still numbers by track.
    let disc_of = |f: &FileInfo| if discs == 1 { 1 } else { f.disc.unwrap_or(1) };
    for (fi, f) in files.iter().enumerate() {
        let Some(n) = f.number else { continue };
        if let Some(ti) = tracks.iter().position(|t| t.disc == disc_of(f) && t.number == n) {
            let title_ok = f.title.as_deref().is_none_or(|ft| same_title(ft, &tracks[ti].title));
            if (title_ok || same_count) && !used_tracks.contains(&ti) {
                out.push((fi, ti));
                used_files.insert(fi);
                used_tracks.insert(ti);
            }
        }
    }
    for (fi, f) in files.iter().enumerate().filter(|(i, _)| !used_files.contains(i)).collect::<Vec<_>>() {
        let title = f.title.clone().or_else(|| f.path.file_stem().map(|s| s.to_string_lossy().into_owned()));
        let Some(title) = title else { continue };
        if let Some(ti) = (0..tracks.len()).find(|ti| !used_tracks.contains(ti) && same_title(&title, &tracks[*ti].title)) {
            out.push((fi, ti));
            used_files.insert(fi);
            used_tracks.insert(ti);
        }
    }
    if same_count {
        let mut rest_files: Vec<usize> = (0..files.len()).filter(|i| !used_files.contains(i)).collect();
        rest_files.sort_by_key(|i| (files[*i].disc.unwrap_or(1), files[*i].number.unwrap_or(i64::MAX), files[*i].path.clone()));
        let rest_tracks: Vec<usize> = (0..tracks.len()).filter(|i| !used_tracks.contains(i)).collect();
        out.extend(rest_files.into_iter().zip(rest_tracks));
    }
    out.sort_by_key(|(_, ti)| *ti);
    out
}

/// The release's cover picture: an image named cover/folder/front, the biggest one.
fn cover_image(t: &TorrentInfo) -> Option<PathBuf> {
    t.files
        .iter()
        .filter(|f| {
            let p = Path::new(&f.path);
            let stem = p.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
            ext(p).is_some_and(|e| IMAGE_EXT.contains(&e.as_str())) && ["cover", "folder", "front"].iter().any(|w| stem.contains(w))
        })
        .max_by_key(|f| f.size)
        .map(|f| Path::new(&t.save_path).join(&f.path))
}

pub async fn import_album(state: &AppState, dl: &DownloadRow, t: &TorrentInfo, mode: ImportMode) -> anyhow::Result<String> {
    let album_id = *dl.album_ids().first().ok_or_else(|| anyhow!("download is not linked to an album"))?;
    let album = music::album_row(&state.db, album_id).await.map_err(|_| anyhow!("album was removed from the library"))?;
    let artist = music::artist_row(&state.db, album.artist_id).await.map_err(|_| anyhow!("artist was removed from the library"))?;
    music::ensure_tracks(state, album_id).await.map_err(|e| anyhow!("track list: {e}"))?;
    let tracks = music::tracks(&state.db, album_id).await?;
    if tracks.is_empty() {
        bail!("MusicBrainz has no track list for {} yet", album.title);
    }
    let audio: Vec<(PathBuf, u64)> = t.files.iter().map(|f| (Path::new(&t.save_path).join(&f.path), f.size)).filter(|(p, _)| is_audio(p)).collect();
    if audio.is_empty() {
        bail!("no audio files in download (archives are not supported)");
    }
    let files: Vec<FileInfo> = tokio::task::spawn_blocking(move || audio.iter().map(|(p, s)| read_file(p, *s)).collect()).await?;
    let matched = match_tracks(&tracks, &files);
    if matched.len() * 2 < tracks.len() {
        bail!("the files don't look like {} (matched {} of its {} tracks)", album.title, matched.len(), tracks.len());
    }

    let set = state.settings().await;
    let release_quality = quality::by_id(&dl.quality);
    let a = naming::Artist { name: &artist.name, mbid: &artist.mbid };
    let picked: Vec<Quality> = matched.iter().map(|(fi, _)| pick_quality(release_quality, files[*fi].quality)).collect();
    let media = album_media(matched.iter().zip(&picked).map(|((fi, _), q)| (files[*fi].bit_depth, files[*fi].sample_rate, Some(q.id))));
    let b = naming::Album { title: &album.title, year: album.year(), album_type: &album.album_type, mbid: &album.mbid, media };
    let folder = Path::new(&artist.path).join(naming::album_folder(&set, &a, &b));
    let discs = tracks.iter().map(|t| t.disc).max().unwrap_or(1);
    let mut imported = 0;
    for (fi, ti) in &matched {
        let f = &files[*fi];
        let track = &tracks[*ti];
        let q = pick_quality(release_quality, f.quality);
        let extension = ext(&f.path).unwrap_or_else(|| "flac".into());
        let name = if set.rename_tracks {
            let tn = naming::Track { disc: track.disc, number: track.number, title: &track.title };
            format!("{}.{extension}", naming::track_file(&set, &a, &b, &tn, discs, q.name))
        } else {
            f.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
        };
        let dest = folder.join(name);
        import::transfer(&f.path, &dest, mode).await?;
        import::remove_old(track.file_path.as_deref(), &dest).await;
        sqlx::query("UPDATE tracks SET file_path = ?, file_size = ?, file_quality = ?, file_imported_at = ?, bit_depth = ?, sample_rate = ? WHERE id = ?")
            .bind(dest.to_string_lossy().as_ref())
            .bind(f.size as i64)
            .bind(q.id)
            .bind(db::now())
            .bind(f.bit_depth)
            .bind(f.sample_rate)
            .bind(track.id)
            .execute(&state.db)
            .await?;
        imported += 1;
    }
    if let Some(cover) = cover_image(t) {
        let dest = folder.join(format!("cover.{}", ext(&cover).unwrap_or_else(|| "jpg".into())));
        if !tokio::fs::try_exists(&dest).await.unwrap_or(false)
            && let Err(e) = import::transfer(&cover, &dest, ImportMode::Copy).await
        {
            tracing::warn!("cover for {}: {e:#}", album.title);
        }
    }
    let skipped: Vec<String> = (0..files.len())
        .filter(|i| !matched.iter().any(|(fi, _)| fi == i))
        .filter_map(|i| files[i].path.file_name().map(|n| n.to_string_lossy().into_owned()))
        .collect();
    let mut message = format!("{} → {} ({imported} of {} tracks)", dl.title, folder.display(), tracks.len());
    if !skipped.is_empty() {
        message.push_str(&format!("; not on this album: {}", skipped.join(", ")));
    }
    history::add_music(
        &state.db,
        history::Entry { event: "imported", media_type: Some("music"), title: format!("{} - {}", artist.name, album.display()), message, ..Default::default() },
        Some(artist.id),
        Some(album.id),
    )
    .await;
    import::after_import(state, "music", &folder.to_string_lossy()).await;
    crate::music_requests::artist_changed(state, artist.id).await;
    Ok(format!("imported {imported} track(s) into {}", folder.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(disc: i64, number: i64, title: &str) -> TrackRow {
        TrackRow {
            id: disc * 100 + number,
            album_id: 1,
            mbid: None,
            disc,
            number,
            title: title.into(),
            duration_ms: None,
            file_path: None,
            file_size: None,
            file_quality: None,
            file_imported_at: None,
            bit_depth: None,
            sample_rate: None,
        }
    }

    fn file(path: &str, disc: Option<i64>, number: Option<i64>, title: Option<&str>) -> FileInfo {
        FileInfo { path: path.into(), size: 1, disc, number, title: title.map(Into::into), ..Default::default() }
    }

    #[test]
    fn names() {
        let n = |p: &str| numbers_from_name(Path::new(p));
        assert_eq!(n("/dl/Album/01 - Airbag.flac"), (None, Some(1)));
        assert_eq!(n("/dl/Album/01. Airbag.flac"), (None, Some(1)));
        assert_eq!(n("/dl/Album/CD2/03 Title.flac"), (Some(2), Some(3)));
        assert_eq!(n("/dl/Album/Disc 2/03 Title.flac"), (Some(2), Some(3)));
        assert_eq!(n("/dl/Album/2-03 - Title.flac"), (Some(2), Some(3)));
        assert_eq!(n("/dl/Album/203 - Title.flac"), (Some(2), Some(3)));
        assert_eq!(n("/dl/Album/Radiohead - OK Computer - 07 - Fitter Happier.mp3"), (None, Some(7)));
        assert_eq!(n("/dl/Album/Airbag.mp3"), (None, None));
        assert_eq!(n("/dl/Album/1979.mp3"), (None, None), "a song called 1979 has no number");
    }

    #[test]
    fn matches_by_number_title_and_order() {
        let tracks = vec![track(1, 1, "Airbag"), track(1, 2, "Paranoid Android"), track(1, 3, "Subterranean Homesick Alien")];
        // Tags.
        let files = vec![
            file("/a/x.flac", Some(1), Some(2), Some("Paranoid Android")),
            file("/a/y.flac", Some(1), Some(1), Some("Airbag")),
            file("/a/z.flac", None, Some(3), None),
        ];
        assert_eq!(match_tracks(&tracks, &files), vec![(1, 0), (0, 1), (2, 2)]);
        // Numbers that disagree with the titles: titles win when the counts differ.
        let files = vec![file("/a/1.flac", None, Some(1), Some("Paranoid Android")), file("/a/2.flac", None, Some(2), Some("Airbag"))];
        assert_eq!(match_tracks(&tracks, &files), vec![(1, 0), (0, 1)]);
        // No numbers or tags at all, same count: in order of their names.
        let files = vec![file("/a/b.flac", None, None, None), file("/a/a.flac", None, None, None), file("/a/c.flac", None, None, None)];
        assert_eq!(match_tracks(&tracks, &files), vec![(1, 0), (0, 1), (2, 2)]);
        // A bonus track that isn't on the album is left out.
        let files = vec![file("/a/1.flac", None, Some(1), Some("Airbag")), file("/a/4.flac", None, Some(4), Some("Polyethylene"))];
        assert_eq!(match_tracks(&tracks, &files), vec![(0, 0)]);
    }

    /// An MP3 made by hand: an ID3v2.3 tag (title, track, disc) and silent 128 kbps frames.
    fn tiny_mp3(title: &str, track: &str, disc: &str) -> Vec<u8> {
        let frame = |id: &str, text: &str| {
            let mut f = id.as_bytes().to_vec();
            f.extend(((text.len() + 1) as u32).to_be_bytes());
            f.extend([0, 0, 0]); // flags, then ISO-8859-1
            f.extend(text.as_bytes());
            f
        };
        let body: Vec<u8> = [frame("TIT2", title), frame("TRCK", track), frame("TPOS", disc)].concat();
        let n = body.len() as u32;
        let syncsafe = [(n >> 21 & 0x7f) as u8, (n >> 14 & 0x7f) as u8, (n >> 7 & 0x7f) as u8, (n & 0x7f) as u8];
        let mut out = b"ID3\x03\x00\x00".to_vec();
        out.extend(syncsafe);
        out.extend(body);
        for _ in 0..40 {
            out.extend([0xFF, 0xFB, 0x90, 0x64]);
            out.extend(std::iter::repeat_n(0u8, 417 - 4));
        }
        out
    }

    #[test]
    fn reads_tags_from_files() {
        let dir = std::env::temp_dir().join(format!("blofish-music-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("CD2")).unwrap();
        let tagged = dir.join("whatever.mp3");
        std::fs::write(&tagged, tiny_mp3("Paranoid Android", "2/12", "1/1")).unwrap();
        let f = read_file(&tagged, 1);
        assert_eq!((f.disc, f.number, f.title.as_deref()), (Some(1), Some(2), Some("Paranoid Android")));
        assert_eq!(f.quality.map(|q| q.id), Some("mp3-128"));
        // No tags: the name and folder say it.
        let bare = dir.join("CD2").join("03 - Something.mp3");
        std::fs::write(&bare, &tiny_mp3("", "", "")[..]).unwrap();
        let f = read_file(&bare, 1);
        assert_eq!((f.disc, f.number), (Some(2), Some(3)));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn multi_disc() {
        let tracks = vec![track(1, 1, "One"), track(1, 2, "Two"), track(2, 1, "Three"), track(2, 2, "Four")];
        let files = vec![
            file("/a/CD1/01.flac", Some(1), Some(1), None),
            file("/a/CD1/02.flac", Some(1), Some(2), None),
            file("/a/CD2/01.flac", Some(2), Some(1), None),
            file("/a/CD2/02.flac", Some(2), Some(2), None),
        ];
        assert_eq!(match_tracks(&tracks, &files), vec![(0, 0), (1, 1), (2, 2), (3, 3)]);
    }

    #[test]
    fn qualities() {
        use lofty::file::FileType;
        assert_eq!(file_quality(FileType::Flac, Some(24), None).id, "flac-24");
        assert_eq!(file_quality(FileType::Flac, Some(16), None).id, "flac");
        assert_eq!(file_quality(FileType::Mp4, Some(16), None).id, "alac");
        assert_eq!(file_quality(FileType::Mp4, None, Some(256)).id, "aac");
        assert_eq!(file_quality(FileType::Mpeg, None, Some(320)).id, "mp3-320");
        let v0 = quality::by_id("mp3-vbr-v0");
        assert_eq!(pick_quality(v0, Some(file_quality(FileType::Mpeg, None, Some(245)))).id, "mp3-vbr-v0", "the release's word for MP3s");
        assert_eq!(pick_quality(quality::by_id("flac"), Some(file_quality(FileType::Mpeg, None, Some(320)))).id, "mp3-320", "a 'FLAC' release of MP3s");
        assert_eq!(pick_quality(quality::by_id("flac"), Some(file_quality(FileType::Flac, Some(24), None))).id, "flac-24");
        assert_eq!(pick_quality(quality::by_id("mp3"), None).id, "mp3");
        assert_eq!(pick_quality(quality::by_id("audio-unknown"), Some(file_quality(FileType::Flac, Some(16), None))).id, "flac", "the files tell");
    }
}
