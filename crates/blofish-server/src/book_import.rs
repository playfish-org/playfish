// crates/blofish-server/src/book_import.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Imports finished book and audiobook downloads into author and book folders.

//! Import a finished book or audiobook download into "<author folder>/<book folder>/":
//! an ebook's best file (named by the book file format), or an audiobook's audio files with its
//! cover and cue sheets (one file named by the book file format; several keep their names, which
//! carry their order). The catalog learns the files, and Audiobookshelf is asked to rescan.

use crate::books::{self, AuthorRow, BookRow};
use crate::db;
use crate::downloads::DownloadRow;
use crate::history;
use crate::import;
use crate::library;
use crate::naming;
use crate::quality;
use crate::settings::ImportMode;
use crate::state::AppState;
use anyhow::{anyhow, bail};
use std::path::{Path, PathBuf};
use torrent_api::TorrentInfo;

const AUDIO_EXT: &[&str] = &["m4b", "m4a", "mp3", "flac", "ogg", "oga", "opus", "aac", "wma"];
const EBOOK_EXT: &[&str] = &["epub", "azw3", "azw", "mobi", "pdf"];
const EXTRA_EXT: &[&str] = &["jpg", "jpeg", "png", "cue"];

fn ext(p: &Path) -> String {
    p.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).unwrap_or_default()
}

fn hidden(p: &Path) -> bool {
    p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'))
}

/// Where the book goes: "<author folder>/<book folder>".
pub async fn book_dir(state: &AppState, author: &AuthorRow, book: &BookRow) -> anyhow::Result<PathBuf> {
    let set = state.settings().await;
    let root = library::root_folder(&state.db, author.root_folder_id).await.map_err(|e| anyhow!("{e}"))?;
    let narrators: Vec<String> = serde_json::from_str(&book.narrators).unwrap_or_default();
    let a = naming::Author { name: &author.name };
    let b = naming::Book {
        title: &book.title,
        subtitle: &book.subtitle,
        series: book.series.as_deref(),
        position: book.series_position.as_deref(),
        year: book.year(),
        narrator: narrators.first().map(String::as_str),
    };
    Ok(Path::new(&root.path).join(naming::author_folder(&set, &a)).join(naming::book_folder(&set, &a, &b)))
}

fn file_name(state_set: &crate::settings::Settings, author: &AuthorRow, book: &BookRow, quality: &str, extension: &str) -> String {
    let narrators: Vec<String> = serde_json::from_str(&book.narrators).unwrap_or_default();
    let a = naming::Author { name: &author.name };
    let b = naming::Book {
        title: &book.title,
        subtitle: &book.subtitle,
        series: book.series.as_deref(),
        position: book.series_position.as_deref(),
        year: book.year(),
        narrator: narrators.first().map(String::as_str),
    };
    format!("{}.{extension}", naming::book_file(state_set, &a, &b, quality))
}

