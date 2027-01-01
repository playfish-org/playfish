// apps/playfish-server/src/api.rs
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Playfish's JSON HTTP API for its web app.

//! Playfish's HTTP API, for its web app. Base path /api; JSON; errors are `{ "error": string }`.

use crate::db;
use crate::error::{AppError, AppResult, bad};
use crate::source::Source;
use crate::state::{AppState, DEFAULT_BLOFISH_URL};
use crate::stream;
use axum::extract::{FromRequestParts, Path, Query, Request, State};
use axum::http::request::Parts;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use blofish_client::BlofishClient;
use libfish_model::{AlbumDetail, Artist, ArtistDetail, Episode, Library, Movie, Series, SeriesDetail};
use rand::RngCore;
use serde::{Deserialize, Serialize};

const COOKIE: &str = "playfish_session";
const SESSION_DAYS: i64 = 30;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/status", get(status))
        .route("/about", get(about))
        .route("/setup", post(setup))
        .route("/auth/login", post(login))
        .route("/auth/logout", post(logout))
        .route("/account/password", put(change_password))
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
        .route("/movies/{id}/frame", get(movie_frame))
        .route("/series/{id}/frame", get(series_frame))
        .route("/img", get(image))
        .route("/stream/movie/{id}", get(stream_movie))
        .route("/stream/episode/{id}", get(stream_episode))
        .route("/stream/track/{album}/{track}", get(stream_track))
        .route("/playback/{kind}/{id}", post(playback))
        .route("/tracks/{kind}/{id}", get(tracks))
        .route("/subtitles/{kind}/{id}/{file}", get(subtitle_file))
        .route("/prefs", get(get_prefs).put(put_prefs))
        .route("/previews/{kind}/{id}", get(preview_manifest))
        .route("/previews/{kind}/{id}/{sheet}", get(preview_sheet))
        .route("/markers/{kind}/{id}", get(markers))
        .route("/trailer/{kind}/{id}", get(trailer))
        .route("/trailer-file/movie/{id}", get(trailer_file))
        .route("/hls/{session}", axum::routing::delete(stop_hls))
        .route("/hls/{session}/{file}", get(hls_file))
        .route("/settings/gpu", get(gpu_settings).put(set_gpu))
        .route("/settings/gpu/test", post(test_gpus))
        .route("/progress", get(continue_watching))
        .route("/progress/all", get(all_progress))
        .route("/progress/{kind}/{id}", put(save_progress).get(progress))
        .merge(crate::lists::routes())
        .merge(crate::audiobooks::routes())
        .merge(crate::livetv::routes())
        .merge(crate::live_stream::routes())
        .merge(crate::recordings::routes())
        .merge(crate::admin::routes())
        .merge(crate::local::admin::routes())
        .merge(crate::profiles::routes())
        .merge(crate::blofish_api::routes())
        .fallback(|| async { AppError::NotFound })
}

// ------------------------------------------------------------------ who's signed in

/// Who's watching: a profile of the Playfish account signed in (its main profile, or another).
#[derive(Debug, Clone, Serialize)]
pub struct User {
    /// The profile's id: the account's id for the main profile, negative for others. Everything
    /// kept per person is kept under it.
    pub user_id: i64,
    /// The profile's name.
    pub username: String,
    /// admin | user. Profiles other than the main one are always "user".
    pub role: String,
    /// The Playfish account signed in.
    pub account_id: i64,
    pub account_name: String,
    pub account_role: String,
    /// Watching as the account's main profile.
    pub main: bool,
    pub color: String,
    /// Explore (Blofish's Discover and requests) and Downloads (their requests on their way), with
    /// a Blofish: always for an admin's main profile; otherwise as set for the account.
    pub explore: bool,
    pub downloads: bool,
    /// A profile was picked (or there's only one).
    #[serde(skip)]
    pub picked: bool,
}

/// Signed in, whether or not a profile has been picked (for listing and picking profiles).
pub struct SignedIn(pub User);
/// Signed in, watching as a profile.
pub struct CurrentUser(pub User);

impl FromRequestParts<AppState> for SignedIn {
    type Rejection = AppError;
    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        let jar = CookieJar::from_headers(&parts.headers);
        let token = jar.get(COOKIE).map(|c| c.value().to_string()).ok_or(AppError::Unauthorized)?;
        user_for(state, &token).await?.map(SignedIn).ok_or(AppError::Unauthorized)
    }
}

impl FromRequestParts<AppState> for CurrentUser {
    type Rejection = AppError;
    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        let SignedIn(u) = SignedIn::from_request_parts(parts, state).await?;
        if !u.picked {
            return Err(AppError::BadRequest("pick a profile first".into()));
        }
        Ok(CurrentUser(u))
    }
}

pub async fn session_token(jar: &CookieJar) -> Option<String> {
    jar.get(COOKIE).map(|c| c.value().to_string())
}

#[derive(sqlx::FromRow)]
struct SessionRow {
    user_id: i64,
    username: String,
    role: String,
    profile_id: Option<i64>,
    profile_name: Option<String>,
    color: Option<String>,
    others: bool,
    explore: bool,
    downloads: bool,
}

async fn user_for(state: &AppState, token: &str) -> AppResult<Option<User>> {
    let row: Option<SessionRow> = sqlx::query_as(
        "SELECT s.user_id, a.username, a.role, s.profile_id, p.name AS profile_name, p.color,
                EXISTS (SELECT 1 FROM profiles o WHERE o.account_id = s.user_id AND o.id != s.user_id) AS others,
                a.explore != 0 AS explore, a.downloads != 0 AS downloads
         FROM sessions s JOIN people a ON a.user_id = s.user_id
              LEFT JOIN profiles p ON p.id = s.profile_id AND p.account_id = s.user_id
         WHERE s.token = ? AND s.expires_at > ?",
    )
    .bind(token)
    .bind(db::now())
    .fetch_optional(&state.db)
    .await?;
    let Some(r) = row else { return Ok(None) };
    let admin = r.role == "admin";
    let main = User {
        user_id: r.user_id,
        username: r.username.clone(),
        role: r.role.clone(),
        account_id: r.user_id,
        account_name: r.username.clone(),
        account_role: r.role.clone(),
        main: true,
        color: "#3cc8c0".into(),
        explore: admin || r.explore,
        downloads: admin || r.downloads,
        // With no other profiles there's nothing to pick.
        picked: !r.others,
    };
    Ok(Some(match (r.profile_id, r.profile_name) {
        (Some(id), Some(name)) if id == r.user_id => User { username: name, color: r.color.unwrap_or(main.color.clone()), picked: true, ..main },
        (Some(id), Some(name)) => User {
            user_id: id,
            username: name,
            role: "user".into(),
            main: false,
            color: r.color.unwrap_or(main.color.clone()),
            picked: true,
            explore: r.explore,
            downloads: r.downloads,
            ..main
        },
        // Not picked yet, or the profile was deleted.
        _ => main,
    }))
}

