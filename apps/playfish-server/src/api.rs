//! Playfish's HTTP API, for its web app. Base path /api; JSON; errors are `{ "error": string }`.

use crate::db;
use crate::error::{bad, AppError, AppResult};
use crate::state::{AppState, DEFAULT_BLOFISH_URL};
use crate::stream;
use axum::extract::{FromRequestParts, Path, Query, Request, State};
use axum::http::request::Parts;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use blofish_client::{BlofishClient, BlofishUser};
use blofish_model::{AlbumDetail, Artist, ArtistDetail, Episode, Library, Movie, Series, SeriesDetail};
use rand::RngCore;
use serde::{Deserialize, Serialize};

const COOKIE: &str = "playfish_session";
const SESSION_DAYS: i64 = 30;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/status", get(status))
        .route("/setup", post(setup))
        .route("/auth/login", post(login))
        .route("/auth/logout", post(logout))
        .route("/libraries", get(libraries))
        .route("/movies", get(movies))
        .route("/movies/{id}", get(movie))
        .route("/series", get(series))
        .route("/series/{id}", get(series_detail))
        .route("/episodes/{id}", get(episode))
        .route("/artists", get(artists))
        .route("/artists/{id}", get(artist))
        .route("/albums/{id}", get(album))
        .route("/albums/{id}/cover", get(album_cover))
        .route("/img", get(image))
        .route("/stream/movie/{id}", get(stream_movie))
        .route("/stream/episode/{id}", get(stream_episode))
        .route("/stream/track/{album}/{track}", get(stream_track))
        .route("/playback/{kind}/{id}", post(playback))
        .route("/hls/{session}", axum::routing::delete(stop_hls))
        .route("/hls/{session}/{file}", get(hls_file))
        .route("/progress", get(continue_watching))
        .route("/progress/all", get(all_progress))
        .route("/progress/{kind}/{id}", put(save_progress).get(progress))
        .fallback(|| async { AppError::NotFound })
}

// ------------------------------------------------------------------ who's signed in

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct User {
    /// The Blofish user id.
    pub user_id: i64,
    pub username: String,
    pub role: String,
}

pub struct CurrentUser(pub User);

impl FromRequestParts<AppState> for CurrentUser {
    type Rejection = AppError;
    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        let jar = CookieJar::from_headers(&parts.headers);
        let token = jar.get(COOKIE).map(|c| c.value().to_string()).ok_or(AppError::Unauthorized)?;
        user_for(state, &token).await?.map(CurrentUser).ok_or(AppError::Unauthorized)
    }
}

async fn user_for(state: &AppState, token: &str) -> AppResult<Option<User>> {
    Ok(sqlx::query_as("SELECT user_id, username, role FROM sessions WHERE token = ? AND expires_at > ?")
        .bind(token)
        .bind(db::now())
        .fetch_optional(&state.db)
        .await?)
}

async fn session_cookie(state: &AppState, u: &BlofishUser) -> AppResult<Cookie<'static>> {
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    sqlx::query("INSERT INTO sessions (token, user_id, username, role, created_at, expires_at) VALUES (?, ?, ?, ?, ?, ?)")
        .bind(&token)
        .bind(u.id)
        .bind(&u.username)
        .bind(&u.role)
        .bind(db::now())
        .bind(db::from_now(chrono::Duration::days(SESSION_DAYS)))
        .execute(&state.db)
        .await?;
    Ok(Cookie::build((COOKIE, token))
        .path("/")
        .http_only(true)
        .same_site(SameSite::Lax)
        .max_age(cookie::time::Duration::days(SESSION_DAYS))
        .build())
}

#[derive(Serialize)]
struct Status {
    /// Connected to a Blofish.
    configured: bool,
    user: Option<User>,
    /// Blofish's address (or the one setup suggests).
    blofish_url: String,
    /// The library copy: when it was last brought up to date, and why not, if it failed.
    library_updated_at: Option<String>,
    library_error: Option<String>,
}

async fn status(State(s): State<AppState>, jar: CookieJar) -> AppResult<Json<Status>> {
    let user = match jar.get(COOKIE) {
        Some(c) => user_for(&s, c.value()).await?,
        None => None,
    };
    let client = s.blofish().await;
    let lib = s.library.read().await.clone();
    Ok(Json(Status {
        configured: client.is_some(),
        blofish_url: client.map(|c| c.base().to_string()).or_else(|| crate::env("BLOFISH_URL")).unwrap_or_else(|| DEFAULT_BLOFISH_URL.into()),
        library_updated_at: lib.updated_at.clone(),
        library_error: lib.error.clone(),
        user,
    }))
}

#[derive(Deserialize)]
struct Setup {
    blofish_url: String,
    api_key: String,
    username: String,
    password: String,
}

