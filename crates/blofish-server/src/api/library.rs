// crates/blofish-server/src/api/library.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// API routes for movies, series, episodes and wanted lists.

//! Movies, series, episodes and wanted lists.

use super::{Page, PageQuery};
use crate::auth::{Admin, CurrentUser};
use crate::error::{AppError, AppResult, bad};
use crate::history;
use crate::indexers::Release;
use crate::library::{self, AddOptions, AddSeriesOptions, Episode, MonitorMode, Movie, Series, SeriesDetail};
use crate::quality;
use crate::search::{self, Source, TvScope};
use crate::state::AppState;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/movies", get(list_movies).post(add_movie))
        .route("/movies/{id}", get(get_movie).put(update_movie).delete(delete_movie))
        .route("/movies/{id}/trailer", get(movie_trailer))
        .route("/movies/{id}/frame", get(movie_frame))
        .route("/movies/{id}/search", post(search_movie))
        .route("/movies/{id}/releases", get(movie_releases))
        .route("/series", get(list_series).post(add_series))
        .route("/series/{id}", get(get_series).put(update_series).delete(delete_series))
        .route("/series/{id}/trailer", get(series_trailer))
        .route("/series/{id}/refresh", post(refresh_series))
        .route("/series/{id}/seasons/{season}", put(monitor_season))
        .route("/series/{id}/search", post(search_series))
        .route("/series/{id}/seasons/{season}/search", post(search_season))
        .route("/series/{id}/releases", get(series_releases))
        .route("/episodes/{id}", get(get_episode).put(update_episode))
        .route("/episodes/{id}/search", post(search_episode))
        .route("/library/unmatched", get(unmatched))
        .route("/movies/{id}/rename", get(rename_movie_preview).post(rename_movie))
        .route("/series/{id}/rename", get(rename_series_preview).post(rename_series))
        .route("/library/rename", get(rename_preview).post(rename_many))
        .route("/library/duplicates", get(duplicates_list))
        .route("/library/duplicates/delete", post(duplicates_delete))
        .route("/library/duplicates/keep", post(duplicates_keep))
        .route("/wanted/missing", get(wanted_missing))
        .route("/wanted/cutoff", get(wanted_cutoff))
}

fn spawn_search<F>(fut: F)
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    tokio::spawn(fut);
}

async fn remove_dir(path: &str) {
    if path.is_empty() || path == "/" {
        return;
    }
    if let Err(e) = tokio::fs::remove_dir_all(path).await
        && e.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!("delete {path}: {e}");
    }
}

#[derive(Deserialize)]
struct DeleteQ {
    delete_files: Option<bool>,
}

// ------------------------------------------------------------------ movies

async fn list_movies(State(s): State<AppState>, _a: Admin) -> AppResult<Json<Vec<Movie>>> {
    let rows: Vec<library::MovieRow> = sqlx::query_as("SELECT * FROM movies ORDER BY title COLLATE NOCASE").fetch_all(&s.db).await?;
    let dl = library::active_download_movie_ids(&s.db).await?;
    Ok(Json(rows.into_iter().map(|r| library::movie_api(r, &dl)).collect()))
}

/// A frame from a movie's video, as its picture when it isn't on TMDB (images::frame_response).
async fn movie_frame(
    State(s): State<AppState>,
    _u: CurrentUser,
    Path(id): Path<i64>,
    Query(q): Query<crate::images::WidthQ>,
) -> AppResult<axum::response::Response> {
    let m = library::movie_row(&s.db, id).await?;
    let file = m.file_path.ok_or(AppError::NotFound)?;
    let key = format!("movie-{id}-{}", m.file_size.unwrap_or(0));
    let w = s.settings().await.caches_images("movie").then_some(q.w);
    crate::images::frame_response(&key, std::path::PathBuf::from(file), w).await
}