async fn session_cookie(state: &AppState, u: &crate::accounts::Account) -> AppResult<Cookie<'static>> {
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    sqlx::query("INSERT INTO sessions (token, user_id, username, role, created_at, expires_at) VALUES (?, ?, ?, ?, ?, ?)")
        .bind(&token)
        .bind(u.user_id)
        .bind(&u.username)
        .bind(&u.role)
        .bind(db::now())
        .bind(db::from_now(chrono::Duration::days(SESSION_DAYS)))
        .execute(&state.db)
        .await?;
    Ok(Cookie::build((COOKIE, token)).path("/").http_only(true).same_site(SameSite::Lax).max_age(cookie::time::Duration::days(SESSION_DAYS)).build())
}

/// What's running, for the web app's About: the version, and the build (set by the deploy as
/// FISH_BUILD), which the page compares with its own to see that a newer Playfish is here.
#[derive(Serialize)]
struct About {
    name: &'static str,
    version: &'static str,
    build: &'static str,
}

async fn about() -> Json<About> {
    Json(About { name: "Playfish", version: env!("CARGO_PKG_VERSION"), build: option_env!("FISH_BUILD").unwrap_or("dev") })
}

#[derive(Serialize)]
struct Status {
    /// Has a library to play (Blofish's or its own).
    configured: bool,
    /// Where the library comes from: "blofish" or "local" (None: not set up).
    source: Option<&'static str>,
    /// Someone can sign in (else setup makes the first admin).
    has_accounts: bool,
    user: Option<User>,
    /// Signed in, but a profile has to be picked first ("Who's watching?").
    needs_profile: bool,
    /// Blofish's address (or the one setup suggests).
    blofish_url: String,
    /// A TMDB key comes with Playfish (built in, or PLAYFISH_TMDB_API_KEY): setup needn't ask.
    tmdb_key_given: bool,
    /// Downloading is built in and running (Blofish inside Playfish).
    downloads_built_in: bool,
    /// Downloading has a TMDB key without setup asking (built into it, or Playfish's given).
    downloads_tmdb_key_given: bool,
    /// The library copy: when it was last brought up to date, and why not, if it failed.
    library_updated_at: Option<String>,
    library_error: Option<String>,
    /// Live TV is in the menu: a service is on and this person may watch it.
    live_tv: bool,
}

async fn status(State(s): State<AppState>, jar: CookieJar) -> AppResult<Json<Status>> {
    let user = user_of(&s, &jar).await?;
    let source = s.source().await;
    let client = s.blofish().await;
    let lib = s.library.read().await.clone();
    Ok(Json(Status {
        configured: source.is_some(),
        source: source.as_ref().map(|x| x.kind()),
        has_accounts: crate::accounts::any(&s.db).await?,
        blofish_url: client.map(|c| c.base().to_string()).or_else(|| crate::env("BLOFISH_URL")).unwrap_or_else(|| DEFAULT_BLOFISH_URL.into()),
        tmdb_key_given: crate::env("TMDB_API_KEY").is_some() || crate::local::has_built_in_key(),
        downloads_built_in: s.downloads_built_in().await,
        downloads_tmdb_key_given: blofish_server::tmdb_key_built_in() || crate::local::given_tmdb_key().is_some(),
        library_updated_at: lib.updated_at.clone(),
        library_error: lib.error.clone(),
        needs_profile: user.as_ref().is_some_and(|u| !u.picked),
        live_tv: match &user {
            Some(u) if u.picked => crate::livetv::available(&s, u).await?,
            _ => false,
        },
        user,
    }))
}

/// The signed-in person, if someone is.
pub async fn user_of(s: &AppState, jar: &CookieJar) -> AppResult<Option<User>> {
    match jar.get(COOKIE) {
        Some(c) => user_for(s, c.value()).await,
        None => Ok(None),
    }
}

#[derive(Deserialize)]
struct Setup {
    /// "local" (Playfish's own folders), "builtin" (Playfish finds and downloads titles too: the
    /// built-in Blofish's library, in the folders given), or "blofish" (another Blofish's).
    #[serde(default = "blofish")]
    source: String,
    #[serde(default)]
    blofish_url: String,
    #[serde(default)]
    api_key: String,
    username: String,
    password: String,
    /// Playfish's own: its first libraries. Built in: the folders for movies, series and music.
    #[serde(default)]
    libraries: Vec<crate::local::MediaLibrary>,
    /// Playfish's own: a TMDB key, for posters and details (optional).
    #[serde(default)]
    tmdb_api_key: Option<String>,
}

fn blofish() -> String {
    "blofish".into()
}