/// Connects Playfish to Blofish: its address, an API key made there, and a Blofish admin's
/// sign-in (so nobody else can point Playfish elsewhere). Once connected, only a signed-in
/// admin can change it.
async fn setup(State(s): State<AppState>, jar: CookieJar, Json(b): Json<Setup>) -> AppResult<(CookieJar, Json<User>)> {
    if s.blofish().await.is_some() {
        let me = match jar.get(COOKIE) {
            Some(c) => user_for(&s, c.value()).await?,
            None => None,
        };
        if !me.is_some_and(|u| u.role == "admin") {
            return Err(AppError::Forbidden);
        }
    }
    let client = BlofishClient::new(&b.blofish_url, &b.api_key, crate::USER_AGENT).map_err(|e| bad(e.to_string()))?;
    let user = client
        .login(&b.username, &b.password)
        .await
        .map_err(|e| bad(format!("{e:#}")))?
        .ok_or_else(|| bad("Blofish didn't accept that username and password"))?;
    if user.role != "admin" {
        return Err(bad(format!("{} isn't an admin in Blofish", user.username)));
    }
    client.check().await.map_err(|e| bad(format!("{e:#}")))?;
    s.connect(client, &b.api_key).await.map_err(AppError::Internal)?;
    tracing::info!("connected to Blofish at {} (by {})", b.blofish_url.trim(), user.username);
    let c = session_cookie(&s, &user).await?;
    Ok((jar.add(c), Json(User { user_id: user.id, username: user.username, role: user.role })))
}

#[derive(Deserialize)]
struct Credentials {
    username: String,
    password: String,
}

/// Signs in with a Blofish account.
async fn login(State(s): State<AppState>, jar: CookieJar, Json(b): Json<Credentials>) -> AppResult<(CookieJar, Json<User>)> {
    let client = s.client().await?;
    let user = client.login(&b.username, &b.password).await?.ok_or_else(|| bad("wrong username or password"))?;
    let c = session_cookie(&s, &user).await?;
    Ok((jar.add(c), Json(User { user_id: user.id, username: user.username, role: user.role })))
}

async fn logout(State(s): State<AppState>, jar: CookieJar) -> AppResult<(CookieJar, StatusCode)> {
    if let Some(c) = jar.get(COOKIE) {
        sqlx::query("DELETE FROM sessions WHERE token = ?").bind(c.value()).execute(&s.db).await?;
    }
    Ok((jar.remove(Cookie::build(COOKIE).path("/")), StatusCode::NO_CONTENT))
}

// ------------------------------------------------------------------ the library

async fn libraries(State(s): State<AppState>, _u: CurrentUser) -> Json<Vec<Library>> {
    Json(s.snapshot().await.libraries.clone())
}

async fn movies(State(s): State<AppState>, _u: CurrentUser) -> Json<Vec<Movie>> {
    Json(s.snapshot().await.movies.clone())
}

async fn series(State(s): State<AppState>, _u: CurrentUser) -> Json<Vec<Series>> {
    Json(s.snapshot().await.series.clone())
}

async fn artists(State(s): State<AppState>, _u: CurrentUser) -> Json<Vec<Artist>> {
    Json(s.snapshot().await.artists.clone())
}

async fn movie(State(s): State<AppState>, _u: CurrentUser, Path(id): Path<i64>) -> AppResult<Json<Movie>> {
    Ok(Json(s.client().await?.movie(id).await?))
}

async fn series_detail(State(s): State<AppState>, _u: CurrentUser, Path(id): Path<i64>) -> AppResult<Json<SeriesDetail>> {
    Ok(Json(s.client().await?.series_detail(id).await?))
}

async fn episode(State(s): State<AppState>, _u: CurrentUser, Path(id): Path<i64>) -> AppResult<Json<Episode>> {
    Ok(Json(s.client().await?.episode(id).await?))
}

async fn artist(State(s): State<AppState>, _u: CurrentUser, Path(id): Path<i64>) -> AppResult<Json<ArtistDetail>> {
    Ok(Json(s.client().await?.artist(id).await?))
}

async fn album(State(s): State<AppState>, _u: CurrentUser, Path(id): Path<i64>) -> AppResult<Json<AlbumDetail>> {
    Ok(Json(s.client().await?.album(id).await?))
}

#[derive(Deserialize)]
struct WidthQ {
    #[serde(default)]
    w: u32,
}

