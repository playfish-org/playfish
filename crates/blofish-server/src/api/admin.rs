// crates/blofish-server/src/api/admin.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Admin API: users, settings, root folders, profiles, indexers and manual search.

//! Admin endpoints: users, settings, root folders, qualities, profiles, indexers, manual search.

use super::TestResult;
use super::session::create_user;
use crate::auth::{self, Admin, User};
use crate::cardigann::{self, catalog::CatalogEntry};
use crate::downloads;
use crate::error::{AppError, AppResult, bad};
use crate::indexers::{self, Indexer, Query, QueryKind, Release};
use crate::library::{self, QualityProfile, RootFolder};
use crate::quality;
use crate::search::{self, GrabTarget};
use crate::settings::{self, Settings};
use crate::state::AppState;
use axum::extract::{Path, Query as Q, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/users", get(list_users).post(add_user))
        .route("/users/{id}", put(update_user).delete(delete_user))
        .route("/settings", get(get_settings).put(put_settings))
        .route("/settings/test/{what}", post(test_settings))
        .route("/settings/naming/examples", post(naming_examples))
        .route("/rootfolders", get(list_roots).post(add_root))
        .route("/rootfolders/{id}", axum::routing::delete(delete_root))
        .route("/qualities", get(qualities))
        .route("/profiles", get(list_profiles).post(add_profile))
        .route("/profiles/{id}", put(update_profile).delete(delete_profile))
        .route("/indexers", get(list_indexers).post(add_indexer))
        .route("/indexers/test", post(test_indexer))
        .route("/indexers/catalog", get(indexer_catalog))
        .route("/indexers/{id}/test", post(test_saved_indexer))
        .route("/indexers/{id}", put(update_indexer).delete(delete_indexer))
        .route("/search", get(manual_search))
        .route("/releases/grab", post(grab))
}

// ------------------------------------------------------------------ users

/// A user as Settings → Users lists them.
#[derive(serde::Serialize, sqlx::FromRow)]
struct UserItem {
    #[serde(flatten)]
    #[sqlx(flatten)]
    user: User,
    /// Their requests are approved as soon as they're made.
    auto_approve: bool,
    requests: i64,
    pending_requests: i64,
    /// The Playfish account they are (service keys tie them; see api_keys).
    playfish_id: Option<i64>,
}

const USER_ITEMS: &str = "SELECT u.id, u.username, u.role, u.created_at, u.auto_approve, u.playfish_id,
        (SELECT COUNT(*) FROM requests r WHERE r.user_id = u.id) AS requests,
        (SELECT COUNT(*) FROM requests r WHERE r.user_id = u.id AND r.status = 'pending') AS pending_requests
    FROM users u";

async fn user_item(s: &AppState, id: i64) -> AppResult<UserItem> {
    Ok(sqlx::query_as(&format!("{USER_ITEMS} WHERE u.id = ?")).bind(id).fetch_one(&s.db).await?)
}

async fn list_users(State(s): State<AppState>, _a: Admin) -> AppResult<Json<Vec<UserItem>>> {
    Ok(Json(sqlx::query_as(&format!("{USER_ITEMS} ORDER BY u.id")).fetch_all(&s.db).await?))
}

#[derive(Deserialize)]
struct NewUser {
    username: String,
    password: String,
    role: String,
    #[serde(default)]
    auto_approve: bool,
}

async fn add_user(State(s): State<AppState>, _a: Admin, Json(b): Json<NewUser>) -> AppResult<Json<UserItem>> {
    let u = create_user(&s, &b.username, &b.password, &b.role).await?;
    if b.auto_approve {
        sqlx::query("UPDATE users SET auto_approve = 1 WHERE id = ?").bind(u.id).execute(&s.db).await?;
    }
    Ok(Json(user_item(&s, u.id).await?))
}

#[derive(Deserialize)]
struct UserUpdate {
    password: Option<String>,
    role: Option<String>,
    auto_approve: Option<bool>,
}