/// Sets Playfish up: where its library comes from (a Blofish, with its address and an API key
/// made there; or media folders Playfish scans itself) and, the first time, Playfish's first admin
/// account with the username and password given. After that it takes an admin's: signed in, or
/// the username and password of one.
async fn setup(State(s): State<AppState>, jar: CookieJar, Json(b): Json<Setup>) -> AppResult<(CookieJar, Json<User>)> {
    let first = !crate::accounts::any(&s.db).await?;
    let me = user_of(&s, &jar).await?.filter(|u| u.account_role == "admin");
    let admin = match (first, me) {
        (true, _) => None,
        (false, Some(u)) => Some(crate::accounts::Account { user_id: u.account_id, username: u.account_name, role: u.account_role }),
        (false, None) => {
            let a = crate::accounts::sign_in(&s, &b.username, &b.password).await?.ok_or_else(|| bad("wrong username or password"))?;
            if a.role != "admin" {
                return Err(bad(format!("{} isn't an admin in Playfish", a.username)));
            }
            Some(a)
        }
    };
    if first {
        crate::accounts::check_username(&b.username)?;
        crate::accounts::hash_password(&b.password)?;
    }
    // (Everything is checked before anything is saved: a mistake leaves nothing half done.)
    let admin = match b.source.as_str() {
        "local" => {
            no_history_elsewhere(&s, "local").await?;
            let mut libs = vec![];
            for l in &b.libraries {
                let l = crate::local::check_library(&s.db, l).await.map_err(bad)?;
                if let Some(o) = libs.iter().find(|o: &&crate::local::MediaLibrary| {
                    o.folders.iter().any(|f| l.folders.iter().any(|g| f == g || libfish_scan::disk::under(f, g) || libfish_scan::disk::under(g, f)))
                }) {
                    return Err(bad(format!("{} and {} share folders: choose different ones", o.name, l.name)));
                }
                libs.push(l);
            }
            let have: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM media_libraries").fetch_one(&s.db).await?;
            if libs.is_empty() && have == 0 {
                return Err(bad("choose a folder for at least one library"));
            }
            let key = b.tmdb_api_key.as_deref().map(str::trim).filter(|k| !k.is_empty());
            if let Some(key) = key {
                let http = reqwest::Client::builder().user_agent(crate::USER_AGENT).build().map_err(|e| AppError::Internal(e.into()))?;
                libfish_scan::tmdb::Tmdb::new(http, key).test().await.map_err(|e| bad(format!("TMDB didn't take that key ({e:#})")))?;
            }
            let admin = match admin {
                Some(a) => a,
                None => crate::accounts::create(&s.db, &b.username, &b.password, "admin").await?,
            };
            for l in &libs {
                crate::local::save_library(&s.db, l).await?;
            }
            if let Some(key) = key {
                db::set_setting(&s.db, "tmdb_api_key", key).await?;
            }
            s.use_local().await.map_err(AppError::Internal)?;
            tracing::info!("playing Playfish's own library ({} libraries added by {})", libs.len(), admin.username);
            admin
        }
        "blofish" => {
            no_history_elsewhere(&s, "blofish").await?;
            let client = BlofishClient::new(&b.blofish_url, &b.api_key, crate::USER_AGENT).map_err(|e| bad(e.to_string()))?;
            client.check().await.map_err(|e| bad(format!("{e:#}")))?;
            let admin = match admin {
                Some(a) => a,
                None => crate::accounts::create(&s.db, &b.username, &b.password, "admin").await?,
            };
            s.connect(client, &b.api_key).await.map_err(AppError::Internal)?;
            tracing::info!("connected to Blofish at {} (by {})", b.blofish_url.trim(), admin.username);
            admin
        }
        "builtin" => {
            no_history_elsewhere(&s, "blofish").await?;
            let mut folders = vec![];
            for l in &b.libraries {
                let kind = match l.kind.as_str() {
                    k @ ("movie" | "tv" | "music") => k,
                    _ => return Err(bad("the folders are for movies, series or music")),
                };
                for f in l.folders.iter().map(|f| f.trim().trim_end_matches('/')).filter(|f| !f.is_empty()) {
                    if !f.starts_with('/') {
                        return Err(bad(format!("{f}: give the whole path, e.g. /data/movies")));
                    }
                    folders.push((kind, f.to_string()));
                }
            }
            if folders.is_empty() {
                return Err(bad("choose a folder for at least one library"));
            }
            let tmdb_key = b.tmdb_api_key.as_deref().map(str::trim).filter(|k| !k.is_empty()).map(str::to_string).or_else(crate::local::given_tmdb_key);
            let admin = match admin {
                Some(a) => a,
                None => crate::accounts::create(&s.db, &b.username, &b.password, "admin").await?,
            };
            db::set_setting(&s.db, "downloads", "builtin").await?;
            let url = s.start_downloads().await.map_err(AppError::Internal)?;
            let setup = crate::downloads::SetUp { admin: &admin.username, folders: &folders, tmdb_key };
            let key = crate::downloads::set_up(&s.db, &url, setup).await.map_err(|e| bad(format!("setting up downloading: {e:#}")))?;
            let client = BlofishClient::new(&url, &key, crate::USER_AGENT).map_err(|e| AppError::Internal(e.into()))?;
            s.connect(client, &key).await.map_err(AppError::Internal)?;
            tracing::info!("downloading built in, set up by {} ({} folders)", admin.username, folders.len());
            admin
        }
        _ => return Err(bad("the library comes from Playfish's own folders, or Playfish finds and downloads it too")),
    };
    let c = session_cookie(&s, &admin).await?;
    Ok((jar.add(c), Json(signed_in(&admin))))
}

/// Watch history belongs to the library it was made in (its ids): Playfish doesn't move it to
/// another kind of library yet, so it won't switch while there's any.
async fn no_history_elsewhere(s: &AppState, to: &str) -> AppResult<()> {
    let Some(now) = s.source().await else { return Ok(()) };
    if now.kind() == to {
        return Ok(());
    }
    let watched: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM progress").fetch_one(&s.db).await?;
    if watched > 0 {
        let from = if now.kind() == "blofish" { "the library it downloads into" } else { "its own media folders" };
        return Err(bad(format!("Playfish has watch history from {from}, and can't move it to another library yet")));
    }
    Ok(())
}

/// The answer to a sign-in (the main profile; the web app asks for the status next).
fn signed_in(u: &crate::accounts::Account) -> User {
    User {
        user_id: u.user_id,
        username: u.username.clone(),
        role: u.role.clone(),
        account_id: u.user_id,
        account_name: u.username.clone(),
        account_role: u.role.clone(),
        main: true,
        color: "#3cc8c0".into(),
        // (The status that follows has the account's own.)
        explore: u.role == "admin",
        downloads: u.role == "admin",
        picked: false,
    }
}

#[derive(Deserialize)]
struct Credentials {
    username: String,
    password: String,
}

/// Signs in with a Playfish account.
async fn login(State(s): State<AppState>, jar: CookieJar, Json(b): Json<Credentials>) -> AppResult<(CookieJar, Json<User>)> {
    let user = crate::accounts::sign_in(&s, &b.username, &b.password).await?.ok_or_else(|| bad("wrong username or password"))?;
    let c = session_cookie(&s, &user).await?;
    Ok((jar.add(c), Json(signed_in(&user))))
}

#[derive(Deserialize)]
struct NewPassword {
    current: String,
    new: String,
}