/// An album's cover from its folder, through Blofish (which resizes and caches it).
async fn album_cover(State(s): State<AppState>, _u: CurrentUser, Path(id): Path<i64>, Query(q): Query<WidthQ>) -> AppResult<Response> {
    let r = s.client().await?.get_raw(&format!("/albums/{id}/cover?w={}", q.w)).await?;
    if !r.status().is_success() {
        return Err(AppError::NotFound);
    }
    let ty = r.headers().get(header::CONTENT_TYPE).cloned();
    let bytes = r.bytes().await.map_err(|e| AppError::Blofish(e.to_string()))?;
    let mut res = blofish_images::response(bytes.to_vec(), 86400);
    if let Some(t) = ty {
        res.headers_mut().insert(header::CONTENT_TYPE, t);
    }
    Ok(res)
}

#[derive(Deserialize)]
struct ImageQ {
    u: String,
    #[serde(default)]
    w: u32,
}

/// A picture from an image host, through Playfish's own cache.
async fn image(State(s): State<AppState>, _u: CurrentUser, Query(q): Query<ImageQ>) -> AppResult<Response> {
    match s.images.remote(&q.u, blofish_images::snap(q.w)).await {
        Ok(bytes) => Ok(blofish_images::response(bytes, 365 * 86400)),
        Err(blofish_images::Miss::NotAllowed) => Err(bad("not an image host Playfish fetches from")),
        Err(blofish_images::Miss::NotFound) => Ok((StatusCode::NOT_FOUND, [(header::CACHE_CONTROL, "private, max-age=3600")]).into_response()),
    }
}

// ------------------------------------------------------------------ playing

async fn stream_movie(State(s): State<AppState>, _u: CurrentUser, Path(id): Path<i64>, req: Request) -> AppResult<Response> {
    let m = s.client().await?.movie(id).await?;
    let f = m.file.ok_or(AppError::NotFound)?;
    stream::file(&s, &f.path, req).await
}

async fn stream_episode(State(s): State<AppState>, _u: CurrentUser, Path(id): Path<i64>, req: Request) -> AppResult<Response> {
    let e = s.client().await?.episode(id).await?;
    let f = e.file.ok_or(AppError::NotFound)?;
    stream::file(&s, &f.path, req).await
}

async fn stream_track(State(s): State<AppState>, _u: CurrentUser, Path((album, track)): Path<(i64, i64)>, req: Request) -> AppResult<Response> {
    let a = s.client().await?.album(album).await?;
    let f = a.tracks.into_iter().find(|t| t.id == track).and_then(|t| t.file).ok_or(AppError::NotFound)?;
    stream::file(&s, &f.path, req).await
}

// ------------------------------------------------------------------ converting

#[derive(Deserialize)]
struct PlaybackReq {
    #[serde(default)]
    start: f64,
    #[serde(default)]
    caps: crate::transcode::Caps,
}

#[derive(Serialize)]
struct PlaybackInfo {
    /// "direct": play `url` as it is; "hls": `url` is an HLS playlist starting at `start`.
    mode: &'static str,
    url: String,
    session: Option<String>,
    start: f64,
    duration: f64,
    summary: String,
    video: crate::transcode::Video,
    audio: crate::transcode::Audio,
}

/// How to play a movie or an episode in this browser, from `start` seconds: as it is, or
/// through a new conversion.
async fn playback(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path((kind, id)): Path<(String, i64)>, Json(b): Json<PlaybackReq>) -> AppResult<Json<PlaybackInfo>> {
    let client = s.client().await?;
    let (file, direct_url) = match kind.as_str() {
        "movie" => (client.movie(id).await?.file, format!("/api/stream/movie/{id}")),
        "episode" => (client.episode(id).await?.file, format!("/api/stream/episode/{id}")),
        _ => return Err(AppError::NotFound),
    };
    let path = s.local_path(&file.ok_or(AppError::NotFound)?.path);
    let probe = crate::transcode::probe(&path).await.map_err(|e| {
        tracing::warn!("probe {}: {e:#}", path.display());
        AppError::NotFound
    })?;
    let plan = crate::transcode::plan(&probe, &path, &b.caps);
    let start = b.start.clamp(0.0, (probe.duration - 1.0).max(0.0));
    if plan.direct {
        return Ok(Json(PlaybackInfo { mode: "direct", url: direct_url, session: None, start, duration: probe.duration, summary: plan.summary, video: plan.video, audio: plan.audio }));
    }
    let session = s.transcodes.start(u.user_id, format!("{kind}:{id}"), &path, &probe, &plan, start).await.map_err(AppError::Internal)?;
    Ok(Json(PlaybackInfo {
        mode: "hls",
        url: format!("/api/hls/{}/index.m3u8", session.id),
        session: Some(session.id.clone()),
        start,
        duration: probe.duration,
        summary: plan.summary,
        video: plan.video,
        audio: plan.audio,
    }))
}

