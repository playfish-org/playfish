// crates/blofish-server/src/images.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Picture cache for the library, including pre-fetching and folder covers.

//! Blofish's picture cache: the shared cache (crates/blofish-images) in `<config>/cache/images`,
//! plus what needs Blofish's database: which pictures the library shows (fetched ahead of time
//! by the "Cache library pictures" task) and folder covers for album and book pages.

use libfish_images::ImageCache;
use once_cell::sync::OnceCell;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub use libfish_images::{Miss, Stats, allowed, key, response, snap};

static CACHE: OnceCell<ImageCache> = OnceCell::new();
/// Frames from videos that aren't on TMDB (their posters): `<config>/cache/frames`.
static FRAMES: OnceCell<PathBuf> = OnceCell::new();
/// Cached pictures the library no longer uses go after this long unseen.
const KEEP_UNUSED: Duration = Duration::from_secs(60 * 24 * 3600);

pub fn init(config_dir: &Path) {
    let ua = concat!("blofish/", env!("CARGO_PKG_VERSION"), " ( self-hosted media manager )");
    let _ = CACHE.set(ImageCache::new(config_dir.join("cache").join("images"), ua));
    let _ = FRAMES.set(config_dir.join("cache").join("frames"));
}

/// A frame from `video` (a fifth of the way in) at `width`, as the picture of something that
/// isn't on TMDB (`key` names it: a different file, a different key). Made with ffmpeg the first
/// time and kept; a video ffmpeg can't read has none (404), and isn't tried again.
pub async fn frame_response(key: &str, video: PathBuf, width: Option<u32>) -> crate::error::AppResult<axum::response::Response> {
    use crate::error::AppError;
    let dir = FRAMES.get().ok_or(AppError::NotFound)?;
    let jpg = libfish_scan::frame::frame(dir, key, &video).await.map_err(AppError::Internal)?.ok_or(AppError::NotFound)?;
    let bytes = cache().map_err(AppError::Internal)?.local(&jpg, width.and_then(snap)).await.map_err(|_| AppError::NotFound)?;
    Ok(response(bytes, 86400))
}

fn cache() -> anyhow::Result<&'static ImageCache> {
    CACHE.get().ok_or_else(|| anyhow::anyhow!("image cache not set up"))
}

/// A remote picture, from the cache or fetched now.
pub async fn remote(url: &str, width: Option<u32>) -> Result<Vec<u8>, Miss> {
    match cache() {
        Ok(c) => c.remote(url, width).await,
        Err(_) => Err(Miss::NotFound),
    }
}

pub async fn stats() -> Stats {
    match cache() {
        Ok(c) => c.stats().await,
        Err(_) => Stats::default(),
    }
}

pub async fn clear() -> anyhow::Result<()> {
    cache()?.clear().await
}

/// A folder's cover at `width`, for `/api/albums/{id}/cover` and `/api/books/{id}/cover`.
pub async fn folder_cover_response(dir: PathBuf, width: Option<u32>) -> crate::error::AppResult<axum::response::Response> {
    use crate::error::AppError;
    let path = tokio::task::spawn_blocking(move || if dir.is_dir() { libfish_images::folder_cover(&dir) } else { None })
        .await
        .map_err(|e| AppError::Internal(e.into()))?
        .ok_or(AppError::NotFound)?;
    let bytes = cache().map_err(AppError::Internal)?.local(&path, width.and_then(snap)).await.map_err(|_| AppError::NotFound)?;
    Ok(response(bytes, 86400))
}

#[derive(serde::Deserialize)]
pub struct WidthQ {
    #[serde(default)]
    pub w: u32,
}

/// Every picture the library shows (posters, backdrops, photos and covers on image hosts).
async fn library_urls(db: &sqlx::SqlitePool, kinds: &[String]) -> anyhow::Result<Vec<(String, u32)>> {
    let on = |k: &str| kinds.iter().any(|x| x == k);
    // Kinds come from a fixed list, so they can go into the SQL as they are.
    let list = |ks: &[&str]| ks.iter().filter(|k| on(k)).map(|k| format!("'{k}'")).collect::<Vec<_>>().join(",");
    let mut queries: Vec<String> = Vec::new();
    if on("movie") {
        queries.push("SELECT poster_url AS u FROM movies".into());
    }
    if on("tv") {
        queries.push("SELECT poster_url AS u FROM series".into());
    }
    if on("music") {
        queries.push("SELECT image_url AS u FROM artists".into());
        queries.push("SELECT cover_url AS u FROM albums".into());
    }
    let books = list(&["book", "audiobook"]);
    if !books.is_empty() {
        queries.push(format!("SELECT image_url AS u FROM authors WHERE kind IN ({books})"));
        queries.push(format!("SELECT b.cover_url AS u FROM books b JOIN authors a ON a.id = b.author_id WHERE a.kind IN ({books})"));
    }
    let requested = list(crate::libraries::KINDS);
    if !requested.is_empty() {
        queries.push(format!("SELECT poster_url AS u FROM requests WHERE media_type IN ({requested})"));
    }
    let mut out = Vec::new();
    for q in queries {
        // Grids ask for 300 pixels wide.
        let urls: Vec<String> = sqlx::query_scalar(&format!("SELECT DISTINCT u FROM ({q}) WHERE u LIKE 'http%'")).fetch_all(db).await?;
        out.extend(urls.into_iter().map(|u| (u, 300)));
    }
    Ok(out)
}

/// Task: fetch the library's pictures not cached yet (at grid size), for the kinds that use the
/// cache, and remove cached pictures nobody has looked at for two months that the library no
/// longer uses (pictures of a kind switched off age out that way too).
pub async fn maintain(state: &crate::state::AppState) -> anyhow::Result<String> {
    use futures::StreamExt;
    let kinds = state.settings().await.image_cache_kinds;
    let urls = library_urls(&state.db, &kinds).await?;
    let c = cache()?;
    let wanted: std::collections::HashSet<String> = urls.iter().map(|(u, _)| key(u)).collect();
    let todo: Vec<(String, u32)> = urls.into_iter().filter(|(u, w)| !c.has(u, Some(*w))).collect();
    let total = todo.len();
    let fetched = futures::stream::iter(todo)
        .map(|(u, w)| async move { remote(&u, Some(w)).await.is_ok() })
        .buffer_unordered(6)
        .filter(|ok| std::future::ready(*ok))
        .count()
        .await;
    let removed = c.sweep(wanted, KEEP_UNUSED).await?;
    let s = stats().await;
    Ok(format!("{fetched} of {total} new pictures cached, {removed} unused removed; {} files, {} MB", s.files, s.bytes / 1_048_576))
}
