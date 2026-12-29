// apps/playfish-server/src/lists.rs
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Per-person watch state, ratings, watchlist and playlists.

//! Watch state and lists, per person: marking things watched or unwatched, taking them off
//! Continue watching, ratings, the watchlist and playlists.

use crate::api::CurrentUser;
use crate::db;
use crate::error::{AppError, AppResult, bad};
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/watched", put(set_watched))
        .route("/progress/{kind}/{id}/hide", post(hide))
        .route("/ratings", get(ratings))
        .route("/ratings/{kind}/{id}", put(rate))
        .route("/watchlist", get(watchlist))
        .route("/watchlist/{kind}/{id}", put(watch_later).delete(unwatch_later))
        .route("/playlists", get(playlists).post(create_playlist))
        .route("/playlists/{id}", get(playlist).put(rename_playlist).delete(delete_playlist))
        .route("/playlists/{id}/items", post(add_items))
        .route("/playlists/{id}/items/{item}", delete(remove_item))
        .route("/playlists/{id}/order", put(reorder))
        .route("/next-up", get(next_up))
}

const PLAYED: &[&str] = &["movie", "episode", "track"];
const RATED: &[&str] = &["movie", "series", "episode", "artist", "album"];
const LISTED: &[&str] = &["movie", "series"];

fn kind_in(kind: &str, allowed: &[&str]) -> AppResult<()> {
    if allowed.contains(&kind) { Ok(()) } else { Err(AppError::NotFound) }
}

// ------------------------------------------------------------------ watched

/// Something to mark, with what Continue watching shows for it.
#[derive(Deserialize)]
struct Mark {
    kind: String,
    id: i64,
    #[serde(default)]
    title: String,
    #[serde(default)]
    subtitle: String,
    poster_url: Option<String>,
    series_id: Option<i64>,
}

#[derive(Deserialize)]
struct SetWatched {
    watched: bool,
    items: Vec<Mark>,
}

