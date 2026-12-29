// apps/playfish-server/src/local/scan.rs
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// The scan of Playfish's own library: what's in its folders, and what it is.

//! The scan of Playfish's own library: keeps its titles in step with the media folders. It runs
//! when Playfish starts, every couple of hours (network shares don't report changes made from
//! other machines), and when an admin asks or changes a library. Each run:
//! - forgets files gone from disk (a moved or replaced file keeps its title, and so everyone's
//!   place in it);
//! - adds what's new: a folder or loose video per movie, a folder per series, a folder per artist
//!   or album; movies and series are matched on TMDB (with a key), music goes by its tags;
//! - tries TMDB again, a day later, for titles it didn't find there.
//!
//! A folder that can't be read, or is empty while the library holds files from it, is skipped:
//! an unmounted share must never empty the library.

use super::Local;
use crate::db;
use anyhow::anyhow;
use futures::stream::{self, StreamExt};
use libfish_scan::disk::{self, DirEntry, Video};
use libfish_scan::music::{self, FileInfo, Layout};
use libfish_scan::names;
use libfish_scan::tmdb::{self, EpisodeInfo, TitleDetails, Tmdb};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// How deep to look for a movie's video inside its folder, a series' episodes, and the videos of
/// a folder of videos that aren't on TMDB (collections nest).
const MOVIE_DEPTH: usize = 3;
const SERIES_DEPTH: usize = 4;
const LOCAL_DEPTH: usize = 8;
/// Titles looked up on TMDB at the same time.
const AT_ONCE: usize = 6;
/// Audio files whose tags are read at the same time (shares answer faster in parallel).
const READ_AT_ONCE: usize = 8;
/// A title not found on TMDB is looked for again after this long.
const RETRY_AFTER: chrono::Duration = chrono::Duration::days(1);

static RUNNING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static LAST: Mutex<Option<Last>> = Mutex::new(None);

/// What a scan did.
#[derive(Debug, Default, Clone, Serialize)]
pub struct Report {
    pub added: usize,
    pub updated: usize,
    pub removed: usize,
    /// Titles found on TMDB this time that weren't before.
    pub matched: usize,
    /// Folders skipped, and why.
    pub problems: Vec<String>,
}

