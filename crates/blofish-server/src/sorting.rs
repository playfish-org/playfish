// crates/blofish-server/src/sorting.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Moves titles between libraries and suggests which library suits them.

//! Moving titles between libraries. A library is a set of root folders, so moving a title means
//! moving its folder into the other library's root folder (the folder keeps its name).
//! `suggestions` lists titles in a kind's default library whose TMDB facts route them to another
//! library ("Sort into libraries").

use crate::error::{AppResult, bad};
use crate::history;
use crate::libraries::{self, Library};
use crate::library::{MovieRow, SeriesRow};
use crate::state::AppState;
use crate::tmdb_details::Facts;
use anyhow::{Context, bail};
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Serialize, Clone)]
pub struct Move {
    pub media_type: String,
    pub id: i64,
    pub title: String,
    pub from_library: Option<String>,
    pub library_id: i64,
    pub to_library: String,
    pub path: String,
    pub new_path: String,
    /// A loose movie file in the root folder: it gets a folder of its own.
    pub file: Option<String>,
}

#[derive(Debug, Serialize, Default)]
pub struct Outcome {
    pub moved: usize,
    pub failed: Vec<Failure>,
}

#[derive(Debug, Serialize)]
pub struct Failure {
    pub title: String,
    pub error: String,
}

struct Title {
    id: i64,
    title: String,
    root_folder_id: i64,
    path: String,
    file_path: Option<String>,
    facts: Option<String>,
}

async fn titles(state: &AppState, kind: &str, ids: Option<&[i64]>) -> AppResult<Vec<Title>> {
    let mut out = Vec::new();
    if kind == "movie" {
        let rows: Vec<MovieRow> = sqlx::query_as("SELECT * FROM movies ORDER BY title").fetch_all(&state.db).await?;
        let facts: Vec<(i64, Option<String>)> = sqlx::query_as("SELECT id, facts FROM movies").fetch_all(&state.db).await?;
        for m in rows {
            out.push(Title {
                facts: facts.iter().find(|f| f.0 == m.id).and_then(|f| f.1.clone()),
                title: m.display(),
                id: m.id,
                root_folder_id: m.root_folder_id,
                path: m.path,
                file_path: m.file_path,
            });
        }
    } else {
        let rows: Vec<SeriesRow> = sqlx::query_as("SELECT * FROM series ORDER BY title").fetch_all(&state.db).await?;
        let facts: Vec<(i64, Option<String>)> = sqlx::query_as("SELECT id, facts FROM series").fetch_all(&state.db).await?;
        for s in rows {
            out.push(Title {
                facts: facts.iter().find(|f| f.0 == s.id).and_then(|f| f.1.clone()),
                title: s.title,
                id: s.id,
                root_folder_id: s.root_folder_id,
                path: s.path,
                file_path: None,
            });
        }
    }
    out.retain(|t| ids.is_none_or(|ids| ids.contains(&t.id)));
    Ok(out)
}

fn plan(kind: &str, t: &Title, libs: &[Library], to: &Library) -> AppResult<Move> {
    let root = to.root_folders.first().ok_or_else(|| bad(format!("{} has no root folder yet (Settings → Libraries)", to.name)))?;
    let from = libs.iter().find(|l| l.root_folders.iter().any(|r| r.id == t.root_folder_id));
    if from.is_some_and(|f| f.id == to.id) {
        return Err(bad(format!("{} is already in {}", t.title, to.name)));
    }
    let name = Path::new(&t.path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| t.title.clone());
    let new_path = Path::new(&root.path).join(&name).to_string_lossy().into_owned();
    // A movie file lying loose in the root folder (its folder doesn't exist): the file moves.
    let loose = t.file_path.as_ref().filter(|f| !f.starts_with(&format!("{}/", t.path))).cloned();
    Ok(Move {
        media_type: kind.to_string(),
        id: t.id,
        title: t.title.clone(),
        from_library: from.map(|f| f.name.clone()),
        library_id: to.id,
        to_library: to.name.clone(),
        path: t.path.clone(),
        new_path,
        file: loose,
    })
}

/// What moving one title to a library would do.
pub async fn plan_one(state: &AppState, kind: &str, id: i64, library_id: i64) -> AppResult<Move> {
    let libs = libraries::all(&state.db).await?;
    let to = libs.iter().find(|l| l.id == library_id && l.kind == kind).ok_or_else(|| bad("no such library for this kind of title"))?;
    let t = titles(state, kind, Some(&[id])).await?.into_iter().next().ok_or(crate::error::AppError::NotFound)?;
    plan(kind, &t, &libs, to)
}

/// Titles in the kind's default library that their TMDB facts route to another library, and how
/// many titles haven't been looked up yet.
pub async fn suggestions(state: &AppState, kind: &str) -> AppResult<(Vec<Move>, usize)> {
    let libs = libraries::all(&state.db).await?;
    let mut out = Vec::new();
    let mut unknown = 0;
    for t in titles(state, kind, None).await? {
        let Some(current) = libs.iter().find(|l| l.root_folders.iter().any(|r| r.id == t.root_folder_id)) else { continue };
        if !current.is_default {
            continue; // placed on purpose
        }
        let Some(facts) = t.facts.as_deref().and_then(|f| serde_json::from_str::<Facts>(f).ok()) else {
            unknown += 1;
            continue;
        };
        if let Some(to) = libraries::route(&libs, kind, Some(&facts))
            && to.id != current.id
            && let Ok(m) = plan(kind, &t, &libs, to)
        {
            out.push(m);
        }
    }
    Ok((out, unknown))
}