/// The best trailer TMDB has for a movie (404: none).
async fn movie_trailer(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<Json<crate::tmdb::Trailer>> {
    let m = library::movie_row(&s.db, id).await?;
    s.tmdb().await.trailer("movie", m.tmdb_id.ok_or(AppError::NotFound)?).await.map_err(AppError::Internal)?.map(Json).ok_or(AppError::NotFound)
}

async fn series_trailer(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<Json<crate::tmdb::Trailer>> {
    let tmdb_id: i64 = sqlx::query_scalar("SELECT tmdb_id FROM series WHERE id = ?").bind(id).fetch_one(&s.db).await?;
    s.tmdb().await.trailer("tv", tmdb_id).await.map_err(AppError::Internal)?.map(Json).ok_or(AppError::NotFound)
}

async fn get_movie(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<Json<Movie>> {
    Ok(Json(library::movie(&s.db, id).await?))
}

#[derive(Deserialize)]
struct AddMovie {
    tmdb_id: i64,
    quality_profile_id: i64,
    root_folder_id: i64,
    #[serde(default = "yes")]
    monitored: bool,
    #[serde(default)]
    search_now: bool,
}
fn yes() -> bool {
    true
}

async fn add_movie(State(s): State<AppState>, _a: Admin, Json(b): Json<AddMovie>) -> AppResult<Json<Movie>> {
    let row = library::add_movie(
        &s,
        &AddOptions { tmdb_id: b.tmdb_id, quality_profile_id: b.quality_profile_id, root_folder_id: b.root_folder_id, monitored: b.monitored, path: None },
    )
    .await?;
    if b.search_now {
        let st = s.clone();
        let id = row.id;
        spawn_search(async move {
            if let Err(e) = search::search_movie(&st, id, Source::Auto).await {
                tracing::warn!("search after add: {e}");
            }
        });
    }
    Ok(Json(library::movie(&s.db, row.id).await?))
}

#[derive(Deserialize)]
struct UpdateItem {
    monitored: Option<bool>,
    quality_profile_id: Option<i64>,
}

async fn update_movie(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>, Json(b): Json<UpdateItem>) -> AppResult<Json<Movie>> {
    library::movie_row(&s.db, id).await?;
    library::adopt(&s.db, "movie", id).await?;
    if let Some(m) = b.monitored {
        sqlx::query("UPDATE movies SET monitored = ? WHERE id = ?").bind(m).bind(id).execute(&s.db).await?;
    }
    if let Some(p) = b.quality_profile_id {
        library::video_profile(&s.db, p).await?;
        sqlx::query("UPDATE movies SET quality_profile_id = ? WHERE id = ?").bind(p).bind(id).execute(&s.db).await?;
    }
    Ok(Json(library::movie(&s.db, id).await?))
}

async fn delete_movie(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>, Query(q): Query<DeleteQ>) -> AppResult<StatusCode> {
    let m = library::movie_row(&s.db, id).await?;
    sqlx::query("DELETE FROM movies WHERE id = ?").bind(id).execute(&s.db).await?;
    if q.delete_files.unwrap_or(false) {
        remove_dir(&m.path).await;
    }
    history::add(
        &s.db,
        history::Entry {
            event: "deleted",
            media_type: Some("movie"),
            movie_id: None,
            series_id: None,
            episode_id: None,
            title: m.display(),
            message: String::new(),
        },
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
struct SearchResult<T> {
    grabbed: T,
    message: String,
}

async fn search_movie(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<Json<SearchResult<Option<Release>>>> {
    library::adopt(&s.db, "movie", id).await?;
    let (grabbed, message) = search::search_movie(&s, id, Source::Manual).await?;
    Ok(Json(SearchResult { grabbed, message }))
}

async fn movie_releases(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<Json<Vec<Release>>> {
    Ok(Json(search::movie_releases(&s, id, Source::Manual).await?.1))
}

// ------------------------------------------------------------------ series

async fn list_series(State(s): State<AppState>, _a: Admin) -> AppResult<Json<Vec<Series>>> {
    let rows: Vec<library::SeriesRow> = sqlx::query_as("SELECT * FROM series ORDER BY title COLLATE NOCASE").fetch_all(&s.db).await?;
    let counts: Vec<(i64, i64, i64)> =
        sqlx::query_as(&format!("SELECT series_id, COUNT(*), COUNT(file_path) FROM episodes WHERE {} GROUP BY series_id", library::COUNTED_EPISODES))
            .fetch_all(&s.db)
            .await?;
    let sizes: std::collections::HashMap<i64, i64> =
        sqlx::query_as::<_, (i64, i64)>("SELECT series_id, COALESCE(SUM(file_size), 0) FROM episodes WHERE file_path IS NOT NULL GROUP BY series_id")
            .fetch_all(&s.db)
            .await?
            .into_iter()
            .collect();
    Ok(Json(
        rows.into_iter()
            .map(|r| {
                let c = counts.iter().find(|c| c.0 == r.id).map(|c| (c.1, c.2)).unwrap_or((0, 0));
                let size = sizes.get(&r.id).copied().unwrap_or(0);
                let mut x = library::series_api(r, c);
                x.size_on_disk = size;
                x
            })
            .collect(),
    ))
}

async fn get_series(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<Json<SeriesDetail>> {
    Ok(Json(library::series_detail(&s.db, id).await?))
}

#[derive(Deserialize)]
struct AddSeries {
    tmdb_id: i64,
    quality_profile_id: i64,
    root_folder_id: i64,
    #[serde(default = "yes")]
    monitored: bool,
    monitor: Option<MonitorMode>,
    seasons: Option<Vec<i64>>,
    #[serde(default)]
    search_now: bool,
}

async fn add_series(State(s): State<AppState>, _a: Admin, Json(b): Json<AddSeries>) -> AppResult<Json<Series>> {
    let monitor = b.monitor.unwrap_or(MonitorMode::All);
    if monitor == MonitorMode::Seasons && b.seasons.as_ref().is_none_or(|s| s.is_empty()) {
        return Err(bad("choose at least one season"));
    }
    let row = library::add_series(
        &s,
        &AddSeriesOptions {
            base: AddOptions {
                tmdb_id: b.tmdb_id,
                quality_profile_id: b.quality_profile_id,
                root_folder_id: b.root_folder_id,
                monitored: b.monitored,
                path: None,
            },
            monitor,
            seasons: b.seasons.unwrap_or_default(),
        },
    )
    .await?;
    if b.search_now {
        let st = s.clone();
        let id = row.id;
        spawn_search(async move {
            if let Err(e) = search::search_series(&st, id, TvScope { season: None, episode_id: None }, Source::Auto).await {
                tracing::warn!("search after add: {e}");
            }
        });
    }
    let counts = library::episode_counts(&s.db, row.id).await?;
    Ok(Json(library::series_api(row, counts)))
}

async fn update_series(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>, Json(b): Json<UpdateItem>) -> AppResult<Json<Series>> {
    library::series_row(&s.db, id).await?;
    library::adopt(&s.db, "tv", id).await?;
    if let Some(m) = b.monitored {
        sqlx::query("UPDATE series SET monitored = ? WHERE id = ?").bind(m).bind(id).execute(&s.db).await?;
    }
    if let Some(p) = b.quality_profile_id {
        library::video_profile(&s.db, p).await?;
        sqlx::query("UPDATE series SET quality_profile_id = ? WHERE id = ?").bind(p).bind(id).execute(&s.db).await?;
    }
    let row = library::series_row(&s.db, id).await?;
    let counts = library::episode_counts(&s.db, id).await?;
    Ok(Json(library::series_api(row, counts)))
}

async fn delete_series(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>, Query(q): Query<DeleteQ>) -> AppResult<StatusCode> {
    let row = library::series_row(&s.db, id).await?;
    sqlx::query("DELETE FROM series WHERE id = ?").bind(id).execute(&s.db).await?;
    if q.delete_files.unwrap_or(false) {
        remove_dir(&row.path).await;
    }
    history::add(
        &s.db,
        history::Entry {
            event: "deleted",
            media_type: Some("tv"),
            movie_id: None,
            series_id: None,
            episode_id: None,
            title: row.title,
            message: String::new(),
        },
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

async fn refresh_series(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<Json<SeriesDetail>> {
    library::refresh_series(&s, id, None).await?;
    Ok(Json(library::series_detail(&s.db, id).await?))
}

#[derive(Deserialize)]
struct Monitored {
    monitored: bool,
}

async fn monitor_season(State(s): State<AppState>, _a: Admin, Path((id, season)): Path<(i64, i64)>, Json(b): Json<Monitored>) -> AppResult<Json<SeriesDetail>> {
    library::series_row(&s.db, id).await?;
    library::adopt(&s.db, "tv", id).await?;
    sqlx::query("UPDATE episodes SET monitored = ? WHERE series_id = ? AND season = ?").bind(b.monitored).bind(id).bind(season).execute(&s.db).await?;
    Ok(Json(library::series_detail(&s.db, id).await?))
}

async fn get_episode(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<Json<Episode>> {
    let e = library::episode_row(&s.db, id).await?;
    Ok(Json(library::episode_api(e, &library::downloading_episode_ids(&s.db).await?)))
}

async fn update_episode(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>, Json(b): Json<Monitored>) -> AppResult<Json<Episode>> {
    sqlx::query("UPDATE episodes SET monitored = ? WHERE id = ?").bind(b.monitored).bind(id).execute(&s.db).await?;
    let e = library::episode_row(&s.db, id).await?;
    library::adopt(&s.db, "tv", e.series_id).await?;
    Ok(Json(library::episode_api(e, &library::downloading_episode_ids(&s.db).await?)))
}

async fn search_series(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<Json<SearchResult<Vec<Release>>>> {
    library::adopt(&s.db, "tv", id).await?;
    let (grabbed, message) = search::search_series(&s, id, TvScope { season: None, episode_id: None }, Source::Manual).await?;
    Ok(Json(SearchResult { grabbed, message }))
}

async fn search_season(State(s): State<AppState>, _a: Admin, Path((id, season)): Path<(i64, i64)>) -> AppResult<Json<SearchResult<Vec<Release>>>> {
    library::adopt(&s.db, "tv", id).await?;
    let (grabbed, message) = search::search_series(&s, id, TvScope { season: Some(season), episode_id: None }, Source::Manual).await?;
    Ok(Json(SearchResult { grabbed, message }))
}

async fn search_episode(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<Json<SearchResult<Vec<Release>>>> {
    let e = library::episode_row(&s.db, id).await?;
    library::adopt(&s.db, "tv", e.series_id).await?;
    let (grabbed, message) = search::search_series(&s, e.series_id, TvScope { season: None, episode_id: Some(id) }, Source::Manual).await?;
    Ok(Json(SearchResult { grabbed, message }))
}

#[derive(Deserialize)]
struct ReleasesQ {
    season: i64,
    episode: Option<i64>,
}

async fn series_releases(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>, Query(q): Query<ReleasesQ>) -> AppResult<Json<Vec<Release>>> {
    Ok(Json(search::episode_releases(&s, id, q.season, q.episode).await?))
}

// ------------------------------------------------------------------ wanted

#[derive(Serialize)]
struct WantedItem {
    media_type: &'static str,
    movie_id: Option<i64>,
    episode_id: Option<i64>,
    series_id: Option<i64>,
    artist_id: Option<i64>,
    album_id: Option<i64>,
    author_id: Option<i64>,
    book_id: Option<i64>,
    title: String,
    air_date: Option<String>,
    current_quality: Option<quality::Quality>,
    cutoff: String,
}

async fn wanted(s: &AppState, cutoff_unmet: bool) -> AppResult<Vec<WantedItem>> {
    let profiles = library::profiles(&s.db).await?;
    let prof = |id: i64| profiles.iter().find(|p| p.id == id);
    let mut out = Vec::new();
    let movies: Vec<library::MovieRow> = sqlx::query_as("SELECT * FROM movies WHERE monitored = 1 ORDER BY title COLLATE NOCASE").fetch_all(&s.db).await?;
    for m in movies {
        let Some(p) = prof(m.quality_profile_id) else { continue };
        let include = match (&m.file_path, cutoff_unmet) {
            (None, false) => true,
            (Some(_), true) => p.wants_upgrade(m.file_quality.as_deref().unwrap_or("unknown")),
            _ => false,
        };
        if include {
            out.push(WantedItem {
                media_type: "movie",
                movie_id: Some(m.id),
                episode_id: None,
                series_id: None,
                artist_id: None,
                album_id: None,
                author_id: None,
                book_id: None,
                title: m.display(),
                air_date: None,
                current_quality: m.file_quality.as_deref().filter(|_| m.file_path.is_some()).map(quality::by_id),
                cutoff: p.cutoff.clone(),
            });
        }
    }
    #[derive(sqlx::FromRow)]
    struct Row {
        id: i64,
        series_id: i64,
        season: i64,
        episode: i64,
        title: String,
        air_date: Option<String>,
        file_path: Option<String>,
        file_quality: Option<String>,
        series_title: String,
        quality_profile_id: i64,
    }
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT e.id, e.series_id, e.season, e.episode, e.title, e.air_date, e.file_path, e.file_quality,
                s.title AS series_title, s.quality_profile_id
         FROM episodes e JOIN series s ON s.id = e.series_id
         WHERE s.monitored = 1 AND e.monitored = 1 AND e.season > 0 AND e.air_date IS NOT NULL AND e.air_date <= ?
         ORDER BY e.air_date DESC",
    )
    .bind(&today)
    .fetch_all(&s.db)
    .await?;
    for e in rows {
        let Some(p) = prof(e.quality_profile_id) else { continue };
        let include = match (&e.file_path, cutoff_unmet) {
            (None, false) => true,
            (Some(_), true) => p.wants_upgrade(e.file_quality.as_deref().unwrap_or("unknown")),
            _ => false,
        };
        if include {
            let ep_title = if e.title.is_empty() { String::new() } else { format!(" - {}", e.title) };
            out.push(WantedItem {
                media_type: "tv",
                movie_id: None,
                episode_id: Some(e.id),
                series_id: Some(e.series_id),
                artist_id: None,
                album_id: None,
                author_id: None,
                book_id: None,
                title: format!("{} S{:02}E{:02}{ep_title}", e.series_title, e.season, e.episode),
                air_date: e.air_date,
                current_quality: e.file_quality.as_deref().filter(|_| e.file_path.is_some()).map(quality::by_id),
                cutoff: p.cutoff.clone(),
            });
        }
    }
    for (b, a) in crate::books::wanted_books(&s.db, cutoff_unmet).await? {
        let Some(p) = prof(a.quality_profile_id) else { continue };
        out.push(WantedItem {
            media_type: if a.kind == "audiobook" { "audiobook" } else { "book" },
            movie_id: None,
            episode_id: None,
            series_id: None,
            artist_id: None,
            album_id: None,
            author_id: Some(a.id),
            book_id: Some(b.id),
            title: format!("{} - {}", a.name, b.title),
            air_date: b.release_date.clone(),
            current_quality: b.file_quality.as_deref().filter(|_| b.file_path.is_some()).map(quality::by_id),
            cutoff: p.cutoff.clone(),
        });
    }
    for (a, artist, f) in crate::music::wanted_albums(&s.db, cutoff_unmet).await? {
        let Some(p) = prof(artist.quality_profile_id) else { continue };
        out.push(WantedItem {
            media_type: "music",
            movie_id: None,
            episode_id: None,
            series_id: None,
            artist_id: Some(artist.id),
            album_id: Some(a.id),
            author_id: None,
            book_id: None,
            title: format!("{} - {}", artist.name, a.title),
            air_date: a.release_date.clone(),
            current_quality: f.quality.as_deref().filter(|_| f.files > 0).map(quality::by_id),
            cutoff: p.cutoff.clone(),
        });
    }
    Ok(out)
}

fn paginate<T>(items: Vec<T>, q: &PageQuery) -> Page<T> {
    let (page, page_size) = q.resolve();
    let total = items.len() as i64;
    let items = items.into_iter().skip(((page - 1) * page_size) as usize).take(page_size as usize).collect();
    Page { items, total, page, page_size }
}

async fn wanted_missing(State(s): State<AppState>, _a: Admin, Query(q): Query<PageQuery>) -> AppResult<Json<Page<WantedItem>>> {
    Ok(Json(paginate(wanted(&s, false).await?, &q)))
}

async fn wanted_cutoff(State(s): State<AppState>, _a: Admin, Query(q): Query<PageQuery>) -> AppResult<Json<Page<WantedItem>>> {
    Ok(Json(paginate(wanted(&s, true).await?, &q)))
}

/// Folders and files in the root folders that the last library scan could not add (music:
/// album folders matching couldn't place).
async fn unmatched(State(s): State<AppState>, _a: Admin) -> AppResult<Json<Vec<crate::scan::Unmatched>>> {
    let mut list = crate::scan::unmatched();
    list.extend(crate::music_scan::unmatched(&s).await?);
    Ok(Json(list))
}

// ------------------------------------------------------------------ renaming (see rename.rs)

use crate::rename::{self, Outcome, Plan};

async fn rename_movie_preview(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<Json<Plan>> {
    let m = library::movie_row(&s.db, id).await?;
    Ok(Json(rename::plan_movie(&s, &m).await?))
}

async fn rename_movie(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<Json<Outcome>> {
    let m = library::movie_row(&s.db, id).await?;
    let plan = rename::plan_movie(&s, &m).await?;
    Ok(Json(rename::apply_all(&s, &[plan]).await))
}

async fn rename_series_preview(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<Json<Plan>> {
    let x = library::series_row(&s.db, id).await?;
    Ok(Json(rename::plan_series(&s, &x).await?))
}

async fn rename_series(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<Json<Outcome>> {
    let x = library::series_row(&s.db, id).await?;
    let plan = rename::plan_series(&s, &x).await?;
    Ok(Json(rename::apply_all(&s, &[plan]).await))
}

#[derive(Deserialize)]
struct RenameQ {
    media_type: String,
}

/// Every movie or series whose names would change, with what would change.
async fn rename_preview(State(s): State<AppState>, _a: Admin, Query(q): Query<RenameQ>) -> AppResult<Json<Vec<Plan>>> {
    Ok(Json(plans(&s, &q.media_type, None).await?))
}

#[derive(Deserialize)]
struct RenameBody {
    media_type: String,
    ids: Vec<i64>,
}

/// Rename the chosen items. Plans are made afresh from the database, never taken from the client.
async fn rename_many(State(s): State<AppState>, _a: Admin, Json(b): Json<RenameBody>) -> AppResult<Json<Outcome>> {
    let list = plans(&s, &b.media_type, Some(&b.ids)).await?;
    Ok(Json(rename::apply_all(&s, &list).await))
}

async fn plans(s: &AppState, media_type: &str, ids: Option<&[i64]>) -> AppResult<Vec<Plan>> {
    let wanted = |id: i64| ids.is_none_or(|ids| ids.contains(&id));
    let mut out = Vec::new();
    match media_type {
        "movie" => {
            let rows: Vec<library::MovieRow> = sqlx::query_as("SELECT * FROM movies ORDER BY title").fetch_all(&s.db).await?;
            for m in rows.iter().filter(|m| wanted(m.id)) {
                let p = rename::plan_movie(s, m).await?;
                if !p.is_empty() || !p.problems.is_empty() {
                    out.push(p);
                }
            }
        }
        "tv" => {
            let rows: Vec<library::SeriesRow> = sqlx::query_as("SELECT * FROM series ORDER BY title").fetch_all(&s.db).await?;
            for x in rows.iter().filter(|x| wanted(x.id)) {
                let p = rename::plan_series(s, x).await?;
                if !p.is_empty() || !p.problems.is_empty() {
                    out.push(p);
                }
            }
        }
        "music" => {
            let rows: Vec<crate::music::ArtistRow> = sqlx::query_as("SELECT * FROM artists ORDER BY name").fetch_all(&s.db).await?;
            for a in rows.iter().filter(|a| wanted(a.id)) {
                let p = rename::plan_artist(s, a).await?;
                if !p.is_empty() || !p.problems.is_empty() {
                    out.push(p);
                }
            }
        }
        "audiobook" => {
            let rows: Vec<crate::books::AuthorRow> = sqlx::query_as("SELECT * FROM authors WHERE kind = 'audiobook' ORDER BY sort_name").fetch_all(&s.db).await?;
            for a in rows.iter().filter(|a| wanted(a.id)) {
                let p = rename::plan_author(s, a).await?;
                if !p.is_empty() || !p.problems.is_empty() {
                    out.push(p);
                }
            }
        }
        _ => return Err(bad("media_type must be movie, tv, music or audiobook")),
    }
    Ok(out)
}

// ------------------------------------------------------------------ duplicate copies (see duplicates.rs)

async fn duplicates_list(State(s): State<AppState>, _a: Admin) -> AppResult<Json<Vec<crate::duplicates::Duplicate>>> {
    Ok(Json(crate::duplicates::list(&s).await?))
}

#[derive(Deserialize)]
struct DeleteDuplicates {
    paths: Vec<String>,
}

async fn duplicates_delete(State(s): State<AppState>, _a: Admin, Json(b): Json<DeleteDuplicates>) -> AppResult<Json<crate::duplicates::Outcome>> {
    Ok(Json(crate::duplicates::delete(&s, &b.paths).await?))
}

#[derive(Deserialize)]
struct KeepDuplicate {
    path: String,
}

/// Use this copy of a movie instead of the library's (see duplicates::keep).
async fn duplicates_keep(State(s): State<AppState>, _a: Admin, Json(b): Json<KeepDuplicate>) -> AppResult<Json<crate::duplicates::KeepOutcome>> {
    crate::duplicates::keep(&s, &b.path).await.map(Json).map_err(|e| bad(format!("{e:#}")))
}