pub async fn import_book(state: &AppState, dl: &DownloadRow, t: &TorrentInfo, mode: ImportMode) -> anyhow::Result<String> {
    let book_id = dl.book_id.ok_or_else(|| anyhow!("download is not linked to a book"))?;
    let book = books::book_row(&state.db, book_id).await.map_err(|_| anyhow!("book was removed from the library"))?;
    let author = books::author_row(&state.db, book.author_id).await.map_err(|_| anyhow!("author was removed from the library"))?;
    let audiobook = author.kind == "audiobook";
    let profile = library::profile(&state.db, author.quality_profile_id).await.map_err(|e| anyhow!("{e}"))?;
    let set = state.settings().await;
    let all: Vec<(PathBuf, u64)> = t.files.iter().map(|f| (Path::new(&t.save_path).join(&f.path), f.size)).filter(|(p, _)| !hidden(p)).collect();
    let dest_dir = book_dir(state, &author, &book).await?;
    let release_quality = quality::by_id(&dl.quality);

    // (source, destination name) of the files to bring in, and the book's quality.
    let (picked, q): (Vec<(PathBuf, u64, String)>, quality::Quality) = if audiobook {
        let mut audio: Vec<(PathBuf, u64)> = all.iter().filter(|(p, _)| AUDIO_EXT.contains(&ext(p).as_str())).cloned().collect();
        if audio.is_empty() {
            bail!("no audio files in download (archives are not supported)");
        }
        audio.sort();
        let file_q = quality::by_id(crate::book_scan::file_quality(&audio[0].0));
        let q = if release_quality.kind == "audiobook" && release_quality.id != "audiobook-unknown" { release_quality } else { file_q };
        let single = audio.len() == 1;
        let mut picked: Vec<(PathBuf, u64, String)> = audio
            .into_iter()
            .map(|(p, s)| {
                let name = if single && set.rename_books {
                    file_name(&set, &author, &book, q.name, &ext(&p))
                } else {
                    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
                };
                (p, s, name)
            })
            .collect();
        // The cover and cue sheets come along.
        for (p, s) in all.iter().filter(|(p, _)| EXTRA_EXT.contains(&ext(p).as_str())) {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if !picked.iter().any(|(_, _, n)| *n == name) {
                picked.push((p.clone(), *s, name));
            }
        }
        (picked, q)
    } else {
        // The best ebook the profile allows (EPUB over AZW3 over MOBI over PDF), else the biggest.
        let ebooks: Vec<&(PathBuf, u64)> = all.iter().filter(|(p, _)| EBOOK_EXT.contains(&ext(p).as_str())).collect();
        let best = ebooks
            .iter()
            .filter(|(p, _)| profile.allows(crate::book_scan::file_quality(p)))
            .max_by_key(|(p, s)| (quality::by_id(crate::book_scan::file_quality(p)).rank, *s))
            .or_else(|| ebooks.iter().max_by_key(|(_, s)| *s))
            .ok_or_else(|| anyhow!("no ebook files in download (archives are not supported)"))?;
        let q = quality::by_id(crate::book_scan::file_quality(&best.0));
        let name = if set.rename_books {
            file_name(&set, &author, &book, q.name, &ext(&best.0))
        } else {
            best.0.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
        };
        (vec![(best.0.clone(), best.1, name)], q)
    };

    for (src, _, name) in &picked {
        import::transfer(src, &dest_dir.join(name), mode).await?;
    }
    let book_files: Vec<(PathBuf, u64)> =
        picked.iter().filter(|(p, ..)| if audiobook { AUDIO_EXT.contains(&ext(p).as_str()) } else { true }).map(|(_, s, n)| (dest_dir.join(n), *s)).collect();
    // What the book is on disk: the audiobook's folder, or the ebook's file.
    let unit = if audiobook { dest_dir.to_string_lossy().into_owned() } else { book_files[0].0.to_string_lossy().into_owned() };

    // An upgrade replaces the old files (those not overwritten by the new ones).
    let old: Vec<String> = sqlx::query_scalar("SELECT path FROM book_files WHERE book_id = ?").bind(book.id).fetch_all(&state.db).await?;
    for p in old.iter().filter(|p| !book_files.iter().any(|(n, _)| n.to_string_lossy() == p.as_str())) {
        import::remove_old(Some(p), Path::new("")).await;
        sqlx::query("DELETE FROM book_files WHERE path = ?").bind(p).execute(&state.db).await?;
    }
    let now = db::now();
    for (p, size) in &book_files {
        let mtime = std::fs::metadata(p)
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        sqlx::query(
            "INSERT INTO book_files (path, root_folder_id, book_dir, size, mtime, quality, book_id, status, added_at) VALUES (?,?,?,?,?,?,?,'matched',?)
             ON CONFLICT(path) DO UPDATE SET book_dir = excluded.book_dir, size = excluded.size, mtime = excluded.mtime, quality = excluded.quality,
               book_id = excluded.book_id, status = 'matched', reason = NULL",
        )
        .bind(p.to_string_lossy().as_ref())
        .bind(author.root_folder_id)
        .bind(&unit)
        .bind(*size as i64)
        .bind(mtime)
        .bind(q.id)
        .bind(book.id)
        .bind(&now)
        .execute(&state.db)
        .await?;
    }
    let total: i64 = book_files.iter().map(|(_, s)| *s as i64).sum();
    sqlx::query("UPDATE books SET file_path = ?, file_size = ?, file_count = ?, file_quality = ?, file_imported_at = ? WHERE id = ?")
        .bind(&unit)
        .bind(total)
        .bind(book_files.len() as i64)
        .bind(q.id)
        .bind(&now)
        .bind(book.id)
        .execute(&state.db)
        .await?;
    history::add(
        &state.db,
        history::Entry {
            event: "imported",
            media_type: Some(if audiobook { "audiobook" } else { "book" }),
            title: format!("{} - {}", author.name, book.title),
            message: format!("{} → {unit}", dl.title),
            ..Default::default()
        },
    )
    .await;
    if !set.audiobookshelf_url.is_empty()
        && let Err(e) = crate::audiobookshelf::rescan(&state.http, &set.audiobookshelf_url, &set.audiobookshelf_token, &dest_dir.to_string_lossy()).await
    {
        tracing::warn!("Audiobookshelf rescan failed: {e:#}");
    }
    Ok(format!("imported {} file(s) into {}", book_files.len(), dest_dir.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn setup(dir: &Path) -> AppState {
        let db = db::connect(&dir.join("config")).await.unwrap();
        library::seed_defaults(&db).await.unwrap();
        AppState::new(db, crate::settings::Settings::default())
    }

    /// An author and book in a new root folder, and a finished download of `files`.
    async fn fixture(state: &AppState, dir: &Path, kind: &str, files: &[(&str, &[u8])]) -> (i64, DownloadRow, TorrentInfo) {
        let lib = dir.join(format!("lib-{kind}"));
        std::fs::create_dir_all(&lib).unwrap();
        let root = sqlx::query("INSERT INTO root_folders (path, media_type) VALUES (?, ?)")
            .bind(lib.to_string_lossy().as_ref())
            .bind(kind)
            .execute(&state.db)
            .await
            .unwrap()
            .last_insert_rowid();
        let profile: i64 = sqlx::query_scalar("SELECT id FROM quality_profiles WHERE name = ?")
            .bind(if kind == "audiobook" { "Audiobooks" } else { "Ebooks" })
            .fetch_one(&state.db)
            .await
            .unwrap();
        let author = sqlx::query("INSERT INTO authors (kind, key, name, quality_profile_id, root_folder_id, path, source, added_at) VALUES (?, 'k', 'Andy Weir', ?, ?, '', 'user', '')")
            .bind(kind)
            .bind(profile)
            .bind(root)
            .execute(&state.db)
            .await
            .unwrap()
            .last_insert_rowid();
        let book = sqlx::query("INSERT INTO books (author_id, key, title, release_date, narrators, added_at) VALUES (?, 'b', 'Project Hail Mary', '2021-05-04', '[\"Ray Porter\"]', '')")
            .bind(author)
            .execute(&state.db)
            .await
            .unwrap()
            .last_insert_rowid();
        let save = dir.join(format!("dl-{kind}"));
        for (name, body) in files {
            let p = save.join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, body).unwrap();
        }
        let t: TorrentInfo = serde_json::from_value(serde_json::json!({
            "info_hash": "x", "name": "rel", "state": "seeding", "category": null, "save_path": save.to_string_lossy(), "content_path": save.join("rel").to_string_lossy(),
            "total_size": 0, "downloaded": 0, "uploaded": 0, "progress": 1.0, "download_rate": 0, "upload_rate": 0, "peers": 0, "seeds": 0, "ratio": 0.0,
            "eta": null, "added_at": 0, "completed_at": null, "error": null,
            "files": files.iter().map(|(n, b)| serde_json::json!({"path": n, "size": b.len(), "downloaded": b.len()})).collect::<Vec<_>>(),
        }))
        .unwrap();
        let dl = DownloadRow {
            id: 1,
            info_hash: "x".into(),
            title: "Andy Weir - Project Hail Mary".into(),
            guid: None,
            indexer: None,
            media_type: kind.into(),
            movie_id: None,
            series_id: None,
            episode_ids: "[]".into(),
            quality: if kind == "audiobook" { "audiobook-mp3".into() } else { "ebook-unknown".into() },
            size: 0,
            status: "completed".into(),
            error: None,
            added_at: String::new(),
            updated_at: String::new(),
            artist_id: None,
            album_ids: "[]".into(),
            author_id: Some(author),
            book_id: Some(book),
        };
        (book, dl, t)
    }

    fn listing(dir: &Path) -> Vec<String> {
        fn walk(base: &Path, d: &Path, out: &mut Vec<String>) {
            for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(base, &p, out);
                } else {
                    out.push(p.strip_prefix(base).unwrap().to_string_lossy().into_owned());
                }
            }
        }
        let mut out = Vec::new();
        walk(dir, dir, &mut out);
        out.sort();
        out
    }

    #[tokio::test]
    async fn imports_books_and_audiobooks() {
        let dir = std::env::temp_dir().join(format!("blofish-book-import-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let state = setup(&dir).await;

        // An audiobook in two parts, with its cover; the .nfo stays behind.
        let (book, dl, t) = fixture(
            &state,
            &dir,
            "audiobook",
            &[("rel/01 Part 1.mp3", b"one"), ("rel/02 Part 2.mp3", b"two"), ("rel/cover.jpg", b"jpg"), ("rel/info.nfo", b"nfo")],
        )
        .await;
        import_book(&state, &dl, &t, ImportMode::Copy).await.unwrap();
        assert_eq!(
            listing(&dir.join("lib-audiobook")),
            [
                "Andy Weir/Project Hail Mary (2021)/01 Part 1.mp3",
                "Andy Weir/Project Hail Mary (2021)/02 Part 2.mp3",
                "Andy Weir/Project Hail Mary (2021)/cover.jpg"
            ]
        );
        let b = books::book_row(&state.db, book).await.unwrap();
        assert_eq!((b.file_count, b.file_quality.as_deref()), (Some(2), Some("audiobook-mp3")));
        assert!(b.file_path.unwrap().ends_with("Andy Weir/Project Hail Mary (2021)"));

        // An ebook: the EPUB is taken over the MOBI and PDF, and named by the book file format.
        let (book, dl, t) = fixture(&state, &dir, "book", &[("rel/phm.mobi", b"mobi"), ("rel/phm.epub", b"epub"), ("rel/phm.pdf", b"pdf-pdf")]).await;
        import_book(&state, &dl, &t, ImportMode::Copy).await.unwrap();
        assert_eq!(listing(&dir.join("lib-book")), ["Andy Weir/Project Hail Mary (2021)/Project Hail Mary - Andy Weir.epub"]);
        let b = books::book_row(&state.db, book).await.unwrap();
        assert_eq!(b.file_quality.as_deref(), Some("epub"));
        let catalogued: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM book_files WHERE book_id = ? AND status = 'matched'").bind(book).fetch_one(&state.db).await.unwrap();
        assert_eq!(catalogued, 1);
        std::fs::remove_dir_all(&dir).ok();
    }
}
