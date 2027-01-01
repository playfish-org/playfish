// crates/blofish-server/src/history.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Writes history entries for grabs, imports and other library events.

use crate::db;
use sqlx::SqlitePool;

#[derive(Default)]
pub struct Entry<'a> {
    pub event: &'a str,
    pub media_type: Option<&'a str>,
    pub movie_id: Option<i64>,
    pub series_id: Option<i64>,
    pub episode_id: Option<i64>,
    pub title: String,
    pub message: String,
}

/// Best effort: history failures are logged, never propagated.
pub async fn add(db: &SqlitePool, e: Entry<'_>) {
    add_music(db, e, None, None).await
}

/// An entry that may also be about an artist and one of its albums.
pub async fn add_music(db: &SqlitePool, e: Entry<'_>, artist_id: Option<i64>, album_id: Option<i64>) {
    let r = sqlx::query(
        "INSERT INTO history (event, media_type, movie_id, series_id, episode_id, title, message, created_at, artist_id, album_id) VALUES (?,?,?,?,?,?,?,?,?,?)",
    )
    .bind(e.event)
    .bind(e.media_type)
    .bind(e.movie_id)
    .bind(e.series_id)
    .bind(e.episode_id)
    .bind(&e.title)
    .bind(&e.message)
    .bind(db::now())
    .bind(artist_id)
    .bind(album_id)
    .execute(db)
    .await;
    if let Err(err) = r {
        tracing::error!("history insert: {err}");
    }
}
