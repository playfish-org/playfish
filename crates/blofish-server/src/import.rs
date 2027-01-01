// crates/blofish-server/src/import.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Imports finished movie and episode downloads into the library.

//! Import finished downloads into the library.

use crate::db;
use crate::downloads::DownloadRow;
use crate::history;
use crate::library;
use crate::naming;
use crate::parser;
use crate::quality;
use crate::requests;
use crate::settings::ImportMode;
use crate::state::AppState;
use anyhow::{Context, anyhow, bail};
use std::path::{Path, PathBuf};
use torrent_api::TorrentInfo;

pub(crate) use libfish_scan::disk::{SAMPLE_MAX, VIDEO_EXT, is_video};

#[derive(Debug, Clone)]
struct VideoFile {
    path: PathBuf,
    size: u64,
}

fn video_files(t: &TorrentInfo) -> Vec<VideoFile> {
    let mut v: Vec<VideoFile> = t
        .files
        .iter()
        .filter(|f| Path::new(&f.path).extension().and_then(|e| e.to_str()).is_some_and(|e| VIDEO_EXT.contains(&e.to_ascii_lowercase().as_str())))
        .map(|f| VideoFile { path: Path::new(&t.save_path).join(&f.path), size: f.size })
        .collect();
    let largest = v.iter().map(|f| f.size).max().unwrap_or(0);
    // Drop samples: small files with "sample" in the name, when a bigger file exists.
    v.retain(|f| {
        let name = f.path.to_string_lossy().to_lowercase();
        !(largest > SAMPLE_MAX && f.size < SAMPLE_MAX && name.contains("sample"))
    });
    v
}

fn ext(p: &Path) -> String {
    p.extension().and_then(|e| e.to_str()).unwrap_or("mkv").to_ascii_lowercase()
}

pub(crate) async fn transfer(src: &Path, dest: &Path, mode: ImportMode) -> anyhow::Result<()> {
    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent).await.with_context(|| format!("create {}", parent.display()))?;
    }
    if src == dest {
        return Ok(());
    }
    // Copies go to a hidden file next to the destination and are renamed into place when complete,
    // so Plex never sees a half-written file and an upgrade replaces the old file in one step.
    let copy = || async {
        let name = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let tmp = dest.with_file_name(format!(".{name}.blofish-partial"));
        let done = async {
            tokio::fs::copy(src, &tmp).await.with_context(|| format!("copy {} → {}", src.display(), dest.display()))?;
            tokio::fs::rename(&tmp, dest).await.with_context(|| format!("rename {} → {}", tmp.display(), dest.display()))
        }
        .await;
        if done.is_err() {
            tokio::fs::remove_file(&tmp).await.ok();
        }
        done
    };
    match mode {
        ImportMode::Hardlink => {
            if tokio::fs::try_exists(dest).await.unwrap_or(false) {
                tokio::fs::remove_file(dest).await.with_context(|| format!("replace {}", dest.display()))?;
            }
            if let Err(e) = tokio::fs::hard_link(src, dest).await {
                tracing::warn!("hardlink failed ({e}); copying instead — put downloads and media on the same filesystem to avoid this");
                copy().await?;
            }
        }
        ImportMode::Copy => copy().await?,
        ImportMode::Move => {
            if tokio::fs::rename(src, dest).await.is_err() {
                copy().await?;
                tokio::fs::remove_file(src).await.ok();
            }
        }
    }
    Ok(())
}

pub(crate) async fn remove_old(old: Option<&str>, new: &Path) {
    if let Some(old) = old
        && Path::new(old) != new
        && let Err(e) = tokio::fs::remove_file(old).await
        && e.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!("could not remove replaced file {old}: {e}");
    }
}

/// Import a finished download. Returns a human-readable summary.
pub async fn import(state: &AppState, dl: &DownloadRow, t: &TorrentInfo) -> anyhow::Result<String> {
    if dl.book_id.is_some() {
        let mode = state.settings().await.import_mode;
        return crate::book_import::import_book(state, dl, t, mode).await;
    }
    if dl.artist_id.is_some() {
        let mode = state.settings().await.import_mode;
        return crate::music_import::import_album(state, dl, t, mode).await;
    }
    let files = video_files(t);
    if files.is_empty() {
        bail!("no video files in download (archives are not supported)");
    }
    let mode = state.settings().await.import_mode;
    let release_quality = quality::by_id(&dl.quality);
    let summary = if let Some(movie_id) = dl.movie_id {
        import_movie(state, dl, movie_id, &files, mode, release_quality).await?
    } else if let Some(series_id) = dl.series_id {
        import_episodes(state, dl, series_id, &files, mode, release_quality).await?
    } else {
        bail!("download is not linked to a movie or series");
    };
    Ok(summary)
}