/// Changes the signed-in account's own password (with the one it has now).
async fn change_password(State(s): State<AppState>, SignedIn(u): SignedIn, jar: CookieJar, Json(b): Json<NewPassword>) -> AppResult<StatusCode> {
    crate::accounts::sign_in(&s, &u.account_name, &b.current).await?.ok_or_else(|| bad("that isn't your password now"))?;
    crate::accounts::set_password(&s.db, u.account_id, &b.new).await?;
    // (Signed out everywhere else.)
    let token = session_token(&jar).await.unwrap_or_default();
    sqlx::query("DELETE FROM sessions WHERE user_id = ? AND token != ?").bind(u.account_id).bind(token).execute(&s.db).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn logout(State(s): State<AppState>, jar: CookieJar) -> AppResult<(CookieJar, StatusCode)> {
    if let Some(c) = jar.get(COOKIE) {
        sqlx::query("DELETE FROM sessions WHERE token = ?").bind(c.value()).execute(&s.db).await?;
    }
    Ok((jar.remove(Cookie::build(COOKIE).path("/")), StatusCode::NO_CONTENT))
}

// ------------------------------------------------------------------ the library

/// What the signed-in person may see (see access.rs). What they may not is "not found".
pub struct Guard {
    pub access: crate::access::Access,
    snap: std::sync::Arc<crate::library::Snapshot>,
}

impl Guard {
    pub async fn of(s: &AppState, u: &User) -> AppResult<Guard> {
        Ok(Guard { access: crate::access::for_user(&s.db, u).await?, snap: s.snapshot().await })
    }
    fn view(&self) -> crate::access::View<'_> {
        crate::access::View::new(&self.access, &self.snap)
    }
    fn check(ok: bool) -> AppResult<()> {
        if ok { Ok(()) } else { Err(AppError::NotFound) }
    }
    pub fn movie(&self, id: i64) -> AppResult<()> {
        Self::check(self.access.unlimited() || self.view().movie_ok(&self.snap, id))
    }
    pub fn series(&self, id: i64) -> AppResult<()> {
        Self::check(self.access.unlimited() || self.view().series_ok(&self.snap, id))
    }
    pub fn artist(&self, id: i64) -> AppResult<()> {
        Self::check(self.access.unlimited() || self.view().artist_ok(&self.snap, id))
    }
    /// The audiobooks they may listen to.
    pub fn audiobooks(&self) -> Vec<libfish_model::BookEntry> {
        let v = self.view();
        self.snap.audiobooks.iter().filter(|b| self.access.unlimited() || v.audiobook_ok(b)).cloned().collect()
    }
    /// An audiobook they may listen to.
    pub fn audiobook(&self, id: i64) -> AppResult<libfish_model::BookEntry> {
        self.audiobooks().into_iter().find(|b| b.book.id == id).ok_or(AppError::NotFound)
    }

    /// Whether a root folder's library isn't one kept off the Home screen.
    fn folder_on_home(&self, off_home: &std::collections::HashSet<i64>, root_folder_id: i64) -> bool {
        off_home.is_empty() || !self.snap.libraries.iter().any(|l| off_home.contains(&l.id) && l.root_folders.iter().any(|r| r.id == root_folder_id))
    }

    /// A movie for the Home screen: one they may watch, from a library that's on Home.
    pub fn home_movie(&self, off_home: &std::collections::HashSet<i64>, id: i64) -> bool {
        self.movie(id).is_ok() && self.snap.movies.iter().find(|m| m.id == id).is_some_and(|m| self.folder_on_home(off_home, m.root_folder_id))
    }

    /// A series for the Home screen (see home_movie).
    pub fn home_series(&self, off_home: &std::collections::HashSet<i64>, id: i64) -> bool {
        self.series(id).is_ok() && self.snap.series.iter().find(|x| x.id == id).is_some_and(|x| self.folder_on_home(off_home, x.root_folder_id))
    }
}

/// A library, with Playfish's own setting for it.
#[derive(Serialize)]
struct LibraryOut {
    #[serde(flatten)]
    library: Library,
    /// Its titles are on the Home screen.
    on_home: bool,
}

async fn libraries(State(s): State<AppState>, CurrentUser(u): CurrentUser) -> AppResult<Json<Vec<LibraryOut>>> {
    let g = Guard::of(&s, &u).await?;
    let off_home = crate::libraries::off_home(&s.db).await?;
    let v = g.view();
    Ok(Json(g.snap.libraries.iter().filter(|l| v.library_ok(l.id)).map(|l| LibraryOut { library: l.clone(), on_home: !off_home.contains(&l.id) }).collect()))
}

async fn movies(State(s): State<AppState>, CurrentUser(u): CurrentUser) -> AppResult<Json<Vec<Movie>>> {
    let g = Guard::of(&s, &u).await?;
    if g.access.unlimited() {
        return Ok(Json(g.snap.movies.clone()));
    }
    let v = g.view();
    Ok(Json(g.snap.movies.iter().filter(|m| v.title_ok(m.root_folder_id, m.facts.certification.as_deref())).cloned().collect()))
}

async fn series(State(s): State<AppState>, CurrentUser(u): CurrentUser) -> AppResult<Json<Vec<Series>>> {
    let g = Guard::of(&s, &u).await?;
    if g.access.unlimited() {
        return Ok(Json(g.snap.series.clone()));
    }
    let v = g.view();
    Ok(Json(g.snap.series.iter().filter(|x| v.title_ok(x.root_folder_id, x.facts.certification.as_deref())).cloned().collect()))
}

async fn artists(State(s): State<AppState>, CurrentUser(u): CurrentUser) -> AppResult<Json<Vec<Artist>>> {
    let g = Guard::of(&s, &u).await?;
    let v = g.view();
    Ok(Json(g.snap.artists.iter().filter(|a| g.access.unlimited() || v.artist_ok(&g.snap, a.id)).cloned().collect()))
}

async fn movie(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path(id): Path<i64>) -> AppResult<Json<Movie>> {
    Guard::of(&s, &u).await?.movie(id)?;
    Ok(Json(s.client().await?.movie(id).await?))
}

async fn series_detail(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path(id): Path<i64>) -> AppResult<Json<SeriesDetail>> {
    Guard::of(&s, &u).await?.series(id)?;
    Ok(Json(s.client().await?.series_detail(id).await?))
}

async fn episode(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path(id): Path<i64>) -> AppResult<Json<Episode>> {
    let e = s.client().await?.episode(id).await?;
    Guard::of(&s, &u).await?.series(e.series_id)?;
    Ok(Json(e))
}

async fn artist(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path(id): Path<i64>) -> AppResult<Json<ArtistDetail>> {
    Guard::of(&s, &u).await?.artist(id)?;
    Ok(Json(s.client().await?.artist(id).await?))
}

async fn album(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path(id): Path<i64>) -> AppResult<Json<AlbumDetail>> {
    let a = s.client().await?.album(id).await?;
    Guard::of(&s, &u).await?.artist(a.album.artist_id)?;
    Ok(Json(a))
}

#[derive(Deserialize)]
struct WidthQ {
    #[serde(default)]
    w: u32,
}

/// An album's cover from its folder: through Blofish (which resizes and caches it), or from the
/// album's folder in Playfish's own library.
async fn album_cover(State(s): State<AppState>, _u: CurrentUser, Path(id): Path<i64>, Query(q): Query<WidthQ>) -> AppResult<Response> {
    match s.client().await? {
        Source::Blofish(_) => blofish_picture(&s, &format!("/albums/{id}/cover?w={}", q.w)).await,
        Source::Local(l) => {
            let dir = l.album_dir(id).await?;
            let cover = tokio::task::spawn_blocking(move || libfish_images::folder_cover(&dir)).await.ok().flatten().ok_or(AppError::NotFound)?;
            local_picture(&s, &cover, q.w).await
        }
    }
}