/// Re-plan from the database (never trust the client's paths) and move each title.
pub async fn apply(state: &AppState, kind: &str, moves: &[(i64, i64)]) -> AppResult<Outcome> {
    let mut out = Outcome::default();
    for (id, library_id) in moves {
        let m = match plan_one(state, kind, *id, *library_id).await {
            Ok(m) => m,
            Err(e) => {
                out.failed.push(Failure { title: format!("#{id}"), error: e.to_string() });
                continue;
            }
        };
        match move_title(state, &m).await {
            Ok(()) => out.moved += 1,
            Err(e) => out.failed.push(Failure { title: m.title.clone(), error: format!("{e:#}") }),
        }
    }
    Ok(out)
}

async fn move_title(state: &AppState, m: &Move) -> anyhow::Result<()> {
    let _lock = crate::scan::LIBRARY_LOCK.lock().await;
    let column = if m.media_type == "movie" { "movie_id" } else { "series_id" };
    let busy: i64 =
        sqlx::query_scalar(&format!("SELECT COUNT(*) FROM downloads WHERE {column} = ? AND status = 'importing'")).bind(m.id).fetch_one(&state.db).await?;
    if busy > 0 {
        bail!("a download is being imported into it right now; try again in a minute");
    }
    let lib = libraries::get(&state.db, m.library_id).await.map_err(|e| anyhow::anyhow!("{e}"))?;
    let root = lib.root_folders.first().context("the library has no root folder")?;
    if tokio::fs::try_exists(&m.new_path).await.unwrap_or(false) {
        bail!("{} already exists", m.new_path);
    }
    let mut new_file: Option<String> = None;
    if tokio::fs::metadata(&m.path).await.is_ok_and(|x| x.is_dir()) {
        rename(Path::new(&m.path), Path::new(&m.new_path)).await?;
    } else if let Some(f) = &m.file
        && tokio::fs::try_exists(f).await.unwrap_or(false)
    {
        tokio::fs::create_dir_all(&m.new_path).await.with_context(|| format!("create {}", m.new_path))?;
        let dest = PathBuf::from(&m.new_path).join(Path::new(f).file_name().unwrap_or_default());
        rename(Path::new(f), &dest).await?;
        new_file = Some(dest.to_string_lossy().into_owned());
    }
    let moved = |p: &str| match p.strip_prefix(&m.path) {
        Some(rest) if rest.starts_with('/') => format!("{}{rest}", m.new_path),
        _ => p.to_string(),
    };
    if m.media_type == "movie" {
        let fp: Option<String> = sqlx::query_scalar("SELECT file_path FROM movies WHERE id = ?").bind(m.id).fetch_one(&state.db).await?;
        let fp = new_file.or_else(|| fp.map(|f| moved(&f)));
        sqlx::query("UPDATE movies SET root_folder_id = ?, path = ?, file_path = ? WHERE id = ?")
            .bind(root.id)
            .bind(&m.new_path)
            .bind(fp)
            .bind(m.id)
            .execute(&state.db)
            .await?;
    } else {
        sqlx::query("UPDATE series SET root_folder_id = ?, path = ? WHERE id = ?").bind(root.id).bind(&m.new_path).bind(m.id).execute(&state.db).await?;
        for (eid, fp) in sqlx::query_as::<_, (i64, String)>("SELECT id, file_path FROM episodes WHERE series_id = ? AND file_path IS NOT NULL")
            .bind(m.id)
            .fetch_all(&state.db)
            .await?
        {
            sqlx::query("UPDATE episodes SET file_path = ? WHERE id = ?").bind(moved(&fp)).bind(eid).execute(&state.db).await?;
        }
    }
    history::add(
        &state.db,
        history::Entry {
            event: "moved",
            media_type: Some(if m.media_type == "movie" { "movie" } else { "tv" }),
            movie_id: (m.media_type == "movie").then_some(m.id),
            series_id: (m.media_type == "tv").then_some(m.id),
            episode_id: None,
            title: m.title.clone(),
            message: format!("Moved to {}: {} → {}", m.to_library, m.path, m.new_path),
        },
    )
    .await;
    // Plex: the new library picks it up, the old one forgets it.
    crate::import::after_import(state, &m.media_type, &m.new_path).await;
    crate::import::after_import(state, &m.media_type, &m.path).await;
    Ok(())
}

async fn rename(from: &Path, to: &Path) -> anyhow::Result<()> {
    tokio::fs::rename(from, to).await.map_err(|e| {
        if e.raw_os_error() == Some(18) {
            // EXDEV: the libraries are on different disks or shares.
            anyhow::anyhow!("{} and {} are on different disks: Playfish can only move within one share", from.display(), to.display())
        } else {
            anyhow::anyhow!("move {} → {}: {e}", from.display(), to.display())
        }
    })
}