async fn admin_count(s: &AppState) -> AppResult<i64> {
    Ok(sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE role = 'admin'").fetch_one(&s.db).await?)
}

async fn update_user(State(s): State<AppState>, Admin(me): Admin, Path(id): Path<i64>, Json(b): Json<UserUpdate>) -> AppResult<Json<UserItem>> {
    let user: User = sqlx::query_as("SELECT id, username, role, created_at FROM users WHERE id = ?").bind(id).fetch_one(&s.db).await?;
    if let Some(p) = b.password.filter(|p| !p.is_empty()) {
        let hash = auth::hash_password(&p)?;
        sqlx::query("UPDATE users SET password_hash = ? WHERE id = ?").bind(hash).bind(id).execute(&s.db).await?;
        if id != me.id {
            sqlx::query("DELETE FROM sessions WHERE user_id = ?").bind(id).execute(&s.db).await?;
        }
    }
    if let Some(role) = b.role {
        if role != "admin" && role != "user" {
            return Err(bad("role must be admin or user"));
        }
        if user.role == "admin" && role == "user" && admin_count(&s).await? <= 1 {
            return Err(bad("cannot demote the last admin"));
        }
        sqlx::query("UPDATE users SET role = ? WHERE id = ?").bind(role).bind(id).execute(&s.db).await?;
    }
    if let Some(auto) = b.auto_approve {
        sqlx::query("UPDATE users SET auto_approve = ? WHERE id = ?").bind(auto).bind(id).execute(&s.db).await?;
    }
    Ok(Json(user_item(&s, id).await?))
}

async fn delete_user(State(s): State<AppState>, Admin(me): Admin, Path(id): Path<i64>) -> AppResult<StatusCode> {
    if id == me.id {
        return Err(bad("you cannot delete yourself"));
    }
    let r = sqlx::query("DELETE FROM users WHERE id = ?").bind(id).execute(&s.db).await?;
    if r.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}

// ------------------------------------------------------------------ settings

/// Settings as the UI sees them: the stored values plus read-only facts about this build.
#[derive(serde::Serialize)]
struct SettingsView {
    #[serde(flatten)]
    settings: Settings,
    tmdb_built_in_key: bool,
    /// Built into Playfish: it sets the torrent client and the connection to it itself, so the
    /// settings for them are hidden.
    built_in: bool,
}

impl From<Settings> for SettingsView {
    fn from(settings: Settings) -> Self {
        Self { settings, tmdb_built_in_key: crate::tmdb::has_built_in_key(), built_in: crate::given("TORRENT_URL").is_some() }
    }
}

async fn get_settings(State(s): State<AppState>, _a: Admin) -> Json<SettingsView> {
    Json(s.settings().await.into())
}

async fn put_settings(State(s): State<AppState>, _a: Admin, Json(mut new): Json<Settings>) -> AppResult<Json<SettingsView>> {
    if new.hunter_interval_minutes < 5 {
        return Err(bad("hunter interval must be at least 5 minutes"));
    }
    if new.rss_interval_minutes != 0 && new.rss_interval_minutes < 5 {
        return Err(bad("RSS interval must be 0 (off) or at least 5 minutes"));
    }
    new.download_folder = new.download_folder.trim().trim_end_matches('/').to_string();
    if !new.download_folder.is_empty() && !new.download_folder.starts_with('/') {
        return Err(bad("the download folder must be a full path, e.g. /shares/media/torrents"));
    }
    new.playfish_url = new.playfish_url.trim().trim_end_matches('/').to_string();
    if !new.playfish_url.is_empty() && !(new.playfish_url.starts_with("http://") || new.playfish_url.starts_with("https://")) {
        return Err(bad("Playfish's address starts with http:// or https://"));
    }
    new.image_cache_kinds.retain(|k| crate::libraries::KINDS.contains(&k.as_str()));
    new.image_cache_kinds.sort();
    new.image_cache_kinds.dedup();
    if let Some(e) = crate::naming::validate(&new).into_iter().next() {
        return Err(bad(&e));
    }
    settings::save(&s.db, &new).await?;
    cardigann::flaresolverr::configure(&new.flaresolverr_url);
    *s.settings.write().await = new.clone();
    Ok(Json(new.into()))
}

/// The naming formats in `s` (unsaved) applied to sample titles, with any problems.
async fn naming_examples(_a: Admin, Json(s): Json<Settings>) -> Json<crate::naming::Examples> {
    Json(crate::naming::examples(&s))
}

async fn test_settings(State(s): State<AppState>, _a: Admin, Path(what): Path<String>) -> AppResult<Json<TestResult>> {
    let set = s.settings().await;
    let r = match what.as_str() {
        "torrent" => test_torrent(&s).await,
        "plex" if set.plex_url.is_empty() => Err("Plex URL is not set".to_string()),
        "plex" => crate::plex::test(&s.http, &set.plex_url, &set.plex_token).await.map_err(|e| format!("{e:#}")),
        "audiobookshelf" if set.audiobookshelf_url.is_empty() => Err("Audiobookshelf URL is not set".to_string()),
        "audiobookshelf" => crate::audiobookshelf::test(&s.http, &set.audiobookshelf_url, &set.audiobookshelf_token).await.map_err(|e| format!("{e:#}")),
        "tmdb" => s.tmdb().await.test().await.map(|_| "TMDB key works".to_string()).map_err(|e| format!("{e:#}")),
        "flaresolverr" => cardigann::flaresolverr::test(&set.flaresolverr_url).await.map_err(|e| format!("{e:#}")),
        _ => return Err(AppError::NotFound),
    };
    Ok(Json(TestResult::from(r)))
}

pub async fn test_torrent(s: &AppState) -> Result<String, String> {
    let c = s.torrent().await;
    let h = c.health().await.map_err(|e| e.to_string())?;
    let st = c.stats().await.map_err(|e| e.to_string())?;
    Ok(format!("Version {} — {} torrents", h.version, st.torrents))
}

// ------------------------------------------------------------------ root folders

async fn list_roots(State(s): State<AppState>, _a: Admin) -> AppResult<Json<Vec<RootFolder>>> {
    let mut v: Vec<RootFolder> = sqlx::query_as("SELECT id, path, media_type, library_id FROM root_folders ORDER BY media_type, path").fetch_all(&s.db).await?;
    for r in &mut v {
        r.free_space = library::free_space(&r.path);
    }
    Ok(Json(v))
}

#[derive(Deserialize)]
struct NewRoot {
    path: String,
    /// The library it belongs to. Without one, the default library of `media_type`.
    #[serde(default)]
    library_id: Option<i64>,
    #[serde(default)]
    media_type: Option<String>,
}

async fn add_root(State(s): State<AppState>, _a: Admin, Json(b): Json<NewRoot>) -> AppResult<Json<RootFolder>> {
    let path = b.path.trim().trim_end_matches('/').to_string();
    if !path.starts_with('/') {
        return Err(bad("path must be absolute, e.g. /data/media/movies"));
    }
    let libs = crate::libraries::all(&s.db).await?;
    let lib = match (b.library_id, b.media_type.as_deref()) {
        (Some(id), _) => libs.iter().find(|l| l.id == id).ok_or_else(|| bad("no such library"))?,
        (None, Some(kind)) => libs.iter().find(|l| l.kind == kind && l.is_default).ok_or_else(|| bad("media_type must be movie, tv or music"))?,
        (None, None) => return Err(bad("say which library the folder is for")),
    };
    // A root inside another (or around one) would make each scan claim the other's folders.
    for r in libs.iter().flat_map(|l| &l.root_folders) {
        let (a, b) = (format!("{}/", r.path.trim_end_matches('/')), format!("{path}/"));
        if a == b {
            return Err(bad(format!("{path} is already a root folder")));
        }
        if a.starts_with(&b) || b.starts_with(&a) {
            return Err(bad(format!("{path} overlaps the root folder {}: root folders can't be inside each other", r.path)));
        }
    }
    if let Some(share) = crate::storage::unmounted_share(&path) {
        return Err(bad(format!("{path} is on the share {share}, which isn't mounted right now (see Settings → Storage)")));
    }
    if let Some(why) = missing_root(&path) {
        return Err(bad(why));
    }
    std::fs::create_dir_all(&path).map_err(|e| bad(format!("cannot create {path}: {e}")))?;
    let id = sqlx::query("INSERT INTO root_folders (path, media_type, library_id) VALUES (?, ?, ?)")
        .bind(&path)
        .bind(&lib.kind)
        .bind(lib.id)
        .execute(&s.db)
        .await?
        .last_insert_rowid();
    let mut r = library::root_folder(&s.db, id).await?;
    r.free_space = library::free_space(&r.path);
    // Pick up whatever is already in the folder.
    s.tasks.trigger("library_scan");
    Ok(Json(r))
}

/// A new root folder may be created when its parent exists (a new library's folder). Further
/// down a path that isn't there is usually a typo, or a path seen from another machine: say
/// so, and suggest the folder of that name where it does exist ("/data/media/Music" when the
/// share is mounted at /data: "/data/Music").
fn missing_root(path: &str) -> Option<String> {
    let p = std::path::Path::new(path);
    if p.exists() || p.parent().is_some_and(|d| d.is_dir()) {
        return None;
    }
    let name = p.file_name()?.to_string_lossy().into_owned();
    let mut base = p.parent();
    while let Some(b) = base {
        if b.is_dir() {
            break;
        }
        base = b.parent();
    }
    let base = base?;
    let guess = base.join(&name);
    let hint = if guess.is_dir() {
        format!(": did you mean {}?", guess.display())
    } else {
        let mut subs: Vec<String> = std::fs::read_dir(base)
            .map(|rd| {
                rd.flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| !n.starts_with('.')).collect()
            })
            .unwrap_or_default();
        subs.sort();
        subs.truncate(12);
        format!(" (folders in {}: {})", base.display(), subs.join(", "))
    };
    Some(format!("{path} doesn't exist{hint}"))
}