/// The picture of a movie that isn't on TMDB: a frame from its video, made (and kept) by Blofish
/// or Playfish. Only for whoever may see the movie.
async fn movie_frame(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path(id): Path<i64>, Query(q): Query<WidthQ>) -> AppResult<Response> {
    Guard::of(&s, &u).await?.movie(id)?;
    match s.client().await? {
        Source::Blofish(_) => blofish_picture(&s, &format!("/movies/{id}/frame?w={}", q.w)).await,
        Source::Local(l) => local_picture(&s, &l.movie_frame(id).await?.ok_or(AppError::NotFound)?, q.w).await,
    }
}

/// The picture of a series that isn't on TMDB, in Playfish's own library: a frame of its first episode.
async fn series_frame(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path(id): Path<i64>, Query(q): Query<WidthQ>) -> AppResult<Response> {
    Guard::of(&s, &u).await?.series(id)?;
    let l = s.local().await.ok_or(AppError::NotFound)?;
    local_picture(&s, &l.series_frame(id).await?.ok_or(AppError::NotFound)?, q.w).await
}

/// A picture file, through Playfish's cache (resized for `w`).
async fn local_picture(s: &AppState, path: &std::path::Path, w: u32) -> AppResult<Response> {
    let bytes = s.images.local(path, libfish_images::snap(w)).await.map_err(|_| AppError::NotFound)?;
    Ok(libfish_images::response(bytes, 86400))
}

/// A picture Blofish serves (`path` under its /api), passed on.
pub async fn blofish_picture(s: &AppState, path: &str) -> AppResult<Response> {
    let r = s.blofish().await.ok_or(AppError::NotFound)?.get_raw(path).await?;
    if !r.status().is_success() {
        return Err(AppError::NotFound);
    }
    let ty = r.headers().get(header::CONTENT_TYPE).cloned();
    let bytes = r.bytes().await.map_err(|e| AppError::Blofish(e.to_string()))?;
    let mut res = libfish_images::response(bytes.to_vec(), 86400);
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
    match s.images.remote(&q.u, libfish_images::snap(q.w)).await {
        Ok(bytes) => Ok(libfish_images::response(bytes, 365 * 86400)),
        Err(libfish_images::Miss::NotAllowed) => Err(bad("not an image host Playfish fetches from")),
        Err(libfish_images::Miss::NotFound) => Ok((StatusCode::NOT_FOUND, [(header::CACHE_CONTROL, "private, max-age=3600")]).into_response()),
    }
}

// ------------------------------------------------------------------ playing

async fn stream_movie(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path(id): Path<i64>, req: Request) -> AppResult<Response> {
    Guard::of(&s, &u).await?.movie(id)?;
    s.playing.check_not_stopped(u.user_id, "movie", id)?;
    let m = s.client().await?.movie(id).await?;
    let f = m.file.ok_or(AppError::NotFound)?;
    stream::file(&s, &f.path, req).await
}

async fn stream_episode(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path(id): Path<i64>, req: Request) -> AppResult<Response> {
    let e = s.client().await?.episode(id).await?;
    Guard::of(&s, &u).await?.series(e.series_id)?;
    s.playing.check_not_stopped(u.user_id, "episode", id)?;
    let f = e.file.ok_or(AppError::NotFound)?;
    stream::file(&s, &f.path, req).await
}

async fn stream_track(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path((album, track)): Path<(i64, i64)>, req: Request) -> AppResult<Response> {
    let a = s.client().await?.album(album).await?;
    Guard::of(&s, &u).await?.artist(a.album.artist_id)?;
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
    #[serde(default)]
    choice: crate::transcode::Choice,
}

/// A movie's or an episode's file, as this container sees it, and its direct stream URL.
async fn media_file(s: &AppState, u: &User, kind: &str, id: i64) -> AppResult<(std::path::PathBuf, String)> {
    // (A Live TV recording: Playfish's own file.)
    if kind == "recording" {
        return Ok((crate::recordings::file_of(s, u, id).await?, format!("/api/stream/recording/{id}")));
    }
    let client = s.client().await?;
    let guard = Guard::of(s, u).await?;
    let (file, direct_url) = match kind {
        "movie" => {
            guard.movie(id)?;
            (client.movie(id).await?.file, format!("/api/stream/movie/{id}"))
        }
        "episode" => {
            let e = client.episode(id).await?;
            guard.series(e.series_id)?;
            (e.file, format!("/api/stream/episode/{id}"))
        }
        _ => return Err(AppError::NotFound),
    };
    Ok((s.local_path(&file.ok_or(AppError::NotFound)?.path), direct_url))
}

async fn probe_of(path: &std::path::Path) -> AppResult<crate::transcode::Probe> {
    crate::transcode::probe(path).await.map_err(|e| {
        tracing::warn!("probe {}: {e:#}", path.display());
        AppError::NotFound
    })
}

#[derive(Serialize)]
struct AudioTrack {
    index: u32,
    label: String,
    language: Option<String>,
    codec: String,
    channels: u32,
    default: bool,
}

#[derive(Serialize)]
struct SubtitleTrack {
    /// "e<index>" for a track inside the file, "f<n>" for a file beside it.
    id: String,
    label: String,
    language: Option<String>,
    forced: bool,
    sdh: bool,
    default: bool,
    /// Text (shown over the video); pictures are drawn into it, which means converting.
    text: bool,
    /// Where the WebVTT is, for files beside the video.
    url: Option<String>,
}

#[derive(Serialize)]
struct Tracks {
    duration: f64,
    audio: Vec<AudioTrack>,
    subtitles: Vec<SubtitleTrack>,
    chapters: Vec<crate::transcode::Chapter>,
}

fn lang_label(code: Option<&str>) -> String {
    code.and_then(crate::subtitles::language_name)
        .map(String::from)
        .or_else(|| code.filter(|c| *c != "und").map(str::to_uppercase))
        .unwrap_or_else(|| "Unknown".into())
}