async fn hls_file(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path((sid, file)): Path<(String, String)>) -> AppResult<Response> {
    use crate::transcode::{self, Wait};
    let session = s.transcodes.get(&sid).filter(|x| x.user_id == u.user_id).ok_or(AppError::NotFound)?;
    if !transcode::valid_name(&file) {
        return Err(AppError::NotFound);
    }
    let path = match transcode::wait_for(&session, &file).await {
        Wait::Ready(p) => p,
        Wait::Failed(why) => {
            tracing::warn!("transcode {sid}: {why}");
            return Err(AppError::BadRequest(format!("the conversion stopped: {why}")));
        }
        Wait::TimedOut => return Err(AppError::Blofish("the conversion is taking too long".into())),
    };
    let bytes = tokio::fs::read(&path).await.map_err(|e| AppError::Internal(e.into()))?;
    if file.ends_with(".m3u8") {
        let text = transcode::playlist(&String::from_utf8_lossy(&bytes));
        return Ok(([(header::CONTENT_TYPE, "application/vnd.apple.mpegurl"), (header::CACHE_CONTROL, "no-cache")], text).into_response());
    }
    Ok(([(header::CONTENT_TYPE, "video/mp4"), (header::CACHE_CONTROL, "private, max-age=3600")], bytes).into_response())
}

async fn stop_hls(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path(sid): Path<String>) -> AppResult<StatusCode> {
    if s.transcodes.get(&sid).is_some_and(|x| x.user_id == u.user_id) {
        s.transcodes.stop(&sid).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

// ------------------------------------------------------------------ where people are

const KINDS: &[&str] = &["movie", "episode", "track"];
/// Past this share of the length, it counts as watched.
const WATCHED_AT: f64 = 0.92;

#[derive(Debug, Serialize, sqlx::FromRow)]
struct Progress {
    kind: String,
    item_id: i64,
    position: f64,
    duration: f64,
    watched: bool,
    title: String,
    subtitle: String,
    poster_url: Option<String>,
    series_id: Option<i64>,
    updated_at: String,
}

#[derive(Deserialize)]
struct SaveProgress {
    position: f64,
    duration: f64,
    #[serde(default)]
    title: String,
    #[serde(default)]
    subtitle: String,
    poster_url: Option<String>,
    series_id: Option<i64>,
}

async fn save_progress(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path((kind, id)): Path<(String, i64)>, Json(b): Json<SaveProgress>) -> AppResult<StatusCode> {
    if !KINDS.contains(&kind.as_str()) {
        return Err(AppError::NotFound);
    }
    if !(b.position.is_finite() && b.duration.is_finite() && b.duration > 0.0 && b.position >= 0.0) {
        return Err(bad("position and duration should be seconds"));
    }
    let watched = b.position >= b.duration * WATCHED_AT;
    sqlx::query(
        "INSERT INTO progress (user_id, kind, item_id, position, duration, watched, title, subtitle, poster_url, series_id, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (user_id, kind, item_id) DO UPDATE SET position = excluded.position, duration = excluded.duration,
             watched = MAX(watched, excluded.watched), title = excluded.title, subtitle = excluded.subtitle,
             poster_url = excluded.poster_url, series_id = excluded.series_id, updated_at = excluded.updated_at",
    )
    .bind(u.user_id)
    .bind(&kind)
    .bind(id)
    .bind(b.position.min(b.duration))
    .bind(b.duration)
    .bind(watched)
    .bind(&b.title)
    .bind(&b.subtitle)
    .bind(&b.poster_url)
    .bind(b.series_id)
    .bind(db::now())
    .execute(&s.db)
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn progress(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path((kind, id)): Path<(String, i64)>) -> AppResult<Json<Option<Progress>>> {
    Ok(Json(
        sqlx::query_as("SELECT * FROM progress WHERE user_id = ? AND kind = ? AND item_id = ?")
            .bind(u.user_id)
            .bind(kind)
            .bind(id)
            .fetch_optional(&s.db)
            .await?,
    ))
}

/// Movies and episodes someone started and hasn't finished, latest first.
async fn continue_watching(State(s): State<AppState>, CurrentUser(u): CurrentUser) -> AppResult<Json<Vec<Progress>>> {
    Ok(Json(
        sqlx::query_as(
            "SELECT * FROM progress WHERE user_id = ? AND kind IN ('movie', 'episode') AND watched = 0 AND position >= 30
             ORDER BY updated_at DESC LIMIT 20",
        )
        .bind(u.user_id)
        .fetch_all(&s.db)
        .await?,
    ))
}

/// Everything someone has started or watched (for badges and the Unwatched filter).
async fn all_progress(State(s): State<AppState>, CurrentUser(u): CurrentUser) -> AppResult<Json<Vec<Progress>>> {
    Ok(Json(sqlx::query_as("SELECT * FROM progress WHERE user_id = ?").bind(u.user_id).fetch_all(&s.db).await?))
}