impl Report {
    pub fn summary(&self) -> String {
        let mut s = format!("{} added, {} updated, {} removed", self.added, self.updated, self.removed);
        if self.matched > 0 {
            s.push_str(&format!(", {} found on TMDB", self.matched));
        }
        if !self.problems.is_empty() {
            s.push_str(&format!(". Skipped: {}", self.problems.join("; ")));
        }
        s
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Last {
    pub at: String,
    pub report: Report,
}

/// Whether a scan is running.
pub fn running() -> bool {
    RUNNING.try_lock().is_err()
}

/// The last scan's report.
pub fn last() -> Option<Last> {
    LAST.lock().unwrap().clone()
}

struct Ctx<'a> {
    db: &'a sqlx::SqlitePool,
    /// None: no key, so nothing is looked up.
    tmdb: Option<Tmdb>,
    region: String,
}

struct Folder {
    id: i64,
    path: String,
    kind: String,
}

/// Scans every library's folders (one scan at a time: Err when one is running).
pub async fn run(local: &Local) -> anyhow::Result<Report> {
    let _running = RUNNING.try_lock().map_err(|_| anyhow!("a scan is running already"))?;
    let folders: Vec<(i64, String, String)> =
        sqlx::query_as("SELECT f.id, f.path, l.kind FROM media_folders f JOIN media_libraries l ON l.id = f.library_id ORDER BY l.position, f.id")
            .fetch_all(&local.db)
            .await?;
    let tmdb = local.tmdb().await;
    let ctx = Ctx { db: &local.db, tmdb: tmdb.has_key().then_some(tmdb), region: local.region().await };
    let mut r = Report::default();
    for (id, path, kind) in folders {
        let f = Folder { id, path, kind };
        let entries = match disk::list_dir(&f.path).await {
            Ok(e) => e,
            Err(e) => {
                r.problems.push(format!("{} ({e:#})", f.path));
                continue;
            }
        };
        let done = match f.kind.as_str() {
            "movie" => movies(&ctx, &f, &entries, &mut r).await,
            "tv" => series(&ctx, &f, &entries, &mut r).await,
            "music" => music_folder(&ctx, &f, &entries, &mut r).await,
            _ => Ok(()),
        };
        if let Err(e) = done {
            r.problems.push(format!("{} ({e:#})", f.path));
        }
    }
    if ctx.tmdb.is_some()
        && let Err(e) = retry_matches(&ctx, &mut r).await
    {
        r.problems.push(format!("TMDB ({e:#})"));
    }
    if r.added + r.updated + r.removed + r.matched > 0 || !r.problems.is_empty() {
        tracing::info!("library scan: {}", r.summary());
    }
    *LAST.lock().unwrap() = Some(Last { at: db::now(), report: r.clone() });
    Ok(r)
}

fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn stem(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

fn retry_from() -> String {
    db::from_now(-RETRY_AFTER)
}

/// What a movie or series is: from TMDB, or from its name.
#[derive(Debug, Default)]
struct Meta {
    title: String,
    year: Option<i64>,
    overview: String,
    poster: Option<String>,
    backdrop: Option<String>,
    status: Option<String>,
    tmdb_id: Option<i64>,
    imdb_id: Option<String>,
    facts: Option<String>,
    /// When TMDB was asked (None: it wasn't, or it failed: ask at the next scan).
    checked: Option<String>,
}

impl Meta {
    fn from_name(name: &str, checked: Option<String>) -> Meta {
        let g = names::identify(name);
        let title = if g.title.is_empty() { name.trim().to_string() } else { g.title };
        Meta { title, year: g.year, checked, ..Default::default() }
    }

    fn from_tmdb(d: TitleDetails, tv: bool, region: &str) -> Meta {
        let facts = serde_json::to_string(&d.facts(tv, region)).ok();
        Meta {
            year: tmdb::year_of(&d.release_date),
            overview: d.overview.clone().unwrap_or_default(),
            poster: tmdb::poster(&d.poster_path),
            backdrop: tmdb::backdrop(&d.backdrop_path),
            status: Some(tmdb::series_status(d.status.as_deref()).to_string()),
            tmdb_id: Some(d.id),
            imdb_id: d.imdb(),
            facts,
            checked: Some(db::now()),
            title: d.title,
        }
    }
}

/// A movie's details from TMDB by its folder's (or file's) name and its video's.
async fn movie_meta(ctx: &Ctx<'_>, name: &str, video: &Path) -> Meta {
    let Some(t) = &ctx.tmdb else { return Meta::from_name(name, None) };
    let found = names::match_movie(t, name, video).await;
    meta_of(ctx, t, found, name, false).await
}

async fn series_meta(ctx: &Ctx<'_>, name: &str) -> Meta {
    let Some(t) = &ctx.tmdb else { return Meta::from_name(name, None) };
    let found = names::find_on_tmdb(t, &names::identify(name), "tv").await;
    meta_of(ctx, t, found, name, true).await
}

async fn meta_of(ctx: &Ctx<'_>, t: &Tmdb, found: anyhow::Result<Option<i64>>, name: &str, tv: bool) -> Meta {
    let details = match found {
        Ok(Some(id)) if tv => t.tv_summary(id).await,
        Ok(Some(id)) => t.movie_summary(id).await,
        Ok(None) => return Meta::from_name(name, Some(db::now())),
        Err(e) => Err(e),
    };
    match details {
        Ok(d) => Meta::from_tmdb(d, tv, &ctx.region),
        Err(e) => {
            tracing::debug!("TMDB, for {name}: {e:#}");
            Meta::from_name(name, None)
        }
    }
}

// ------------------------------------------------------------------ movies

/// Something new in a movie folder.
enum NewMovie {
    /// A folder: its videos (without extras), and the extras-looking ones when there are none.
    Folder { name: String, dir: String, videos: Vec<Video>, others: Vec<Video> },
    /// A video: loose in the folder, or a new one in a folder of videos.
    Video { name: String, video: Video },
}

/// A movie to add: its path (its folder, or the video), its video, and what it is.
struct Adding {
    path: String,
    video: Video,
    meta: Meta,
}

async fn resolve(ctx: &Ctx<'_>, n: NewMovie) -> Vec<Adding> {
    let each = |videos: Vec<Video>, folder_name: &str| {
        let one = videos.len() == 1;
        videos
            .into_iter()
            .map(|v| {
                let name = if one { folder_name.to_string() } else { stem(&v.path) };
                // (Not on TMDB as a whole: looked up again by its own name tomorrow.)
                Adding { path: path_str(&v.path), meta: Meta::from_name(&name, Some(db::now())), video: v }
            })
            .collect::<Vec<_>>()
    };
    match n {
        NewMovie::Video { name, video } => {
            let meta = movie_meta(ctx, &name, &video.path).await;
            vec![Adding { path: path_str(&video.path), video, meta }]
        }
        NewMovie::Folder { name, dir, mut videos, others } => {
            if videos.is_empty() {
                return each(others, &name);
            }
            videos.sort_by_key(|v| std::cmp::Reverse(v.size));
            let meta = movie_meta(ctx, &name, &videos[0].path).await;
            // One video, or a movie TMDB knows (its biggest video), or without TMDB a folder named
            // "Title (Year)": one movie. Else a folder of videos: each is one.
            let named = ctx.tmdb.is_none() && meta.year.is_some();
            if videos.len() == 1 || meta.tmdb_id.is_some() || named {
                let video = videos.swap_remove(0);
                vec![Adding { path: dir, video, meta }]
            } else {
                each(videos, &name)
            }
        }
    }
}

async fn best_video(dir: &str) -> Option<Video> {
    disk::videos_in(Path::new(dir), MOVIE_DEPTH).await.into_iter().max_by_key(|v| v.size)
}

async fn movies(ctx: &Ctx<'_>, f: &Folder, entries: &[DirEntry], r: &mut Report) -> anyhow::Result<()> {
    let known: Vec<(i64, String, String)> =
        sqlx::query_as("SELECT id, path, file_path FROM media_movies WHERE folder_id = ?").bind(f.id).fetch_all(ctx.db).await?;
    if entries.is_empty() && !known.is_empty() {
        r.problems.push(format!("{} is empty: is the share mounted?", f.path));
        return Ok(());
    }
    // Files gone: another video in the movie's folder replaces it, else the movie goes.
    let mut gone = vec![];
    for (id, path, file) in &known {
        if !disk::gone(file).await {
            continue;
        }
        if path != file
            && !disk::gone(path).await
            && let Some(v) = best_video(path).await
        {
            set_movie_file(ctx, *id, &v).await?;
            r.updated += 1;
            continue;
        }
        gone.push(*id);
    }
    if !gone.is_empty() && disk::folder_ok(&f.path).await {
        for id in &gone {
            sqlx::query("DELETE FROM media_movies WHERE id = ?").bind(id).execute(ctx.db).await?;
        }
        r.removed += gone.len();
    }

    let known: Vec<(String, String)> = sqlx::query_as("SELECT path, file_path FROM media_movies WHERE folder_id = ?").bind(f.id).fetch_all(ctx.db).await?;
    let titled: HashSet<String> = known.iter().filter(|(p, file)| p != file).map(|(p, _)| disk::norm(p)).collect();
    let files: HashSet<&str> = known.iter().map(|(_, file)| file.as_str()).collect();
    let mut todo = vec![];
    for e in entries {
        let key = path_str(&e.path);
        if !e.is_dir {
            if disk::is_video(&e.path) && !files.contains(key.as_str()) {
                let size = tokio::fs::metadata(&e.path).await.map(|m| m.len()).unwrap_or(0);
                todo.push(NewMovie::Video { name: stem(&e.path), video: Video { path: e.path.clone(), size } });
            }
            continue;
        }
        if titled.contains(&disk::norm(&key)) {
            continue;
        }
        if files.iter().any(|file| disk::under(file, &key)) {
            // A folder of videos already here: its new videos.
            for v in disk::videos_under(&e.path, LOCAL_DEPTH, true).await {
                if !files.contains(path_str(&v.path).as_str()) {
                    todo.push(NewMovie::Video { name: stem(&v.path), video: v });
                }
            }
            continue;
        }
        let videos = disk::videos_in(&e.path, MOVIE_DEPTH).await;
        let others = if videos.is_empty() { disk::videos_under(&e.path, LOCAL_DEPTH, true).await } else { vec![] };
        if !videos.is_empty() || !others.is_empty() {
            todo.push(NewMovie::Folder { name: e.name.clone(), dir: key, videos, others });
        }
    }
    let adding: Vec<Vec<Adding>> = stream::iter(todo).map(|n| resolve(ctx, n)).buffer_unordered(AT_ONCE).collect().await;
    for a in adding.into_iter().flatten() {
        add_movie(ctx, f.id, a).await?;
        r.added += 1;
    }
    Ok(())
}

async fn set_movie_file(ctx: &Ctx<'_>, id: i64, v: &Video) -> sqlx::Result<()> {
    sqlx::query("UPDATE media_movies SET file_path = ?, file_size = ?, file_quality = ? WHERE id = ?")
        .bind(path_str(&v.path))
        .bind(v.size as i64)
        .bind(disk::quality_of(&v.path).id)
        .bind(id)
        .execute(ctx.db)
        .await?;
    Ok(())
}

async fn add_movie(ctx: &Ctx<'_>, folder_id: i64, a: Adding) -> sqlx::Result<()> {
    let m = a.meta;
    let id = sqlx::query(
        "INSERT INTO media_movies (folder_id, path, file_path, file_size, file_quality, title, year, overview, poster_url, backdrop_url, tmdb_id, imdb_id, facts,
                                   tmdb_checked_at, added_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (file_path) DO NOTHING",
    )
    .bind(folder_id)
    .bind(&a.path)
    .bind(path_str(&a.video.path))
    .bind(a.video.size as i64)
    .bind(disk::quality_of(&a.video.path).id)
    .bind(&m.title)
    .bind(m.year)
    .bind(&m.overview)
    .bind(&m.poster)
    .bind(&m.backdrop)
    .bind(m.tmdb_id)
    .bind(&m.imdb_id)
    .bind(&m.facts)
    .bind(&m.checked)
    .bind(db::now())
    .execute(ctx.db)
    .await?
    .last_insert_rowid();
    if m.poster.is_none() {
        // Its picture: a frame from the video, made when it's first shown.
        let frame = format!("/api/movies/{id}/frame");
        sqlx::query("UPDATE media_movies SET poster_url = ?, backdrop_url = COALESCE(backdrop_url, ?) WHERE id = ?")
            .bind(&frame)
            .bind(&frame)
            .bind(id)
            .execute(ctx.db)
            .await?;
    }
    Ok(())
}

// ------------------------------------------------------------------ series

async fn series(ctx: &Ctx<'_>, f: &Folder, entries: &[DirEntry], r: &mut Report) -> anyhow::Result<()> {
    let known: Vec<(i64, String, Option<i64>)> =
        sqlx::query_as("SELECT id, path, tmdb_id FROM media_series WHERE folder_id = ?").bind(f.id).fetch_all(ctx.db).await?;
    if entries.is_empty() && !known.is_empty() {
        r.problems.push(format!("{} is empty: is the share mounted?", f.path));
        return Ok(());
    }
    let mut gone = vec![];
    for (id, path, tmdb_id) in &known {
        if disk::gone(path).await {
            gone.push(*id);
        } else {
            sync_episodes(ctx, *id, path, *tmdb_id, r).await?;
        }
    }
    if !gone.is_empty() && disk::folder_ok(&f.path).await {
        for id in &gone {
            sqlx::query("DELETE FROM media_series WHERE id = ?").bind(id).execute(ctx.db).await?;
        }
        r.removed += gone.len();
    }
    let dirs: HashSet<String> = known.iter().map(|(_, p, _)| disk::norm(p)).collect();
    let mut new = vec![];
    for e in entries.iter().filter(|e| e.is_dir && !dirs.contains(&disk::norm(&path_str(&e.path)))) {
        let videos = disk::videos_in(&e.path, SERIES_DEPTH).await;
        // (A folder with no numbered episodes isn't a series.)
        if videos.iter().any(|v| names::episode_of(&v.path).is_some()) {
            new.push(e.clone());
        }
    }
    let found: Vec<(DirEntry, Meta)> =
        stream::iter(new).map(|e| async move { (e.clone(), series_meta(ctx, &e.name).await) }).buffer_unordered(AT_ONCE).collect().await;
    for (e, m) in found {
        let path = path_str(&e.path);
        let id = sqlx::query(
            "INSERT INTO media_series (folder_id, path, title, year, overview, poster_url, backdrop_url, status, tmdb_id, facts, tmdb_checked_at, added_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(f.id)
        .bind(&path)
        .bind(&m.title)
        .bind(m.year)
        .bind(&m.overview)
        .bind(&m.poster)
        .bind(&m.backdrop)
        .bind(m.status.as_deref().unwrap_or("unknown"))
        .bind(m.tmdb_id)
        .bind(&m.facts)
        .bind(&m.checked)
        .bind(db::now())
        .execute(ctx.db)
        .await?
        .last_insert_rowid();
        if m.poster.is_none() {
            let frame = format!("/api/series/{id}/frame");
            sqlx::query("UPDATE media_series SET poster_url = ?, backdrop_url = COALESCE(backdrop_url, ?) WHERE id = ?")
                .bind(&frame)
                .bind(&frame)
                .bind(id)
                .execute(ctx.db)
                .await?;
        }
        r.added += 1;
        sync_episodes(ctx, id, &path, m.tmdb_id, r).await?;
    }
    Ok(())
}

/// TMDB's episodes of a season (none without a key, or when it fails).
async fn season_info(ctx: &Ctx<'_>, tmdb_id: Option<i64>, season: i64) -> HashMap<i64, EpisodeInfo> {
    let (Some(t), Some(id)) = (&ctx.tmdb, tmdb_id) else { return HashMap::new() };
    match t.season(id, season).await {
        Ok(s) => s.episodes.into_iter().map(|e| (e.episode_number, e)).collect(),
        Err(e) => {
            tracing::debug!("TMDB season {season} of {id}: {e:#}");
            HashMap::new()
        }
    }
}

/// A series' episodes in step with its folder: new files added, replaced ones swapped, gone ones dropped.
async fn sync_episodes(ctx: &Ctx<'_>, series_id: i64, path: &str, tmdb_id: Option<i64>, r: &mut Report) -> anyhow::Result<()> {
    let mut on_disk: BTreeMap<(i64, i64), Video> = BTreeMap::new();
    for v in disk::videos_in(Path::new(path), SERIES_DEPTH).await {
        if let Some((season, eps)) = names::episode_of(&v.path) {
            for e in eps {
                on_disk.entry((season, e)).or_insert_with(|| v.clone());
            }
        }
    }
    let known: Vec<(i64, i64, i64, String)> =
        sqlx::query_as("SELECT id, season, episode, file_path FROM media_episodes WHERE series_id = ?").bind(series_id).fetch_all(ctx.db).await?;
    let mut gone = vec![];
    for (id, season, episode, file) in &known {
        match on_disk.get(&(*season, *episode)) {
            Some(v) if path_str(&v.path) != *file => {
                if disk::gone(file).await {
                    sqlx::query("UPDATE media_episodes SET file_path = ?, file_size = ?, file_quality = ? WHERE id = ?")
                        .bind(path_str(&v.path))
                        .bind(v.size as i64)
                        .bind(disk::quality_of(&v.path).id)
                        .bind(id)
                        .execute(ctx.db)
                        .await?;
                    r.updated += 1;
                }
            }
            Some(_) => {}
            None => {
                if disk::gone(file).await {
                    gone.push(*id);
                }
            }
        }
    }
    if !gone.is_empty() && disk::folder_ok(path).await {
        for id in &gone {
            sqlx::query("DELETE FROM media_episodes WHERE id = ?").bind(id).execute(ctx.db).await?;
        }
        r.removed += gone.len();
    }
    let have: HashSet<(i64, i64)> = known.iter().map(|(_, s, e, _)| (*s, *e)).collect();
    let mut seasons: HashMap<i64, HashMap<i64, EpisodeInfo>> = HashMap::new();
    for ((season, episode), v) in on_disk.iter().filter(|(k, _)| !have.contains(k)) {
        if let std::collections::hash_map::Entry::Vacant(e) = seasons.entry(*season) {
            e.insert(season_info(ctx, tmdb_id, *season).await);
        }
        let info = seasons.get(season).and_then(|s| s.get(episode));
        sqlx::query(
            "INSERT INTO media_episodes (series_id, season, episode, title, overview, air_date, still_url, file_path, file_size, file_quality, added_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(series_id)
        .bind(season)
        .bind(episode)
        .bind(
            info.and_then(|i| i.name.clone())
                .filter(|n| !n.is_empty())
                .or_else(|| names::episode_title(&v.path))
                .unwrap_or_else(|| format!("Episode {episode}")),
        )
        .bind(info.and_then(|i| i.overview.clone()).unwrap_or_default())
        .bind(info.and_then(|i| i.air_date.clone()))
        .bind(info.and_then(|i| tmdb::still(&i.still_path)))
        .bind(path_str(&v.path))
        .bind(v.size as i64)
        .bind(disk::quality_of(&v.path).id)
        .bind(db::now())
        .execute(ctx.db)
        .await?;
        r.added += 1;
    }
    Ok(())
}

/// Episode titles, descriptions and pictures from TMDB, for a series just found there.
async fn fill_episodes(ctx: &Ctx<'_>, series_id: i64, tmdb_id: i64) -> anyhow::Result<()> {
    let eps: Vec<(i64, i64, i64)> =
        sqlx::query_as("SELECT id, season, episode FROM media_episodes WHERE series_id = ?").bind(series_id).fetch_all(ctx.db).await?;
    let mut seasons: HashMap<i64, HashMap<i64, EpisodeInfo>> = HashMap::new();
    for (id, season, episode) in eps {
        if let std::collections::hash_map::Entry::Vacant(e) = seasons.entry(season) {
            e.insert(season_info(ctx, Some(tmdb_id), season).await);
        }
        let Some(i) = seasons.get(&season).and_then(|s| s.get(&episode)) else { continue };
        sqlx::query("UPDATE media_episodes SET title = COALESCE(NULLIF(?, ''), title), overview = ?, air_date = ?, still_url = ? WHERE id = ?")
            .bind(i.name.clone().unwrap_or_default())
            .bind(i.overview.clone().unwrap_or_default())
            .bind(&i.air_date)
            .bind(tmdb::still(&i.still_path))
            .bind(id)
            .execute(ctx.db)
            .await?;
    }
    Ok(())
}

// ------------------------------------------------------------------ TMDB, again

/// Titles not found on TMDB (or not looked up: no key then, or TMDB failed), looked up again.
async fn retry_matches(ctx: &Ctx<'_>, r: &mut Report) -> anyhow::Result<()> {
    let since = retry_from();
    let movies: Vec<(i64, String, String)> =
        sqlx::query_as("SELECT id, path, file_path FROM media_movies WHERE tmdb_id IS NULL AND (tmdb_checked_at IS NULL OR tmdb_checked_at < ?) LIMIT 500")
            .bind(&since)
            .fetch_all(ctx.db)
            .await?;
    let found: Vec<(i64, Meta)> = stream::iter(movies)
        .map(|(id, path, file)| async move {
            let name = if path == file { stem(Path::new(&file)) } else { disk::file_name(Path::new(&path)) };
            (id, movie_meta(ctx, &name, Path::new(&file)).await)
        })
        .buffer_unordered(AT_ONCE)
        .collect()
        .await;
    for (id, m) in found {
        if m.tmdb_id.is_some() {
            r.matched += 1;
            sqlx::query(
                "UPDATE media_movies SET title = ?, year = ?, overview = ?, poster_url = ?, backdrop_url = ?, tmdb_id = ?, imdb_id = ?, facts = ?, tmdb_checked_at = ? WHERE id = ?",
            )
            .bind(&m.title)
            .bind(m.year)
            .bind(&m.overview)
            .bind(&m.poster)
            .bind(&m.backdrop)
            .bind(m.tmdb_id)
            .bind(&m.imdb_id)
            .bind(&m.facts)
            .bind(&m.checked)
            .bind(id)
            .execute(ctx.db)
            .await?;
        } else {
            sqlx::query("UPDATE media_movies SET tmdb_checked_at = ? WHERE id = ?").bind(&m.checked).bind(id).execute(ctx.db).await?;
        }
    }
    let series: Vec<(i64, String)> =
        sqlx::query_as("SELECT id, path FROM media_series WHERE tmdb_id IS NULL AND (tmdb_checked_at IS NULL OR tmdb_checked_at < ?) LIMIT 200")
            .bind(&since)
            .fetch_all(ctx.db)
            .await?;
    for (id, path) in series {
        let m = series_meta(ctx, &disk::file_name(Path::new(&path))).await;
        match m.tmdb_id {
            Some(tmdb_id) => {
                r.matched += 1;
                sqlx::query(
                    "UPDATE media_series SET title = ?, year = ?, overview = ?, poster_url = ?, backdrop_url = ?, status = ?, tmdb_id = ?, facts = ?, tmdb_checked_at = ?
                     WHERE id = ?",
                )
                .bind(&m.title)
                .bind(m.year)
                .bind(&m.overview)
                .bind(&m.poster)
                .bind(&m.backdrop)
                .bind(m.status.as_deref().unwrap_or("unknown"))
                .bind(tmdb_id)
                .bind(&m.facts)
                .bind(&m.checked)
                .bind(id)
                .execute(ctx.db)
                .await?;
                fill_episodes(ctx, id, tmdb_id).await?;
            }
            None => {
                sqlx::query("UPDATE media_series SET tmdb_checked_at = ? WHERE id = ?").bind(&m.checked).bind(id).execute(ctx.db).await?;
            }
        }
    }
    Ok(())
}

// ------------------------------------------------------------------ music

/// A track's title from its file name when its tags have none: "03 - Airbag.flac" → "Airbag".
fn title_from_name(p: &Path) -> String {
    let s = stem(p);
    let t = s.trim_start_matches(|c: char| c.is_ascii_digit()).trim_start_matches([' ', '.', '-', '_', ')']);
    if t.is_empty() { s } else { t.to_string() }
}

async fn read_tags(files: Vec<(PathBuf, u64)>) -> Vec<FileInfo> {
    stream::iter(files)
        .map(|(p, size)| async move { tokio::task::spawn_blocking(move || music::read_file(&p, size)).await.ok() })
        .buffer_unordered(READ_AT_ONCE)
        .filter_map(|i| async move { i })
        .collect()
        .await
}

/// The artist an album folder is by: its artist folder's name, else what most of its files' tags
/// say, else the "Artist" of an "Artist - Album" folder name.
fn artist_of(artist_folder: Option<&str>, album_folder: &str, infos: &[FileInfo]) -> String {
    if let Some(a) = artist_folder {
        return a.to_string();
    }
    if let Some(a) = music::most_common(infos.iter().map(|i| i.album_artist.clone())) {
        return a;
    }
    match album_folder.split_once(" - ") {
        Some((a, _)) if !a.trim().is_empty() => a.trim().to_string(),
        _ => "Unknown artist".into(),
    }
}

async fn music_folder(ctx: &Ctx<'_>, f: &Folder, entries: &[DirEntry], r: &mut Report) -> anyhow::Result<()> {
    let known: Vec<(i64, String, i64, i64)> = sqlx::query_as(
        "SELECT t.id, t.file_path, t.file_size, t.file_mtime FROM media_tracks t JOIN media_albums b ON b.id = t.album_id JOIN media_artists a ON a.id = b.artist_id
         WHERE a.folder_id = ?",
    )
    .bind(f.id)
    .fetch_all(ctx.db)
    .await?;
    if entries.is_empty() && !known.is_empty() {
        r.problems.push(format!("{} is empty: is the share mounted?", f.path));
        return Ok(());
    }
    let known: HashMap<String, (i64, i64, i64)> = known.into_iter().map(|(id, p, size, mtime)| (p, (id, size, mtime))).collect();
    let tops: Vec<PathBuf> = entries.iter().filter(|e| e.is_dir).map(|e| e.path.clone()).collect();
    let laid_out: Vec<(PathBuf, Layout)> = tokio::task::spawn_blocking(move || tops.into_iter().map(|t| (t.clone(), music::layout(&t))).collect()).await?;
    let mut seen: HashSet<String> = HashSet::new();
    for (top, layout) in laid_out {
        let top_name = disk::file_name(&top);
        let (artist_folder, groups) = match layout {
            Layout::Artist(groups) => (Some(top_name.as_str()), groups),
            Layout::Album(g) => (None, vec![g]),
        };
        for g in groups.into_iter().filter(|g| !g.files.is_empty()) {
            let dir = path_str(&g.dir);
            for (p, ..) in &g.files {
                seen.insert(path_str(p));
            }
            let album: Option<i64> = sqlx::query_scalar("SELECT id FROM media_albums WHERE dir = ?").bind(&dir).fetch_optional(ctx.db).await?;
            let changed: Vec<(PathBuf, u64)> = g
                .files
                .iter()
                .filter(|(p, size, mtime)| album.is_none() || known.get(&path_str(p)).is_none_or(|k| k.1 != *size as i64 || k.2 != *mtime))
                .map(|(p, size, _)| (p.clone(), *size))
                .collect();
            if changed.is_empty() {
                continue;
            }
            let infos = read_tags(changed).await;
            let album_id = match album {
                Some(id) => id,
                None => {
                    let artist = artist_of(artist_folder, &g.name, &infos);
                    let folder_name = if g.name.is_empty() { top_name.clone() } else { g.name.clone() };
                    let (from_folder, year) = music::album_from_folder(&folder_name, &artist);
                    let title = if g.name.is_empty() && artist_folder.is_some() {
                        music::most_common(infos.iter().map(|i| i.album.clone())).unwrap_or_else(|| "Other tracks".into())
                    } else {
                        music::most_common(infos.iter().map(|i| i.album.clone())).unwrap_or(from_folder)
                    };
                    let artist_path = if artist_folder.is_some() { path_str(&top) } else { dir.clone() };
                    let artist_id = artist_id(ctx, f.id, &artist, &artist_path).await?;
                    r.added += 1;
                    sqlx::query("INSERT INTO media_albums (artist_id, dir, title, year, added_at) VALUES (?, ?, ?, ?, ?)")
                        .bind(artist_id)
                        .bind(&dir)
                        .bind(&title)
                        .bind(year)
                        .bind(db::now())
                        .execute(ctx.db)
                        .await?
                        .last_insert_rowid()
                }
            };
            let mtimes: HashMap<String, i64> = g.files.iter().map(|(p, _, m)| (path_str(p), *m)).collect();
            for i in infos {
                let path = path_str(&i.path);
                let title = i.title.clone().unwrap_or_else(|| title_from_name(&i.path));
                let q = i.quality.map(|q| q.id).unwrap_or("audio-unknown");
                let mtime = mtimes.get(&path).copied().unwrap_or(0);
                sqlx::query(
                    "INSERT INTO media_tracks (album_id, disc, number, title, duration_ms, file_path, file_size, file_mtime, file_quality, added_at)
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                     ON CONFLICT (file_path) DO UPDATE SET album_id = excluded.album_id, disc = excluded.disc, number = excluded.number, title = excluded.title,
                        duration_ms = excluded.duration_ms, file_size = excluded.file_size, file_mtime = excluded.file_mtime, file_quality = excluded.file_quality",
                )
                .bind(album_id)
                .bind(i.disc.unwrap_or(1))
                .bind(i.number.unwrap_or(0))
                .bind(&title)
                .bind(i.duration_ms)
                .bind(&path)
                .bind(i.size as i64)
                .bind(mtime)
                .bind(q)
                .bind(db::now())
                .execute(ctx.db)
                .await?;
                if known.contains_key(&path) {
                    r.updated += 1;
                }
            }
        }
    }
    // Files gone from disk (only when the folder is clearly there).
    let mut gone = vec![];
    for (path, (id, ..)) in known.iter().filter(|(p, _)| !seen.contains(*p)) {
        if disk::gone(path).await {
            gone.push(*id);
        }
    }
    if !gone.is_empty() && disk::folder_ok(&f.path).await {
        for id in &gone {
            sqlx::query("DELETE FROM media_tracks WHERE id = ?").bind(id).execute(ctx.db).await?;
        }
        r.removed += gone.len();
    }
    // Albums and artists with nothing left.
    sqlx::query("DELETE FROM media_albums WHERE NOT EXISTS (SELECT 1 FROM media_tracks t WHERE t.album_id = media_albums.id)").execute(ctx.db).await?;
    sqlx::query("DELETE FROM media_artists WHERE NOT EXISTS (SELECT 1 FROM media_albums b WHERE b.artist_id = media_artists.id)").execute(ctx.db).await?;
    Ok(())
}

/// The artist of this name in this folder (made the first time).
async fn artist_id(ctx: &Ctx<'_>, folder_id: i64, name: &str, path: &str) -> sqlx::Result<i64> {
    let key = music::words(name).concat();
    let key = if key.is_empty() { name.to_lowercase() } else { key };
    if let Some(id) =
        sqlx::query_scalar("SELECT id FROM media_artists WHERE folder_id = ? AND name_key = ?").bind(folder_id).bind(&key).fetch_optional(ctx.db).await?
    {
        return Ok(id);
    }
    Ok(sqlx::query("INSERT INTO media_artists (folder_id, name, name_key, path, added_at) VALUES (?, ?, ?, ?, ?)")
        .bind(folder_id)
        .bind(name)
        .bind(&key)
        .bind(path)
        .bind(db::now())
        .execute(ctx.db)
        .await?
        .last_insert_rowid())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn track_titles_from_names() {
        assert_eq!(title_from_name(Path::new("/m/A/03 - Airbag.flac")), "Airbag");
        assert_eq!(title_from_name(Path::new("/m/A/1979.mp3")), "1979");
        assert_eq!(artist_of(None, "Björk - Homogenic", &[]), "Björk");
        assert_eq!(artist_of(Some("Radiohead"), "Kid A", &[]), "Radiohead");
    }

    /// A scan of a small library without TMDB: movies, a series and an album, then changes.
    #[tokio::test]
    async fn scans_folders() {
        let root = std::env::temp_dir().join(format!("playfish-scan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mk = |p: &str| {
            let p = root.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"x").unwrap();
        };
        mk("movies/Heat (1995)/Heat (1995) Bluray-1080p.mkv");
        mk("movies/Loose.Movie.2001.720p.mkv");
        mk("movies/Home Videos/Beach.mp4");
        mk("movies/Home Videos/Party.mp4");
        mk("tv/Show/Season 1/Show - S01E01.mkv");
        mk("tv/Show/Season 1/Show - S01E02.mkv");
        mk("tv/Not a show/readme.txt");
        mk("music/Radiohead/OK Computer (1997)/01 - Airbag.mp3");
        mk("music/Radiohead/OK Computer (1997)/02 - Paranoid Android.mp3");
        let config = root.join("config");
        let db = crate::db::connect(&config).await.unwrap();
        let local = Local::new(db.clone(), &config);
        for (name, kind) in [("Movies", "movie"), ("Series", "tv"), ("Music", "music")] {
            let path = root.join(match kind {
                "movie" => "movies",
                "tv" => "tv",
                _ => "music",
            });
            super::super::save_library(&db, &super::super::MediaLibrary { id: 0, name: name.into(), kind: kind.into(), folders: vec![path_str(&path)] })
                .await
                .unwrap();
        }
        // (No TMDB key: titles go by their names.)
        let r = run(&local).await.unwrap();
        assert!(r.problems.is_empty(), "{:?}", r.problems);
        let mut titles: Vec<String> = local.movies().await.unwrap().into_iter().map(|m| m.title).collect();
        titles.sort();
        assert_eq!(titles, vec!["Beach", "Heat", "Loose Movie", "Party"]);
        let heat = local.movies().await.unwrap().into_iter().find(|m| m.title == "Heat").unwrap();
        assert_eq!((heat.year, heat.file.as_ref().unwrap().quality.id.as_str()), (Some(1995), "bluray-1080p"));
        assert_eq!(heat.poster_url, Some(format!("/api/movies/{}/frame", heat.id)));
        let series = local.series().await.unwrap();
        assert_eq!((series.len(), series[0].title.as_str(), series[0].episode_count), (1, "Show", 2));
        let artists = local.artists().await.unwrap();
        assert_eq!((artists.len(), artists[0].name.as_str(), artists[0].track_file_count), (1, "Radiohead", 2));
        let detail = local.artist(artists[0].id).await.unwrap();
        assert_eq!((detail.albums[0].title.as_str(), detail.albums[0].year), ("OK Computer", Some(1997)));
        let album = local.album(detail.albums[0].id).await.unwrap();
        assert_eq!(album.tracks.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(), vec!["Airbag", "Paranoid Android"]);

        // A replaced file keeps its movie; a deleted episode goes; a new one comes.
        std::fs::remove_file(root.join("movies/Heat (1995)/Heat (1995) Bluray-1080p.mkv")).unwrap();
        mk("movies/Heat (1995)/Heat (1995) Remux-2160p.mkv");
        std::fs::remove_file(root.join("tv/Show/Season 1/Show - S01E02.mkv")).unwrap();
        mk("tv/Show/Season 2/Show - S02E01.mkv");
        let r = run(&local).await.unwrap();
        assert_eq!((r.added, r.updated, r.removed), (1, 1, 1), "{r:?}");
        let again = local.movie(heat.id).await.unwrap();
        assert_eq!(again.file.unwrap().quality.id, "remux-2160p");
        let d = local.series_detail(series[0].id).await.unwrap();
        assert_eq!(d.seasons.iter().map(|s| (s.season, s.episodes.len())).collect::<Vec<_>>(), vec![(1, 1), (2, 1)]);

        // A share that's gone (the folder empty) changes nothing.
        let moved = root.join("movies-away");
        std::fs::rename(root.join("movies"), &moved).unwrap();
        std::fs::create_dir_all(root.join("movies")).unwrap();
        let r = run(&local).await.unwrap();
        assert_eq!(r.removed, 0);
        assert_eq!(local.movies().await.unwrap().len(), 4);
        db.close().await;
        let _ = std::fs::remove_dir_all(&root);
    }
}