/// The sound tracks and subtitles of a movie or an episode.
async fn tracks(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path((kind, id)): Path<(String, i64)>) -> AppResult<Json<Tracks>> {
    let (path, _) = media_file(&s, &u, &kind, id).await?;
    let probe = probe_of(&path).await?;
    let audio = probe
        .audio
        .iter()
        .map(|a| {
            let ch = match a.channels {
                1 => "Mono".to_string(),
                2 => "Stereo".to_string(),
                6 => "5.1".to_string(),
                8 => "7.1".to_string(),
                n => format!("{n} ch"),
            };
            AudioTrack {
                label: format!("{} ({} {ch})", lang_label(a.language.as_deref()), crate::transcode::codec_name(&a.codec)),
                index: a.index,
                language: a.language.as_deref().and_then(crate::subtitles::language_code).or(a.language.clone()),
                codec: a.codec.clone(),
                channels: a.channels,
                default: a.default,
            }
        })
        .collect();
    let mut subtitles: Vec<SubtitleTrack> = probe
        .subtitles
        .iter()
        .map(|t| {
            let mut label = lang_label(t.language.as_deref());
            if let Some(title) = t.title.as_deref().filter(|x| !x.trim().is_empty() && !x.eq_ignore_ascii_case(&label)) {
                label = format!("{label} – {title}");
            } else if t.forced {
                label.push_str(" (forced)");
            }
            let sdh = t.title.as_deref().is_some_and(|x| {
                let l = x.to_lowercase();
                l.contains("sdh") || l.contains("hearing")
            });
            SubtitleTrack {
                id: format!("e{}", t.index),
                label,
                language: t.language.as_deref().and_then(crate::subtitles::language_code).or(t.language.clone()),
                forced: t.forced,
                sdh,
                default: t.default,
                text: t.text,
                url: None,
            }
        })
        .collect();
    let side = tokio::task::spawn_blocking({
        let p = path.clone();
        move || crate::subtitles::sidecars(&p)
    })
    .await
    .map_err(|e| AppError::Internal(e.into()))?;
    for (n, f) in side.iter().enumerate() {
        let mut label = lang_label(f.language.as_deref());
        if f.forced {
            label.push_str(" (forced)");
        } else if f.sdh {
            label.push_str(" (SDH)");
        }
        subtitles.push(SubtitleTrack {
            id: format!("f{n}"),
            label: format!("{label} – file"),
            language: f.language.clone(),
            forced: f.forced,
            sdh: f.sdh,
            default: false,
            text: true,
            url: Some(format!("/api/subtitles/{kind}/{id}/{n}.vtt")),
        });
    }
    Ok(Json(Tracks { duration: probe.duration, audio, subtitles, chapters: probe.chapters.clone() }))
}

/// A subtitle file beside a movie or an episode, as WebVTT.
async fn subtitle_file(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path((kind, id, file)): Path<(String, i64, String)>) -> AppResult<Response> {
    let n: usize = file.strip_suffix(".vtt").and_then(|n| n.parse().ok()).ok_or(AppError::NotFound)?;
    let (path, _) = media_file(&s, &u, &kind, id).await?;
    let side = tokio::task::spawn_blocking(move || crate::subtitles::sidecars(&path)).await.map_err(|e| AppError::Internal(e.into()))?;
    let f = side.get(n).ok_or(AppError::NotFound)?;
    let vtt = crate::subtitles::to_vtt(&f.path, None).await.map_err(|e| {
        tracing::warn!("subtitles {}: {e:#}", f.path.display());
        AppError::NotFound
    })?;
    Ok(([(header::CONTENT_TYPE, "text/vtt; charset=utf-8"), (header::CACHE_CONTROL, "private, max-age=3600")], vtt).into_response())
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
/// The device and address a request comes from, for Now playing.
fn client_of(headers: &axum::http::HeaderMap, addr: std::net::SocketAddr) -> (String, String) {
    let ua = headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or("");
    let forwarded = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()).and_then(|v| v.split(',').next()).map(|v| v.trim().to_string());
    (crate::playing::client_name(ua), forwarded.unwrap_or_else(|| addr.ip().to_string()))
}