/// The release's own file name, for when renaming is off.
fn original_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn pick_quality(release: quality::Quality, file: &Path) -> quality::Quality {
    if release.id != "unknown" {
        return release;
    }
    parser::parse(&file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()).quality
}

async fn import_movie(
    state: &AppState,
    dl: &DownloadRow,
    movie_id: i64,
    files: &[VideoFile],
    mode: ImportMode,
    rq: quality::Quality,
) -> anyhow::Result<String> {
    let m = library::movie_row(&state.db, movie_id).await.map_err(|_| anyhow!("movie was removed from the library"))?;
    let file = files.iter().max_by_key(|f| f.size).unwrap();
    let q = pick_quality(rq, &file.path);
    let set = state.settings().await;
    let name = if set.rename_movies {
        let nm = naming::Movie { title: &m.title, year: m.year, imdb_id: m.imdb_id.as_deref(), tmdb_id: m.tmdb_id };
        format!("{}.{}", naming::movie_file(&set, &nm, q.name), ext(&file.path))
    } else {
        original_name(&file.path)
    };
    let dest = Path::new(&m.path).join(name);
    transfer(&file.path, &dest, mode).await?;
    remove_old(m.file_path.as_deref(), &dest).await;
    sqlx::query("UPDATE movies SET file_path = ?, file_size = ?, file_quality = ?, file_imported_at = ? WHERE id = ?")
        .bind(dest.to_string_lossy().as_ref())
        .bind(file.size as i64)
        .bind(q.id)
        .bind(db::now())
        .bind(m.id)
        .execute(&state.db)
        .await?;
    history::add(
        &state.db,
        history::Entry {
            event: "imported",
            media_type: Some("movie"),
            movie_id: Some(m.id),
            series_id: None,
            episode_id: None,
            title: m.display(),
            message: format!("{} → {}", dl.title, dest.display()),
        },
    )
    .await;
    after_import(state, "movie", &m.path).await;
    requests::refresh_availability(state, "movie", m.tmdb_id).await;
    Ok(format!("imported {}", dest.display()))
}

async fn import_episodes(
    state: &AppState,
    dl: &DownloadRow,
    series_id: i64,
    files: &[VideoFile],
    mode: ImportMode,
    rq: quality::Quality,
) -> anyhow::Result<String> {
    let s = library::series_row(&state.db, series_id).await.map_err(|_| anyhow!("series was removed from the library"))?;
    let eps = library::episodes(&state.db, series_id).await?;
    let grabbed: Vec<i64> = serde_json::from_str(&dl.episode_ids).unwrap_or_default();
    let release = parser::parse(&dl.title);
    let set = state.settings().await;
    let anime = crate::libraries::of_root(&state.db, s.root_folder_id).await?.is_some_and(|l| l.anime);
    let series_name = naming::Series { title: &s.title, year: s.year, imdb_id: s.imdb_id.as_deref(), tvdb_id: s.tvdb_id, tmdb_id: s.tmdb_id };
    let mut imported = 0;
    let mut skipped = Vec::new();
    for f in files {
        let fname = f.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut p = parser::parse(&fname);
        // Anime: "[Group] Show - 1071.mkv" by absolute number.
        if p.season.is_none()
            && let Some((season, episodes)) = library::map_absolute(&eps, &p.absolute)
        {
            p.season = Some(season);
            p.episodes = episodes;
        }
        if p.season.is_none() || p.episodes.is_empty() {
            // Single-file release named only by its folder.
            if files.len() == 1 && release.season.is_some() && !release.episodes.is_empty() {
                p.season = release.season;
                p.episodes = release.episodes.clone();
            } else {
                skipped.push(fname);
                continue;
            }
        }
        let season = p.season.unwrap() as i64;
        let targets: Vec<&library::EpisodeRow> = eps.iter().filter(|e| e.season == season && p.episodes.contains(&(e.episode as i32))).collect();
        if targets.is_empty() {
            skipped.push(fname);
            continue;
        }
        let q = if rq.id != "unknown" && !release.full_season { rq } else { pick_quality(p.quality, &f.path) };
        let q = if q.id == "unknown" { rq } else { q };
        // Skip if nothing here is an improvement and none of it was explicitly grabbed.
        let wanted = targets
            .iter()
            .any(|e| grabbed.contains(&e.id) || e.file_path.is_none() || quality::by_id(e.file_quality.as_deref().unwrap_or("unknown")).rank < q.rank);
        if !wanted {
            skipped.push(fname);
            continue;
        }
        let first = targets[0];
        let code = if targets.len() > 1 { format!("S{:02}E{:02}-E{:02}", season, first.episode, targets.last().unwrap().episode) } else { first.code() };
        let name = if set.rename_episodes {
            let eps: Vec<naming::Episode> = targets
                .iter()
                .map(|e| naming::Episode { episode: e.episode, absolute: e.absolute_number, title: &e.title, air_date: e.air_date.as_deref() })
                .collect();
            format!("{}.{}", naming::episode_file(&set, &series_name, season, &eps, q.name, anime), ext(&f.path))
        } else {
            fname.clone()
        };
        let dest = Path::new(&s.path).join(naming::season_folder(&set, season)).join(name);
        transfer(&f.path, &dest, mode).await?;
        for e in &targets {
            remove_old(e.file_path.as_deref(), &dest).await;
            sqlx::query("UPDATE episodes SET file_path = ?, file_size = ?, file_quality = ?, file_imported_at = ? WHERE id = ?")
                .bind(dest.to_string_lossy().as_ref())
                .bind(f.size as i64)
                .bind(q.id)
                .bind(db::now())
                .bind(e.id)
                .execute(&state.db)
                .await?;
        }
        imported += targets.len();
        history::add(
            &state.db,
            history::Entry {
                event: "imported",
                media_type: Some("tv"),
                movie_id: None,
                series_id: Some(s.id),
                episode_id: (targets.len() == 1).then_some(first.id),
                title: format!("{} {code}", s.title),
                message: format!("{} → {}", fname, dest.display()),
            },
        )
        .await;
    }
    if imported == 0 {
        bail!("no files matched wanted episodes (skipped: {})", skipped.join(", "));
    }
    after_import(state, "tv", &s.path).await;
    requests::refresh_availability(state, "tv", s.tmdb_id).await;
    Ok(format!("imported {imported} episode(s)"))
}