/// Marks movies and episodes watched (as if played to the end) or unwatched (forgetting where
/// they were). A season or series is its episodes.
async fn set_watched(State(s): State<AppState>, CurrentUser(u): CurrentUser, Json(b): Json<SetWatched>) -> AppResult<StatusCode> {
    if b.items.len() > 5000 {
        return Err(bad("too many at once"));
    }
    let mut tx = s.db.begin().await?;
    for m in &b.items {
        kind_in(&m.kind, PLAYED)?;
        if b.watched {
            sqlx::query(
                "INSERT INTO progress (user_id, kind, item_id, position, duration, watched, title, subtitle, poster_url, series_id, updated_at, hidden)
                 VALUES (?, ?, ?, 0, 0, 1, ?, ?, ?, ?, ?, 0)
                 ON CONFLICT (user_id, kind, item_id) DO UPDATE SET watched = 1, position = 0, updated_at = excluded.updated_at,
                     series_id = COALESCE(excluded.series_id, progress.series_id)",
            )
            .bind(u.user_id)
            .bind(&m.kind)
            .bind(m.id)
            .bind(&m.title)
            .bind(&m.subtitle)
            .bind(&m.poster_url)
            .bind(m.series_id)
            .bind(db::now())
            .execute(&mut *tx)
            .await?;
        } else {
            sqlx::query("DELETE FROM progress WHERE user_id = ? AND kind = ? AND item_id = ?")
                .bind(u.user_id)
                .bind(&m.kind)
                .bind(m.id)
                .execute(&mut *tx)
                .await?;
        }
    }
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Takes something off Continue watching (until it's played again).
async fn hide(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path((kind, id)): Path<(String, i64)>) -> AppResult<StatusCode> {
    kind_in(&kind, PLAYED)?;
    sqlx::query("UPDATE progress SET hidden = 1 WHERE user_id = ? AND kind = ? AND item_id = ?").bind(u.user_id).bind(&kind).bind(id).execute(&s.db).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ------------------------------------------------------------------ ratings

#[derive(Serialize, sqlx::FromRow)]
struct Rating {
    kind: String,
    item_id: i64,
    /// Out of 10.
    rating: i64,
}

async fn ratings(State(s): State<AppState>, CurrentUser(u): CurrentUser) -> AppResult<Json<Vec<Rating>>> {
    Ok(Json(sqlx::query_as("SELECT kind, item_id, rating FROM ratings WHERE user_id = ?").bind(u.user_id).fetch_all(&s.db).await?))
}

#[derive(Deserialize)]
struct Rate {
    /// 1–10, or null to forget it.
    rating: Option<i64>,
}

async fn rate(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path((kind, id)): Path<(String, i64)>, Json(b): Json<Rate>) -> AppResult<StatusCode> {
    kind_in(&kind, RATED)?;
    match b.rating {
        Some(r) if (1..=10).contains(&r) => {
            sqlx::query("INSERT INTO ratings (user_id, kind, item_id, rating, updated_at) VALUES (?, ?, ?, ?, ?) ON CONFLICT (user_id, kind, item_id) DO UPDATE SET rating = excluded.rating, updated_at = excluded.updated_at")
                .bind(u.user_id)
                .bind(&kind)
                .bind(id)
                .bind(r)
                .bind(db::now())
                .execute(&s.db)
                .await?;
        }
        Some(_) => return Err(bad("a rating is 1 to 10")),
        None => {
            sqlx::query("DELETE FROM ratings WHERE user_id = ? AND kind = ? AND item_id = ?").bind(u.user_id).bind(&kind).bind(id).execute(&s.db).await?;
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

// ------------------------------------------------------------------ watchlist

#[derive(Serialize, sqlx::FromRow)]
struct Listed {
    kind: String,
    item_id: i64,
    added_at: String,
}

async fn watchlist(State(s): State<AppState>, CurrentUser(u): CurrentUser) -> AppResult<Json<Vec<Listed>>> {
    Ok(Json(sqlx::query_as("SELECT kind, item_id, added_at FROM watchlist WHERE user_id = ? ORDER BY added_at DESC").bind(u.user_id).fetch_all(&s.db).await?))
}

async fn watch_later(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path((kind, id)): Path<(String, i64)>) -> AppResult<StatusCode> {
    kind_in(&kind, LISTED)?;
    sqlx::query("INSERT OR IGNORE INTO watchlist (user_id, kind, item_id, added_at) VALUES (?, ?, ?, ?)")
        .bind(u.user_id)
        .bind(&kind)
        .bind(id)
        .bind(db::now())
        .execute(&s.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn unwatch_later(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path((kind, id)): Path<(String, i64)>) -> AppResult<StatusCode> {
    sqlx::query("DELETE FROM watchlist WHERE user_id = ? AND kind = ? AND item_id = ?").bind(u.user_id).bind(&kind).bind(id).execute(&s.db).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ------------------------------------------------------------------ playlists

#[derive(Serialize, sqlx::FromRow)]
struct Playlist {
    id: i64,
    name: String,
    /// video | music
    kind: String,
    items: i64,
    /// Seconds, of the items whose length is known.
    duration: f64,
    /// A few posters, for the playlist's picture.
    #[sqlx(skip)]
    posters: Vec<String>,
    updated_at: String,
}

#[derive(Serialize, Deserialize, sqlx::FromRow, Clone)]
struct Item {
    #[serde(default)]
    id: i64,
    kind: String,
    item_id: i64,
    parent_id: Option<i64>,
    title: String,
    #[serde(default)]
    subtitle: String,
    poster_url: Option<String>,
    duration: Option<f64>,
}

#[derive(Serialize)]
struct PlaylistDetail {
    #[serde(flatten)]
    playlist: Playlist,
    entries: Vec<Item>,
}

async fn owned(s: &AppState, user_id: i64, id: i64) -> AppResult<Playlist> {
    let p: Option<Playlist> = sqlx::query_as(
        "SELECT p.id, p.name, p.kind, p.updated_at, COUNT(i.id) AS items, COALESCE(SUM(i.duration), 0.0) AS duration
         FROM playlists p LEFT JOIN playlist_items i ON i.playlist_id = p.id WHERE p.id = ? AND p.user_id = ? GROUP BY p.id",
    )
    .bind(id)
    .bind(user_id)
    .fetch_optional(&s.db)
    .await?;
    p.ok_or(AppError::NotFound)
}

async fn posters(s: &AppState, id: i64) -> AppResult<Vec<String>> {
    Ok(sqlx::query_scalar("SELECT DISTINCT poster_url FROM playlist_items WHERE playlist_id = ? AND poster_url IS NOT NULL ORDER BY position LIMIT 4")
        .bind(id)
        .fetch_all(&s.db)
        .await?)
}

async fn playlists(State(s): State<AppState>, CurrentUser(u): CurrentUser) -> AppResult<Json<Vec<Playlist>>> {
    let mut all: Vec<Playlist> = sqlx::query_as(
        "SELECT p.id, p.name, p.kind, p.updated_at, COUNT(i.id) AS items, COALESCE(SUM(i.duration), 0.0) AS duration
         FROM playlists p LEFT JOIN playlist_items i ON i.playlist_id = p.id WHERE p.user_id = ? GROUP BY p.id ORDER BY p.updated_at DESC",
    )
    .bind(u.user_id)
    .fetch_all(&s.db)
    .await?;
    for p in &mut all {
        p.posters = posters(&s, p.id).await?;
    }
    Ok(Json(all))
}

#[derive(Deserialize)]
struct NewPlaylist {
    name: String,
    kind: String,
    #[serde(default)]
    items: Vec<Item>,
}

async fn create_playlist(State(s): State<AppState>, CurrentUser(u): CurrentUser, Json(b): Json<NewPlaylist>) -> AppResult<Json<PlaylistDetail>> {
    let name = b.name.trim();
    if name.is_empty() {
        return Err(bad("give the playlist a name"));
    }
    if b.kind != "video" && b.kind != "music" {
        return Err(bad("a playlist is for video or for music"));
    }
    let id: i64 = sqlx::query_scalar("INSERT INTO playlists (user_id, name, kind, created_at, updated_at) VALUES (?, ?, ?, ?, ?) RETURNING id")
        .bind(u.user_id)
        .bind(name)
        .bind(&b.kind)
        .bind(db::now())
        .bind(db::now())
        .fetch_one(&s.db)
        .await?;
    insert_items(&s, id, &b.kind, &b.items).await?;
    detail(&s, u.user_id, id).await.map(Json)
}

async fn detail(s: &AppState, user_id: i64, id: i64) -> AppResult<PlaylistDetail> {
    let mut playlist = owned(s, user_id, id).await?;
    playlist.posters = posters(s, id).await?;
    let entries = sqlx::query_as(
        "SELECT id, kind, item_id, parent_id, title, subtitle, poster_url, duration FROM playlist_items WHERE playlist_id = ? ORDER BY position, id",
    )
    .bind(id)
    .fetch_all(&s.db)
    .await?;
    Ok(PlaylistDetail { playlist, entries })
}

async fn playlist(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path(id): Path<i64>) -> AppResult<Json<PlaylistDetail>> {
    detail(&s, u.user_id, id).await.map(Json)
}

#[derive(Deserialize)]
struct Rename {
    name: String,
}

async fn rename_playlist(
    State(s): State<AppState>,
    CurrentUser(u): CurrentUser,
    Path(id): Path<i64>,
    Json(b): Json<Rename>,
) -> AppResult<Json<PlaylistDetail>> {
    owned(&s, u.user_id, id).await?;
    let name = b.name.trim();
    if name.is_empty() {
        return Err(bad("give the playlist a name"));
    }
    sqlx::query("UPDATE playlists SET name = ?, updated_at = ? WHERE id = ?").bind(name).bind(db::now()).bind(id).execute(&s.db).await?;
    detail(&s, u.user_id, id).await.map(Json)
}

async fn delete_playlist(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path(id): Path<i64>) -> AppResult<StatusCode> {
    owned(&s, u.user_id, id).await?;
    sqlx::query("DELETE FROM playlists WHERE id = ?").bind(id).execute(&s.db).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// What a playlist of each kind may hold.
fn fits(playlist_kind: &str, item_kind: &str) -> bool {
    match playlist_kind {
        "video" => item_kind == "movie" || item_kind == "episode",
        "music" => item_kind == "track",
        _ => false,
    }
}

async fn insert_items(s: &AppState, id: i64, kind: &str, items: &[Item]) -> AppResult<()> {
    if items.len() > 2000 {
        return Err(bad("too many at once"));
    }
    if let Some(i) = items.iter().find(|i| !fits(kind, &i.kind)) {
        return Err(bad(format!("a {kind} playlist can't hold a {}", i.kind)));
    }
    if items.iter().any(|i| i.kind == "track" && i.parent_id.is_none()) {
        return Err(bad("a track needs its album"));
    }
    let mut tx = s.db.begin().await?;
    let mut pos: i64 =
        sqlx::query_scalar("SELECT COALESCE(MAX(position), -1) + 1 FROM playlist_items WHERE playlist_id = ?").bind(id).fetch_one(&mut *tx).await?;
    for i in items {
        sqlx::query("INSERT INTO playlist_items (playlist_id, position, kind, item_id, parent_id, title, subtitle, poster_url, duration, added_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)")
            .bind(id)
            .bind(pos)
            .bind(&i.kind)
            .bind(i.item_id)
            .bind(i.parent_id)
            .bind(&i.title)
            .bind(&i.subtitle)
            .bind(&i.poster_url)
            .bind(i.duration)
            .bind(db::now())
            .execute(&mut *tx)
            .await?;
        pos += 1;
    }
    sqlx::query("UPDATE playlists SET updated_at = ? WHERE id = ?").bind(db::now()).bind(id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

#[derive(Deserialize)]
struct AddItems {
    items: Vec<Item>,
}

async fn add_items(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path(id): Path<i64>, Json(b): Json<AddItems>) -> AppResult<Json<PlaylistDetail>> {
    let p = owned(&s, u.user_id, id).await?;
    insert_items(&s, id, &p.kind, &b.items).await?;
    detail(&s, u.user_id, id).await.map(Json)
}

async fn remove_item(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path((id, item)): Path<(i64, i64)>) -> AppResult<Json<PlaylistDetail>> {
    owned(&s, u.user_id, id).await?;
    sqlx::query("DELETE FROM playlist_items WHERE id = ? AND playlist_id = ?").bind(item).bind(id).execute(&s.db).await?;
    sqlx::query("UPDATE playlists SET updated_at = ? WHERE id = ?").bind(db::now()).bind(id).execute(&s.db).await?;
    detail(&s, u.user_id, id).await.map(Json)
}

#[derive(Deserialize)]
struct Order {
    /// Every entry's id, in the new order.
    entries: Vec<i64>,
}

async fn reorder(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path(id): Path<i64>, Json(b): Json<Order>) -> AppResult<Json<PlaylistDetail>> {
    owned(&s, u.user_id, id).await?;
    let mut tx = s.db.begin().await?;
    for (pos, entry) in b.entries.iter().enumerate() {
        sqlx::query("UPDATE playlist_items SET position = ? WHERE id = ? AND playlist_id = ?").bind(pos as i64).bind(entry).bind(id).execute(&mut *tx).await?;
    }
    sqlx::query("UPDATE playlists SET updated_at = ? WHERE id = ?").bind(db::now()).bind(id).execute(&mut *tx).await?;
    tx.commit().await?;
    detail(&s, u.user_id, id).await.map(Json)
}

// ------------------------------------------------------------------ next up

#[derive(Serialize)]
struct NextUp {
    series_id: i64,
    series_title: String,
    poster_url: Option<String>,
    episode: libfish_model::Episode,
}

#[derive(sqlx::FromRow)]
struct Touched {
    item_id: i64,
    series_id: Option<i64>,
    watched: bool,
    position: f64,
    updated_at: String,
}

/// The episode after the last one finished, in each series someone is partway through (most
/// recently watched first; series with an episode half-watched are in Continue watching instead).
fn next_episode(detail: &libfish_model::SeriesDetail, touched: &[&Touched]) -> Option<libfish_model::Episode> {
    let mut eps: Vec<&libfish_model::Episode> = detail.seasons.iter().flat_map(|s| &s.episodes).filter(|e| e.file.is_some() && e.season > 0).collect();
    eps.sort_by_key(|e| (e.season, e.episode));
    let last = touched.iter().max_by(|a, b| a.updated_at.cmp(&b.updated_at))?;
    if !last.watched && last.position >= 30.0 {
        return None;
    }
    let watched: std::collections::HashSet<i64> = touched.iter().filter(|t| t.watched).map(|t| t.item_id).collect();
    let at = eps.iter().position(|e| e.id == last.item_id)?;
    eps.into_iter().skip(at + 1).find(|e| !watched.contains(&e.id)).cloned()
}

async fn next_up(State(s): State<AppState>, CurrentUser(u): CurrentUser) -> AppResult<Json<Vec<NextUp>>> {
    let touched: Vec<Touched> = sqlx::query_as(
        "SELECT item_id, series_id, watched, position, updated_at FROM progress WHERE user_id = ? AND kind = 'episode' AND series_id IS NOT NULL",
    )
    .bind(u.user_id)
    .fetch_all(&s.db)
    .await?;
    let mut by_series: std::collections::HashMap<i64, Vec<&Touched>> = std::collections::HashMap::new();
    for t in &touched {
        by_series.entry(t.series_id.unwrap_or(0)).or_default().push(t);
    }
    let mut recent: Vec<(i64, String)> = by_series.iter().map(|(id, ts)| (*id, ts.iter().map(|t| t.updated_at.clone()).max().unwrap_or_default())).collect();
    recent.sort_by(|a, b| b.1.cmp(&a.1));
    let guard = crate::api::Guard::of(&s, &u).await?;
    // (It's Home's: not series of libraries kept off Home.)
    let off_home = crate::libraries::off_home(&s.db).await?;
    recent.retain(|(id, _)| guard.home_series(&off_home, *id));
    recent.truncate(15);
    let client = s.client().await?;
    let mut jobs = tokio::task::JoinSet::new();
    for (id, _) in &recent {
        let (c, id) = (client.clone(), *id);
        jobs.spawn(async move { (id, c.series_detail(id).await) });
    }
    let mut details = std::collections::HashMap::new();
    while let Some(Ok((id, r))) = jobs.join_next().await {
        if let Ok(d) = r {
            details.insert(id, d);
        }
    }
    let mut out = vec![];
    for (id, _) in &recent {
        let (Some(d), Some(ts)) = (details.get(id), by_series.get(id)) else { continue };
        if let Some(e) = next_episode(d, ts) {
            out.push(NextUp { series_id: *id, series_title: d.series.title.clone(), poster_url: d.series.poster_url.clone(), episode: e });
        }
    }
    Ok(Json(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ep(id: i64, season: i64, episode: i64) -> libfish_model::Episode {
        libfish_model::Episode {
            id,
            series_id: 1,
            season,
            episode,
            title: String::new(),
            air_date: None,
            overview: String::new(),
            monitored: true,
            status: libfish_model::EpisodeStatus::Downloaded,
            file: Some(libfish_model::MediaFile {
                path: String::new(),
                size: 0,
                quality: libfish_model::Quality {
                    id: String::new(),
                    name: String::new(),
                    resolution: 0,
                    source: String::new(),
                    rank: 0,
                    kind: libfish_model::QualityKind::Video,
                },
                imported_at: String::new(),
            }),
            still_url: None,
        }
    }

    fn touched(item_id: i64, watched: bool, position: f64, at: &str) -> Touched {
        Touched { item_id, series_id: Some(1), watched, position, updated_at: at.into() }
    }

    #[test]
    fn next_episodes() {
        let d: libfish_model::SeriesDetail = serde_json::from_value(serde_json::json!({
            "id": 1, "tmdb_id": 1, "title": "S", "year": null, "overview": "", "poster_url": null, "backdrop_url": null, "status": "ended",
            "monitored": true, "quality_profile_id": 1, "root_folder_id": 1, "path": "", "episode_count": 4, "episode_file_count": 4,
            "added_at": "", "genres": [], "language": null, "certification": null, "size_on_disk": 0, "seasons": []
        }))
        .unwrap();
        let mut d = d;
        d.seasons = vec![
            libfish_model::SeasonGroup { season: 1, monitored: true, episodes: vec![ep(11, 1, 1), ep(12, 1, 2), ep(13, 1, 3)] },
            libfish_model::SeasonGroup { season: 2, monitored: true, episodes: vec![ep(21, 2, 1)] },
        ];
        let a = touched(11, true, 0.0, "1");
        let b = touched(12, true, 0.0, "2");
        assert_eq!(next_episode(&d, &[&a, &b]).map(|e| e.id), Some(13));
        // Half-way through one: that's Continue watching.
        let c = touched(13, false, 300.0, "3");
        assert!(next_episode(&d, &[&a, &b, &c]).is_none());
        // Watched 13 earlier too: on to the next season.
        let c2 = touched(13, true, 0.0, "1");
        assert_eq!(next_episode(&d, &[&a, &b, &c2]).map(|e| e.id), Some(21));
        // The last one watched: nothing next.
        let last = touched(21, true, 0.0, "9");
        assert!(next_episode(&d, &[&last]).is_none());
    }

    #[test]
    fn what_fits_where() {
        assert!(fits("video", "movie") && fits("video", "episode") && fits("music", "track"));
        assert!(!fits("video", "track") && !fits("music", "movie") && !fits("other", "movie"));
    }
}