#[allow(clippy::too_many_arguments)]
async fn playback(
    State(s): State<AppState>,
    CurrentUser(u): CurrentUser,
    Path((kind, id)): Path<(String, i64)>,
    headers: axum::http::HeaderMap,
    axum::extract::ConnectInfo(addr): axum::extract::ConnectInfo<std::net::SocketAddr>,
    Json(b): Json<PlaybackReq>,
) -> AppResult<Json<PlaybackInfo>> {
    let (client, address) = client_of(&headers, addr);
    let (path, direct_url) = media_file(&s, &u, &kind, id).await?;
    s.playing.check_not_stopped(u.user_id, &kind, id)?;
    let probe = probe_of(&path).await?;
    // Never better than the person's own limit.
    let access = crate::access::for_user(&s.db, &u).await?;
    let mut choice = b.choice.clone();
    choice.quality = choice.quality.worse(access.max_quality);
    let mut plan = crate::transcode::plan(&probe, &path, &b.caps, &choice);
    let tc = s.transcoder().await;
    plan.preset = tc.preset.clone();
    plan.crf = tc.crf;
    let start = b.start.clamp(0.0, (probe.duration - 1.0).max(0.0));
    let stream = |mode: &'static str, summary: &str, session: Option<String>| crate::playing::Start {
        user_id: u.user_id,
        username: u.username.clone(),
        kind: kind.clone(),
        item_id: id,
        position: start,
        duration: probe.duration,
        mode,
        summary: summary.to_string(),
        session,
        client: client.clone(),
        address: address.clone(),
    };
    if plan.direct {
        s.playing.start(stream("direct", &plan.summary, None));
        return Ok(Json(PlaybackInfo {
            mode: "direct",
            url: direct_url,
            session: None,
            start,
            duration: probe.duration,
            summary: plan.summary,
            video: plan.video,
            audio: plan.audio,
        }));
    }
    let converts = plan.video == crate::transcode::Video::Convert;
    if converts && tc.max_conversions > 0 && s.transcodes.converting(Some((u.user_id, &format!("{kind}:{id}")))) >= tc.max_conversions as usize {
        return Err(AppError::Busy(format!(
            "Playfish is already converting {} video{} (the most it's set to). Try again in a while, or pick a lower quality or other subtitles, which may not need converting.",
            tc.max_conversions,
            if tc.max_conversions == 1 { "" } else { "s" }
        )));
    }
    let accel = s.accel().await.filter(|_| converts);
    let session = s.transcodes.start(u.user_id, format!("{kind}:{id}"), &path, &probe, &plan, start, accel.as_ref()).await.map_err(AppError::Internal)?;
    let summary = match &accel {
        Some(a) => format!("{} (on the {})", plan.summary, a.kind.label()),
        None => plan.summary,
    };
    s.playing.start(stream(
        if converts || plan.audio == crate::transcode::Audio::Convert { "convert" } else { "repackage" },
        &summary,
        Some(session.id.clone()),
    ));
    Ok(Json(PlaybackInfo {
        mode: "hls",
        url: format!("/api/hls/{}/index.m3u8", session.id),
        session: Some(session.id.clone()),
        start,
        duration: probe.duration,
        summary,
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

// ------------------------------------------------------------------ previews, intros, credits, trailers

/// The timeline's preview thumbnails (202 while they're being made; asking starts it).
async fn preview_manifest(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path((kind, id)): Path<(String, i64)>) -> AppResult<Response> {
    let (path, _) = media_file(&s, &u, &kind, id).await?;
    if !s.transcoder().await.previews {
        return Err(AppError::NotFound);
    }
    let probe = probe_of(&path).await?;
    Ok(match s.analysis.previews(&path, &probe) {
        Some(m) => Json(m).into_response(),
        None => (StatusCode::ACCEPTED, Json(serde_json::json!({ "pending": true }))).into_response(),
    })
}

async fn preview_sheet(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path((kind, id, sheet)): Path<(String, i64, String)>) -> AppResult<Response> {
    let n: u32 = sheet.strip_suffix(".jpg").and_then(|n| n.parse().ok()).ok_or(AppError::NotFound)?;
    let (path, _) = media_file(&s, &u, &kind, id).await?;
    let file = s.analysis.sheet(&path, n).ok_or(AppError::NotFound)?;
    let bytes = tokio::fs::read(file).await.map_err(|e| AppError::Internal(e.into()))?;
    Ok(([(header::CONTENT_TYPE, "image/jpeg"), (header::CACHE_CONTROL, "private, max-age=86400")], bytes).into_response())
}

#[derive(Serialize)]
struct Span {
    start: f64,
    end: f64,
}

#[derive(Serialize)]
struct Markers {
    intro: Option<Span>,
    credits: Option<Span>,
    /// Still being looked for (ask again later).
    pending: bool,
}

fn spans(m: crate::analysis::Markers, pending: bool) -> Markers {
    let span = |a: Option<f64>, b: Option<f64>| a.zip(b).map(|(start, end)| Span { start, end });
    Markers { intro: span(m.intro_start, m.intro_end), credits: span(m.credits_start, m.credits_end), pending }
}

/// Where a title's intro and credits are: from its chapters, or (for episodes) found by
/// comparing its season's episodes, which asking starts.
async fn markers(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path((kind, id)): Path<(String, i64)>) -> AppResult<Json<Markers>> {
    let (path, _) = media_file(&s, &u, &kind, id).await?;
    let probe = probe_of(&path).await?;
    let chapters = crate::analysis::from_chapters(&probe);
    if chapters.intro_start.is_some() || chapters.credits_start.is_some() || kind != "episode" {
        return Ok(Json(spans(chapters, false)));
    }
    let key = crate::analysis::file_key(&path).ok_or(AppError::NotFound)?;
    if let Some(m) = crate::analysis::markers(&s.db, &key).await? {
        return Ok(Json(spans(m, false)));
    }
    if !s.transcoder().await.markers {
        return Ok(Json(spans(chapters, false)));
    }
    // Look at the whole season, in the background.
    let client = s.client().await?;
    let e = client.episode(id).await?;
    let season_key = format!("{}:{}", e.series_id, e.season);
    if !s.analysis.busy_with(&format!("season {season_key}")) {
        let state = s.clone();
        tokio::spawn(async move {
            let Ok(detail) = client.series_detail(e.series_id).await else { return };
            let mut list: Vec<&libfish_model::Episode> =
                detail.seasons.iter().filter(|g| g.season == e.season).flat_map(|g| &g.episodes).filter(|x| x.file.is_some()).collect();
            list.sort_by_key(|x| x.episode);
            let mut episodes = vec![];
            for x in list {
                let p = state.local_path(&x.file.as_ref().unwrap().path);
                let (Some(key), Ok(probe)) = (crate::analysis::file_key(&p), crate::transcode::probe(&p).await) else { continue };
                episodes.push(crate::analysis::SeasonEpisode { path: p, key, duration: probe.duration });
            }
            state.analysis.season(season_key, episodes);
        });
    }
    Ok(Json(Markers { intro: None, credits: None, pending: true }))
}

#[derive(Serialize)]
struct TrailerInfo {
    /// A trailer file beside the movie, to stream.
    local: Option<String>,
    /// A YouTube video id (from TMDB).
    youtube: Option<String>,
    name: Option<String>,
}

/// A movie's trailer file: "<movie>-trailer.mkv", "trailer.mp4", or a video in a Trailers folder.
fn local_trailer(movie: &std::path::Path) -> Option<std::path::PathBuf> {
    let dir = movie.parent()?;
    let video = |p: &std::path::Path| {
        p.extension().and_then(|e| e.to_str()).is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "mkv" | "mp4" | "m4v" | "mov" | "webm" | "avi"))
    };
    let files = |d: &std::path::Path| -> Vec<std::path::PathBuf> {
        let mut v: Vec<_> = std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_file() && video(p)).collect();
        v.sort();
        v
    };
    let named = files(dir).into_iter().find(|p| {
        let stem = p.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
        stem == "trailer" || stem.ends_with("-trailer") || stem.ends_with(".trailer")
    });
    named.or_else(|| {
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .find(|p| p.is_dir() && p.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case("trailers")))
            .and_then(|d| files(&d).into_iter().next())
    })
}

async fn trailer(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path((kind, id)): Path<(String, i64)>) -> AppResult<Json<TrailerInfo>> {
    let guard = Guard::of(&s, &u).await?;
    let client = s.client().await?;
    let path = match kind.as_str() {
        "movie" => {
            guard.movie(id)?;
            client.movie(id).await?.file.map(|f| s.local_path(&f.path))
        }
        "series" => {
            guard.series(id)?;
            None
        }
        _ => return Err(AppError::NotFound),
    };
    let local = match path {
        Some(p) => tokio::task::spawn_blocking(move || local_trailer(&p)).await.ok().flatten().map(|_| format!("/api/trailer-file/movie/{id}")),
        None => None,
    };
    let yt = client.trailer(&kind, id).await;
    Ok(Json(TrailerInfo { local, name: yt.as_ref().map(|t| t.name.clone()), youtube: yt.map(|t| t.key) }))
}

async fn trailer_file(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path(id): Path<i64>, req: Request) -> AppResult<Response> {
    Guard::of(&s, &u).await?.movie(id)?;
    let f = s.client().await?.movie(id).await?.file.ok_or(AppError::NotFound)?;
    let movie = s.local_path(&f.path);
    let t = tokio::task::spawn_blocking(move || local_trailer(&movie)).await.ok().flatten().ok_or(AppError::NotFound)?;
    stream::file(&s, &t.display().to_string(), req).await
}

// ------------------------------------------------------------------ playback preferences

/// Someone's playback preferences. Languages are ISO 639-2 codes ("eng").
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Prefs {
    audio_language: Option<String>,
    subtitle_language: Option<String>,
    /// off | forced (only forced subtitles, e.g. for foreign lines) | foreign (when the sound
    /// isn't in the subtitle language) | always
    subtitle_mode: String,
    /// small | medium | large
    subtitle_size: String,
    quality: crate::transcode::Quality,
    autoplay_next: bool,
    /// Home's shelves, in order (None: the standard ones).
    home: Option<Vec<Shelf>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Shelf {
    id: String,
    shown: bool,
}

/// The shelves Home can show.
const SHELVES: &[&str] = &["continue", "next_up", "watchlist", "recent_movies", "recent_series", "recent_music", "top_rated", "playlists", "unseen"];

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            audio_language: None,
            subtitle_language: None,
            subtitle_mode: "forced".into(),
            subtitle_size: "medium".into(),
            quality: crate::transcode::Quality::Original,
            autoplay_next: true,
            home: None,
        }
    }
}