pub(crate) async fn after_import(state: &AppState, media_type: &str, folder: &str) {
    let s = state.settings().await;
    if s.plex_url.is_empty() {
        return;
    }
    if let Err(e) = crate::plex::refresh(&state.http, &s.plex_url, &s.plex_token, media_type, folder).await {
        tracing::warn!("Plex refresh failed: {e:#}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use torrent_api::{TorrentFile, TorrentState};

    #[test]
    fn filters_samples_and_non_video() {
        let t = TorrentInfo {
            info_hash: "x".into(),
            name: "n".into(),
            state: TorrentState::Seeding,
            category: None,
            save_path: "/dl".into(),
            content_path: "/dl/n".into(),
            total_size: 0,
            downloaded: 0,
            uploaded: 0,
            progress: 1.0,
            download_rate: 0,
            upload_rate: 0,
            peers: 0,
            seeds: 0,
            ratio: 0.0,
            eta: None,
            added_at: 0,
            completed_at: None,
            error: None,
            files: vec![
                TorrentFile { path: "n/movie.mkv".into(), size: 4_000_000_000, downloaded: 0 },
                TorrentFile { path: "n/sample/movie-sample.mkv".into(), size: 50_000_000, downloaded: 0 },
                TorrentFile { path: "n/movie.nfo".into(), size: 1000, downloaded: 0 },
            ],
        };
        let v = video_files(&t);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].path, PathBuf::from("/dl/n/movie.mkv"));
    }

    #[test]
    fn hidden_files_are_not_videos() {
        assert!(is_video(Path::new("/m/Dune (2026)/Dune (2026) WEBDL-1080p.mp4")));
        assert!(!is_video(Path::new("/m/Dune (2026)/._Dune (2026) WEBDL-1080p.mp4")));
        assert!(!is_video(Path::new("/m/Dune (2026)/.Dune (2026).mkv.blofish-partial")));
    }

    #[tokio::test]
    async fn copy_transfer_replaces_in_place() {
        let dir = std::env::temp_dir().join(format!("blofish-copy-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("a.mkv");
        std::fs::write(&src, b"new video").unwrap();
        let dest = dir.join("lib/Movie (2000)/Movie (2000) [WEBDL-1080p].mkv");
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::write(&dest, b"old").unwrap();
        transfer(&src, &dest, ImportMode::Copy).await.unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"new video");
        assert!(src.exists(), "the download stays to seed");
        let left: Vec<_> = std::fs::read_dir(dest.parent().unwrap()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left.len(), 1, "no partial file left: {left:?}");
        // A real copy, not a link: changing the download leaves the library file alone.
        std::fs::write(&src, b"changed").unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"new video");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn hardlink_transfer() {
        let dir = std::env::temp_dir().join(format!("blofish-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("a.mkv");
        std::fs::write(&src, b"video").unwrap();
        let dest = dir.join("lib/Movie (2000)/Movie (2000) [WEBDL-1080p].mkv");
        transfer(&src, &dest, ImportMode::Hardlink).await.unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"video");
        assert!(src.exists());
        std::fs::remove_dir_all(&dir).ok();
    }
}
