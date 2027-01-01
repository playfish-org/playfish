// crates/blofish-server/src/api/libraries.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// API routes for libraries and moving titles between them.

//! Libraries (see libraries.rs) and moving titles between them (see sorting.rs).

use crate::auth::{Admin, CurrentUser};
use crate::error::{AppResult, bad};
use crate::libraries::{self, Library, LibraryUpdate, NewLibrary};
use crate::sorting::{self, Move, Outcome};
use crate::state::AppState;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/libraries", get(list).post(create))
        .route("/libraries/meta", get(meta))
        .route("/libraries/sort", get(sort_preview).post(sort_apply))
        .route("/libraries/{id}", axum::routing::put(update).delete(remove))
        .route("/movies/{id}/library", get(move_movie_preview).post(move_movie))
        .route("/series/{id}/library", get(move_series_preview).post(move_series))
}

async fn list(State(s): State<AppState>, _u: CurrentUser) -> AppResult<Json<Vec<Library>>> {
    let mut libs = libraries::all(&s.db).await?;
    for l in &mut libs {
        for r in &mut l.root_folders {
            r.free_space = crate::library::free_space(&r.path);
        }
    }
    Ok(Json(libs))
}

#[derive(Serialize)]
struct Meta {
    kinds: &'static [&'static str],
    icons: &'static [&'static str],
    /// TMDB's genre names per kind, for the rules editor (empty when TMDB can't be reached).
    genres: BTreeMap<&'static str, Vec<String>>,
}

async fn meta(State(s): State<AppState>, _a: Admin) -> Json<Meta> {
    let tmdb = s.tmdb().await;
    let mut genres = BTreeMap::new();
    for kind in libraries::KINDS {
        let list = match *kind {
            "music" => MUSIC_GENRES.iter().map(|g| g.to_string()).collect(),
            "movie" | "tv" => tmdb.genres(kind).await.unwrap_or_default(),
            _ => vec![],
        };
        genres.insert(*kind, list);
    }
    Json(Meta { kinds: libraries::KINDS, icons: libraries::ICONS, genres })
}

async fn create(State(s): State<AppState>, _a: Admin, Json(b): Json<NewLibrary>) -> AppResult<Json<Library>> {
    Ok(Json(libraries::create(&s.db, b).await?))
}

async fn update(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>, Json(b): Json<LibraryUpdate>) -> AppResult<Json<Library>> {
    Ok(Json(libraries::update(&s.db, id, b).await?))
}

async fn remove(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<StatusCode> {
    libraries::delete(&s.db, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct MoveQ {
    library_id: i64,
}

async fn move_movie_preview(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>, Query(q): Query<MoveQ>) -> AppResult<Json<Move>> {
    Ok(Json(sorting::plan_one(&s, "movie", id, q.library_id).await?))
}

async fn move_movie(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>, Json(b): Json<MoveQ>) -> AppResult<Json<Outcome>> {
    Ok(Json(sorting::apply(&s, "movie", &[(id, b.library_id)]).await?))
}

async fn move_series_preview(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>, Query(q): Query<MoveQ>) -> AppResult<Json<Move>> {
    Ok(Json(sorting::plan_one(&s, "tv", id, q.library_id).await?))
}

async fn move_series(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>, Json(b): Json<MoveQ>) -> AppResult<Json<Outcome>> {
    Ok(Json(sorting::apply(&s, "tv", &[(id, b.library_id)]).await?))
}

#[derive(Deserialize)]
struct KindQ {
    media_type: String,
}

#[derive(Serialize)]
struct SortPreview {
    moves: Vec<Move>,
    /// Titles not looked up on TMDB yet (the "library_facts" task does that).
    pending: usize,
}

async fn sort_preview(State(s): State<AppState>, _a: Admin, Query(q): Query<KindQ>) -> AppResult<Json<SortPreview>> {
    check_kind(&q.media_type)?;
    let (moves, pending) = sorting::suggestions(&s, &q.media_type).await?;
    Ok(Json(SortPreview { moves, pending }))
}

#[derive(Deserialize)]
struct SortBody {
    media_type: String,
    moves: Vec<SortItem>,
}

#[derive(Deserialize)]
struct SortItem {
    id: i64,
    library_id: i64,
}

async fn sort_apply(State(s): State<AppState>, _a: Admin, Json(b): Json<SortBody>) -> AppResult<Json<Outcome>> {
    check_kind(&b.media_type)?;
    let moves: Vec<(i64, i64)> = b.moves.iter().map(|m| (m.id, m.library_id)).collect();
    Ok(Json(sorting::apply(&s, &b.media_type, &moves).await?))
}

/// Sorting existing titles into libraries works on movies and series (music: not yet).
fn check_kind(kind: &str) -> AppResult<()> {
    if kind == "movie" || kind == "tv" { Ok(()) } else { Err(bad("media_type must be movie or tv")) }
}

/// MusicBrainz genre names a music library's rules are likely to use (any genre can be typed).
const MUSIC_GENRES: &[&str] = &[
    "ambient",
    "blues",
    "children's music",
    "christmas music",
    "classical",
    "comedy",
    "country",
    "dance",
    "electronic",
    "folk",
    "hip hop",
    "house",
    "jazz",
    "k-pop",
    "latin",
    "metal",
    "pop",
    "punk",
    "r&b",
    "reggae",
    "rock",
    "soul",
    "soundtrack",
    "spoken word",
    "techno",
    "world",
];