async fn get_prefs(State(s): State<AppState>, CurrentUser(u): CurrentUser) -> AppResult<Json<Prefs>> {
    let json: Option<String> = sqlx::query_scalar("SELECT prefs FROM prefs WHERE user_id = ?").bind(u.user_id).fetch_optional(&s.db).await?;
    Ok(Json(json.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default()))
}

async fn put_prefs(State(s): State<AppState>, CurrentUser(u): CurrentUser, Json(b): Json<Prefs>) -> AppResult<Json<Prefs>> {
    if !["off", "forced", "foreign", "always"].contains(&b.subtitle_mode.as_str()) || !["small", "medium", "large"].contains(&b.subtitle_size.as_str()) {
        return Err(bad("unknown subtitle mode or size"));
    }
    if let Some(home) = &b.home
        && home.iter().any(|x| !SHELVES.contains(&x.id.as_str()))
    {
        return Err(bad("unknown Home shelf"));
    }
    sqlx::query("INSERT INTO prefs (user_id, prefs, updated_at) VALUES (?, ?, ?) ON CONFLICT (user_id) DO UPDATE SET prefs = excluded.prefs, updated_at = excluded.updated_at")
        .bind(u.user_id)
        .bind(serde_json::to_string(&b).map_err(|e| AppError::Internal(e.into()))?)
        .bind(db::now())
        .execute(&s.db)
        .await?;
    Ok(Json(b))
}

// ------------------------------------------------------------------ GPU settings (admins)

#[derive(Serialize)]
struct GpuView {
    #[serde(flatten)]
    state: crate::state::GpuState,
    /// Render devices in the container.
    devices: Vec<String>,
    /// What video is converted on now (None: the CPU).
    active: Option<crate::hwaccel::Accel>,
    active_label: String,
}

fn admin(u: &User) -> AppResult<()> {
    if u.role == "admin" { Ok(()) } else { Err(AppError::Forbidden) }
}

async fn gpu_view(s: &AppState) -> GpuView {
    let active = s.accel().await;
    GpuView {
        state: s.gpu.read().await.clone(),
        devices: crate::hwaccel::render_devices(),
        active_label: active.as_ref().map_or("CPU".to_string(), |a| match &a.device {
            Some(d) => format!("{} ({d})", a.kind.label()),
            None => a.kind.label().to_string(),
        }),
        active,
    }
}

async fn gpu_settings(State(s): State<AppState>, CurrentUser(u): CurrentUser) -> AppResult<Json<GpuView>> {
    admin(&u)?;
    Ok(Json(gpu_view(&s).await))
}

#[derive(Deserialize)]
struct SetGpu {
    mode: crate::hwaccel::Mode,
    #[serde(default)]
    device: Option<String>,
}

async fn set_gpu(State(s): State<AppState>, CurrentUser(u): CurrentUser, Json(b): Json<SetGpu>) -> AppResult<Json<GpuView>> {
    admin(&u)?;
    let device = b.device.filter(|d| !d.is_empty());
    if let Some(d) = &device
        && !crate::hwaccel::render_devices().contains(d)
    {
        return Err(bad(format!("{d} isn't a GPU in Playfish's container")));
    }
    db::set_setting(&s.db, "transcode_hw", b.mode.as_str()).await?;
    db::set_setting(&s.db, "transcode_hw_device", device.as_deref().unwrap_or("")).await?;
    {
        let mut g = s.gpu.write().await;
        g.mode = b.mode;
        g.device = device;
    }
    Ok(Json(gpu_view(&s).await))
}

async fn test_gpus(State(s): State<AppState>, CurrentUser(u): CurrentUser) -> AppResult<Json<GpuView>> {
    admin(&u)?;
    s.test_gpus().await;
    Ok(Json(gpu_view(&s).await))
}

// ------------------------------------------------------------------ where people are

const KINDS: &[&str] = &["movie", "episode", "track", "audiobook", "recording"];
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
    paused: bool,
    #[serde(default)]
    title: String,
    #[serde(default)]
    subtitle: String,
    poster_url: Option<String>,
    series_id: Option<i64>,
}

#[derive(Serialize)]
struct Saved {
    /// An admin stopped this stream: why.
    stopped: Option<String>,
}

async fn save_progress(
    State(s): State<AppState>,
    CurrentUser(u): CurrentUser,
    Path((kind, id)): Path<(String, i64)>,
    Json(b): Json<SaveProgress>,
) -> AppResult<Json<Saved>> {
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
             poster_url = excluded.poster_url, series_id = excluded.series_id, updated_at = excluded.updated_at, hidden = 0",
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
    let stopped = if kind == "track" || kind == "audiobook" {
        None
    } else {
        s.playing.report(u.user_id, &u.username, &kind, id, b.position, b.duration, b.paused, &b.title, &b.subtitle, b.poster_url.as_deref())
    };
    Ok(Json(Saved { stopped }))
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

/// Movies and episodes someone started and hasn't finished, latest first: Home's Continue
/// watching (so not those of libraries kept off Home, nor any they may no longer watch).
async fn continue_watching(State(s): State<AppState>, CurrentUser(u): CurrentUser) -> AppResult<Json<Vec<Progress>>> {
    let all: Vec<Progress> = sqlx::query_as(
        "SELECT * FROM progress WHERE user_id = ? AND kind IN ('movie', 'episode') AND watched = 0 AND hidden = 0 AND position >= 30
         ORDER BY updated_at DESC LIMIT 200",
    )
    .bind(u.user_id)
    .fetch_all(&s.db)
    .await?;
    let g = Guard::of(&s, &u).await?;
    let off_home = crate::libraries::off_home(&s.db).await?;
    let shown = |p: &Progress| match (p.kind.as_str(), p.series_id) {
        ("movie", _) => g.home_movie(&off_home, p.item_id),
        ("episode", Some(series)) => g.home_series(&off_home, series),
        _ => false,
    };
    Ok(Json(all.into_iter().filter(|p| shown(p)).take(20).collect()))
}

/// Everything someone has started or watched (for badges and the Unwatched filter).
async fn all_progress(State(s): State<AppState>, CurrentUser(u): CurrentUser) -> AppResult<Json<Vec<Progress>>> {
    Ok(Json(sqlx::query_as("SELECT * FROM progress WHERE user_id = ?").bind(u.user_id).fetch_all(&s.db).await?))
}