async fn delete_root(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<StatusCode> {
    let used: i64 = sqlx::query_scalar(
        "SELECT (SELECT COUNT(*) FROM movies WHERE root_folder_id = ?1) + (SELECT COUNT(*) FROM series WHERE root_folder_id = ?1)
              + (SELECT COUNT(*) FROM artists WHERE root_folder_id = ?1) + (SELECT COUNT(*) FROM authors WHERE root_folder_id = ?1)",
    )
    .bind(id)
    .fetch_one(&s.db)
    .await?;
    if used > 0 {
        return Err(bad(format!("{used} library item(s) still use this folder")));
    }
    sqlx::query("DELETE FROM root_folders WHERE id = ?").bind(id).execute(&s.db).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ------------------------------------------------------------------ qualities & profiles

async fn qualities(_a: Admin) -> Json<&'static [quality::Quality]> {
    Json(quality::ALL)
}

async fn list_profiles(State(s): State<AppState>, _a: Admin) -> AppResult<Json<Vec<QualityProfile>>> {
    Ok(Json(library::profiles(&s.db).await?))
}

async fn add_profile(State(s): State<AppState>, _a: Admin, Json(p): Json<QualityProfile>) -> AppResult<Json<QualityProfile>> {
    p.validate()?;
    let id = sqlx::query("INSERT INTO quality_profiles (name, qualities, cutoff, upgrade_allowed) VALUES (?,?,?,?)")
        .bind(p.name.trim())
        .bind(serde_json::to_string(&p.qualities).unwrap())
        .bind(&p.cutoff)
        .bind(p.upgrade_allowed)
        .execute(&s.db)
        .await?
        .last_insert_rowid();
    Ok(Json(library::profile(&s.db, id).await?))
}

async fn update_profile(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>, Json(p): Json<QualityProfile>) -> AppResult<Json<QualityProfile>> {
    p.validate()?;
    let r = sqlx::query("UPDATE quality_profiles SET name = ?, qualities = ?, cutoff = ?, upgrade_allowed = ? WHERE id = ?")
        .bind(p.name.trim())
        .bind(serde_json::to_string(&p.qualities).unwrap())
        .bind(&p.cutoff)
        .bind(p.upgrade_allowed)
        .bind(id)
        .execute(&s.db)
        .await?;
    if r.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    Ok(Json(library::profile(&s.db, id).await?))
}

async fn delete_profile(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<StatusCode> {
    let used: i64 = sqlx::query_scalar(
        "SELECT (SELECT COUNT(*) FROM movies WHERE quality_profile_id = ?1) + (SELECT COUNT(*) FROM series WHERE quality_profile_id = ?1)
              + (SELECT COUNT(*) FROM artists WHERE quality_profile_id = ?1) + (SELECT COUNT(*) FROM authors WHERE quality_profile_id = ?1)",
    )
    .bind(id)
    .fetch_one(&s.db)
    .await?;
    if used > 0 {
        return Err(bad(format!("{used} library item(s) still use this profile")));
    }
    sqlx::query("DELETE FROM quality_profiles WHERE id = ?").bind(id).execute(&s.db).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ------------------------------------------------------------------ indexers

async fn list_indexers(State(s): State<AppState>, _a: Admin) -> AppResult<Json<Vec<Indexer>>> {
    Ok(Json(indexers::list(&s.db).await?))
}

async fn indexer_catalog(State(s): State<AppState>, _a: Admin) -> AppResult<Json<Vec<CatalogEntry>>> {
    let list = cardigann::catalog::entries(&s.http).await.map_err(|e| AppError::Upstream(format!("{e:#}")))?;
    Ok(Json(list.into_iter().map(CatalogEntry::from).collect()))
}

/// Check an indexer and normalise it: built-in sites get their definition checked, a default
/// site address, and only the settings the definition knows (info texts are never stored).
async fn validate_indexer(s: &AppState, mut i: Indexer) -> AppResult<Indexer> {
    if i.name.trim().is_empty() {
        return Err(bad("name is required"));
    }
    match i.kind.as_str() {
        "definition" => {
            let id = i.definition.clone().filter(|d| !d.trim().is_empty()).ok_or_else(|| bad("pick a site"))?;
            let def = cardigann::catalog::definition(&s.http, id.trim()).await.map_err(|e| bad(format!("{e:#}")))?;
            if !def.supported() {
                return Err(bad(format!("{} needs a login, which Playfish does not support yet", def.name)));
            }
            if i.url.trim().is_empty() {
                i.url = def.links.first().cloned().unwrap_or_default();
            }
            i.settings.retain(|k, _| def.settings.iter().any(|st| &st.name == k && !st.kind.starts_with("info")));
            i.api_key.clear();
        }
        "torznab" => i.definition = None,
        other => return Err(bad(format!("unknown indexer kind {other:?}"))),
    }
    if !(i.url.starts_with("http://") || i.url.starts_with("https://")) {
        return Err(bad("url must start with http:// or https://"));
    }
    Ok(i)
}

async fn add_indexer(State(s): State<AppState>, _a: Admin, Json(i): Json<Indexer>) -> AppResult<Json<Indexer>> {
    let i = validate_indexer(&s, i).await?;
    let id = sqlx::query(
        "INSERT INTO indexers (name, kind, definition, url, api_key, settings, categories, enabled, priority, added_at)
         VALUES (?,?,?,?,?,?,?,?,?,?)",
    )
    .bind(i.name.trim())
    .bind(&i.kind)
    .bind(&i.definition)
    .bind(i.url.trim())
    .bind(i.api_key.trim())
    .bind(serde_json::to_string(&i.settings).unwrap())
    .bind(serde_json::to_string(&i.categories).unwrap())
    .bind(i.enabled)
    .bind(i.priority)
    .bind(crate::db::now())
    .execute(&s.db)
    .await?
    .last_insert_rowid();
    get_indexer(&s, id).await.map(Json)
}

async fn get_indexer(s: &AppState, id: i64) -> AppResult<Indexer> {
    let row: indexers::IndexerRow = sqlx::query_as("SELECT * FROM indexers WHERE id = ?").bind(id).fetch_one(&s.db).await?;
    Ok(row.into())
}

async fn update_indexer(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>, Json(i): Json<Indexer>) -> AppResult<Json<Indexer>> {
    let i = validate_indexer(&s, i).await?;
    let r = sqlx::query(
        "UPDATE indexers SET name = ?, kind = ?, definition = ?, url = ?, api_key = ?, settings = ?, categories = ?, enabled = ?,
         priority = ?, failures = 0, last_error = NULL, disabled_until = NULL WHERE id = ?",
    )
    .bind(i.name.trim())
    .bind(&i.kind)
    .bind(&i.definition)
    .bind(i.url.trim())
    .bind(i.api_key.trim())
    .bind(serde_json::to_string(&i.settings).unwrap())
    .bind(serde_json::to_string(&i.categories).unwrap())
    .bind(i.enabled)
    .bind(i.priority)
    .bind(id)
    .execute(&s.db)
    .await?;
    if r.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    indexers::forget_caps(id);
    get_indexer(&s, id).await.map(Json)
}

async fn delete_indexer(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<StatusCode> {
    sqlx::query("DELETE FROM indexers WHERE id = ?").bind(id).execute(&s.db).await?;
    indexers::forget_caps(id);
    Ok(StatusCode::NO_CONTENT)
}

/// Test a saved indexer and record the outcome (clears or sets its error and back-off).
async fn test_saved_indexer(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<Json<TestResult>> {
    let ix = get_indexer(&s, id).await?;
    indexers::forget_caps(id);
    let result = indexers::test(&s.http, &ix).await;
    indexers::record_result(&s.db, &ix, result.as_ref().err()).await;
    Ok(Json(TestResult::from(result.map_err(|e| format!("{e:#}")))))
}

async fn test_indexer(State(s): State<AppState>, _a: Admin, Json(i): Json<Indexer>) -> AppResult<Json<TestResult>> {
    let mut i = validate_indexer(&s, i).await?;
    i.id = -1; // never cached
    indexers::forget_caps(-1);
    Ok(Json(TestResult::from(indexers::test(&s.http, &i).await.map_err(|e| format!("{e:#}")))))
}

#[derive(Deserialize)]
struct SearchParams {
    q: String,
    media_type: Option<String>,
}

async fn manual_search(State(s): State<AppState>, _a: Admin, Q(p): Q<SearchParams>) -> AppResult<Json<Vec<Release>>> {
    if p.q.trim().is_empty() {
        return Err(bad("enter a search term"));
    }
    let kind = match p.media_type.as_deref() {
        Some("movie") => QueryKind::Movie,
        Some("tv") => QueryKind::Tv,
        _ => QueryKind::Search,
    };
    // Typed searches still use text; the indexer falls back to generic search if it lacks support.
    let mut rels = search::query_all(&s, &Query { kind, q: Some(p.q.trim().to_string()), ..Default::default() }).await?;
    rels.sort_by(|a, b| b.seeders.cmp(&a.seeders));
    Ok(Json(rels))
}

#[derive(Deserialize)]
struct GrabBody {
    release: Release,
    movie_id: Option<i64>,
    series_id: Option<i64>,
    episode_ids: Option<Vec<i64>>,
    album_id: Option<i64>,
    book_id: Option<i64>,
}

async fn grab(State(s): State<AppState>, _a: Admin, Json(b): Json<GrabBody>) -> AppResult<Json<downloads::QueueItem>> {
    let target = match (b.movie_id, b.series_id) {
        _ if b.book_id.is_some() => {
            let book = crate::books::book_row(&s.db, b.book_id.unwrap_or_default()).await?;
            GrabTarget::Book { author_id: book.author_id, book_id: book.id }
        }
        _ if b.album_id.is_some() => {
            let album = crate::music::album_row(&s.db, b.album_id.unwrap_or_default()).await?;
            GrabTarget::Album { artist_id: album.artist_id, album_id: album.id }
        }
        (Some(m), _) => GrabTarget::Movie(m),
        (None, Some(sid)) => {
            let mut ids = b.episode_ids.unwrap_or_default();
            if ids.is_empty() {
                // Work out the episodes from the release title.
                let p = b.release.parsed();
                let season = p.season.ok_or_else(|| bad("release has no season; pass episode_ids"))? as i64;
                ids = library::episodes(&s.db, sid)
                    .await?
                    .into_iter()
                    .filter(|e| e.season == season && (p.full_season || p.episodes.contains(&(e.episode as i32))))
                    .map(|e| e.id)
                    .collect();
                if ids.is_empty() {
                    return Err(bad("release does not match any episode of this series"));
                }
            }
            GrabTarget::Episodes { series_id: sid, episode_ids: ids }
        }
        _ => GrabTarget::None,
    };
    let id = search::grab(&s, &b.release, target).await?;
    let row: downloads::DownloadRow = sqlx::query_as("SELECT * FROM downloads WHERE id = ?").bind(id).fetch_one(&s.db).await?;
    let t = s.torrent().await.get(&row.info_hash).await.ok();
    let title = downloads::media_title(&s, &row).await;
    Ok(Json(downloads::queue_item(row, t.as_ref(), title)))
}

#[cfg(test)]
mod root_tests {
    #[test]
    fn suggests_the_folder_that_exists() {
        let dir = std::env::temp_dir().join(format!("blofish-roots-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Music")).unwrap();
        let d = dir.to_string_lossy();
        assert_eq!(super::missing_root(&format!("{d}/Music")), None);
        assert_eq!(super::missing_root(&format!("{d}/Books")), None, "a new folder in an existing one is fine");
        assert_eq!(super::missing_root(&format!("{d}/media/Music")), Some(format!("{d}/media/Music doesn't exist: did you mean {d}/Music?")));
        assert!(super::missing_root(&format!("{d}/media/Films")).unwrap().contains("folders in"));
        std::fs::remove_dir_all(&dir).ok();
    }
}
