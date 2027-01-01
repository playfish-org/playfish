// apps/playfish-server/src/livetv.rs
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Live TV: free channels with ads (Pluto TV, Plex), their programme guides, and their streams.

//! Live TV. Free channels paid for by ads, from Pluto TV and Plex, from where the server is: the
//! lineup is the one for the server's country. Pluto needs no account; Plex's need one (free),
//! linked by an admin with a code at plex.tv/link (Plex keeps guest access to its own apps).
//!
//! A channel's playlists come through Playfish (Pluto's only answer pluto.tv's own pages), with
//! the addresses in them made whole; the video itself comes straight from the service. Only
//! playlists Playfish handed out can be fetched through it: their addresses are signed.
//!
//! Live TV is for people without an age limit (a channel has no age rating), and an admin can
//! turn each service off.

use crate::api::{CurrentUser, User};
use crate::db;
use crate::error::{AppError, AppResult, bad};
use crate::state::AppState;
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use axum::{Json, Router};
use futures::StreamExt;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

const PLUTO_BOOT: &str = "https://boot.pluto.tv/v4/start";
const PLUTO_API: &str = "https://api.pluto.tv/v2/channels";
const PLEX_EPG: &str = "https://epg.provider.plex.tv";
const TUBI: &str = "https://tubitv.com";
/// Tubi's guide is asked for again after this (it gives two days of it).
const TUBI_GUIDE_FOR: Duration = Duration::from_secs(3 * 3600);
/// How long a lineup is kept before it's asked for again.
const LINEUP_FOR: Duration = Duration::from_secs(6 * 3600);
/// A lineup that failed is asked for again after this.
const RETRY_AFTER: Duration = Duration::from_secs(120);
/// Pluto's guide (all channels at once): from an hour back to this far ahead, asked for hourly.
const PLUTO_AHEAD: i64 = 14 * 3600;
const PLUTO_GUIDE_FOR: Duration = Duration::from_secs(3600);
/// Plex's guide (a channel's day at a time) is kept this long.
const PLEX_GUIDE_FOR: Duration = Duration::from_secs(3 * 3600);
/// Channels whose guide one request may ask for.
const GUIDE_MAX: usize = 80;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/livetv/channels", get(channels))
        .route("/livetv/guide", get(guide))
        .route("/livetv/favourites/{id}", put(add_favourite).delete(remove_favourite))
        .route("/livetv/play/{id}", get(play))
        .route("/livetv/hls", get(hls))
        .route("/livetv/seg", get(seg))
        .route("/admin/livetv", get(get_settings).put(set_settings))
        .route("/admin/livetv/plex", axum::routing::post(plex_link).delete(plex_unlink))
        .route("/admin/livetv/plex/{pin}", get(plex_linked))
}

// ------------------------------------------------------------------ settings

/// Which services Live TV has (setting "livetv").
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub pluto: bool,
    pub plex: bool,
    pub tubi: bool,
    /// Where recordings go (empty: the recordings folder in Playfish's config folder).
    pub recordings: String,
    /// Recordings leave out the ad breaks (Pluto TV's: its ads come from other addresses).
    pub skip_ads: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { pluto: true, plex: true, tubi: true, recordings: String::new(), skip_ads: true }
    }
}

pub async fn settings(db: &sqlx::SqlitePool) -> AppResult<Settings> {
    Ok(db::setting(db, "livetv").await?.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default())
}

/// Whether this person has Live TV: a service is on, and they have no age limit.
pub async fn available(s: &AppState, u: &User) -> AppResult<bool> {
    let set = settings(&s.db).await?;
    Ok((set.pluto || set.plex) && crate::access::for_user(&s.db, u).await?.max_level >= 4)
}

async fn allowed(s: &AppState, u: &User) -> AppResult<()> {
    if available(s, u).await? { Ok(()) } else { Err(AppError::NotFound) }
}

#[derive(Serialize)]
struct SettingsView {
    #[serde(flatten)]
    set: Settings,
    /// Where recordings go now (the folder set, or the one in the config folder).
    recordings_folder: String,
    /// A Plex account is linked (Plex's channels need one).
    plex_linked: bool,
}

async fn view(s: &AppState) -> AppResult<SettingsView> {
    let set = settings(&s.db).await?;
    let recordings_folder = crate::recordings::folder(s, &set).display().to_string();
    Ok(SettingsView { set, recordings_folder, plex_linked: plex_token(s).await.is_ok() })
}

async fn get_settings(State(s): State<AppState>, CurrentUser(u): CurrentUser) -> AppResult<Json<SettingsView>> {
    admin(&u)?;
    Ok(Json(view(&s).await?))
}

async fn set_settings(State(s): State<AppState>, CurrentUser(u): CurrentUser, Json(mut b): Json<Settings>) -> AppResult<Json<SettingsView>> {
    admin(&u)?;
    b.recordings = b.recordings.trim().trim_end_matches('/').to_string();
    if !b.recordings.is_empty() {
        crate::recordings::check_folder(std::path::Path::new(&b.recordings)).await.map_err(|e| bad(format!("{}: {e}", b.recordings)))?;
    }
    db::set_setting(&s.db, "livetv", &serde_json::to_string(&b).map_err(|e| AppError::Internal(e.into()))?).await?;
    *s.live.lineup.lock().await = None;
    Ok(Json(view(&s).await?))
}

#[derive(Serialize)]
struct Pin {
    id: i64,
    /// What to enter at plex.tv/link.
    code: String,
}

/// Starts linking a Plex account: a code for the admin to enter at plex.tv/link.
async fn plex_link(State(s): State<AppState>, CurrentUser(u): CurrentUser) -> AppResult<Json<Pin>> {
    admin(&u)?;
    let device = device_id(&s).await?;
    let r: Value = plex(s.live.http.post("https://plex.tv/api/v2/pins"), &device)
        .query(&[("strong", "false")])
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| AppError::Internal(e.into()))?
        .json()
        .await
        .map_err(|e| AppError::Internal(e.into()))?;
    let id = r.get("id").and_then(Value::as_i64).ok_or_else(|| AppError::Internal(anyhow::anyhow!("no pin in Plex's answer")))?;
    Ok(Json(Pin { id, code: str_of(&r, &["code"]).unwrap_or_default() }))
}

/// Whether the code was entered: then the account is linked (and its token kept).
async fn plex_linked(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path(pin): Path<i64>) -> AppResult<Json<SettingsView>> {
    admin(&u)?;
    let device = device_id(&s).await?;
    let r: Value = plex(s.live.http.get(format!("https://plex.tv/api/v2/pins/{pin}")), &device)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| AppError::Internal(e.into()))?
        .json()
        .await
        .map_err(|e| AppError::Internal(e.into()))?;
    if let Some(t) = str_of(&r, &["authToken"]) {
        db::set_setting(&s.db, "livetv_plex_token", &t).await?;
        *s.live.lineup.lock().await = None;
    }
    Ok(Json(view(&s).await?))
}

async fn plex_unlink(State(s): State<AppState>, CurrentUser(u): CurrentUser) -> AppResult<Json<SettingsView>> {
    admin(&u)?;
    db::set_setting(&s.db, "livetv_plex_token", "").await?;
    *s.live.lineup.lock().await = None;
    Ok(Json(view(&s).await?))
}

fn admin(u: &User) -> AppResult<()> {
    if u.role == "admin" { Ok(()) } else { Err(AppError::Forbidden) }
}

// ------------------------------------------------------------------ channels and programmes

#[derive(Debug, Clone, Serialize)]
pub struct Channel {
    /// "pluto-…" or "plex-…".
    pub id: String,
    pub source: &'static str,
    /// The service's channel number (Pluto's; Plex has none).
    pub number: Option<i64>,
    pub name: String,
    pub logo: Option<String>,
    pub category: String,
    pub summary: String,
    /// Pluto: the channel's id. Plex: its playlist's path.
    #[serde(skip)]
    upstream: String,
    /// Plex: the key its guide is asked for by.
    #[serde(skip)]
    grid: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Program {
    /// Unix seconds.
    pub start: i64,
    pub end: i64,
    pub title: String,
    /// An episode's name (the series is the title).
    pub episode: Option<String>,
    pub summary: String,
    pub rating: Option<String>,
}

struct Lineup {
    at: Instant,
    set: Settings,
    channels: Arc<Vec<Channel>>,
    /// Asked for again sooner: a service failed.
    partial: bool,
}

struct Boot {
    until: Instant,
    stitcher: String,
    params: String,
    token: String,
}

struct PlutoGuide {
    at: Instant,
    to: i64,
    by_channel: Arc<HashMap<String, Vec<Program>>>,
}

type PlexDay = (Instant, Arc<Vec<Program>>);
/// Tubi's guide (it comes with its channels): when, and the programmes by channel id.
type TubiGuide = (Instant, Arc<HashMap<String, Vec<Program>>>);

/// Live TV's state: what the services said, kept a while.
pub struct Live {
    http: reqwest::Client,
    /// Signs the playlist addresses Playfish hands out (new each start).
    secret: [u8; 32],
    lineup: Mutex<Option<Lineup>>,
    boot: Mutex<Option<Boot>>,
    pluto_guide: Mutex<Option<PlutoGuide>>,
    plex_guide: std::sync::Mutex<HashMap<(String, String), PlexDay>>,
    tubi_guide: Mutex<Option<TubiGuide>>,
    /// A new lineup is being asked for, behind the one kept.
    refreshing: std::sync::atomic::AtomicBool,
}

impl Default for Live {
    fn default() -> Self {
        Live::new(rand::random())
    }
}

/// The secret playlist addresses are signed with: kept, so those handed out before Playfish was
/// restarted still work after it (a channel playing goes on playing).
pub async fn secret(db: &sqlx::SqlitePool) -> anyhow::Result<[u8; 32]> {
    let hex = db::setting(db, "livetv_secret").await?.unwrap_or_default();
    let parsed: Option<Vec<u8>> =
        (hex.len() == 64).then(|| (0..32).map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16)).collect::<Result<_, _>>().ok()).flatten();
    if let Some(b) = parsed.and_then(|b| <[u8; 32]>::try_from(b).ok()) {
        return Ok(b);
    }
    let b: [u8; 32] = rand::random();
    db::set_setting(db, "livetv_secret", &b.iter().map(|x| format!("{x:02x}")).collect::<String>()).await?;
    Ok(b)
}

impl Live {
    pub fn new(secret: [u8; 32]) -> Self {
        Live {
            http: reqwest::Client::builder().user_agent(crate::USER_AGENT).timeout(Duration::from_secs(25)).build().expect("http client"),
            secret,
            lineup: Mutex::new(None),
            boot: Mutex::new(None),
            pluto_guide: Mutex::new(None),
            plex_guide: Default::default(),
            tubi_guide: Mutex::new(None),
            refreshing: Default::default(),
        }
    }
}

/// Asks for the lineup when Playfish starts, and again as it gets old, so the guide never waits
/// for the services (Tubi's takes seconds).
pub fn start(s: AppState) {
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(5)).await;
        loop {
            if settings(&s.db).await.is_ok_and(|x| x.pluto || x.plex || x.tubi) {
                let _ = fresh_lineup(&s).await;
            }
            tokio::time::sleep(LINEUP_FOR - Duration::from_secs(600)).await;
        }
    });
}

/// The lineup: the one kept, at once (asked for again behind it when it's old); else asked for now.
async fn lineup(s: &AppState) -> AppResult<Arc<Vec<Channel>>> {
    let set = settings(&s.db).await?;
    {
        let g = s.live.lineup.lock().await;
        if let Some(l) = g.as_ref().filter(|l| l.set == set) {
            let old = l.at.elapsed() >= if l.partial { RETRY_AFTER } else { LINEUP_FOR };
            if old && !s.live.refreshing.swap(true, std::sync::atomic::Ordering::SeqCst) {
                let s2 = s.clone();
                tokio::spawn(async move {
                    let _ = fresh_lineup(&s2).await;
                    s2.live.refreshing.store(false, std::sync::atomic::Ordering::SeqCst);
                });
            }
            return Ok(l.channels.clone());
        }
    }
    fresh_lineup(s).await
}

/// The lineup asked for now: Pluto's channels, then Plex's and Tubi's not already there by name.
async fn fresh_lineup(s: &AppState) -> AppResult<Arc<Vec<Channel>>> {
    let set = settings(&s.db).await?;
    let started = Instant::now();
    let mut g = s.live.lineup.lock().await;
    // (Asked for by another while this waited: that one.)
    if let Some(l) = g.as_ref().filter(|l| l.set == set && !l.partial && l.at >= started) {
        return Ok(l.channels.clone());
    }
    let mut all = vec![];
    let mut partial = false;
    if set.pluto {
        match pluto_channels(s).await {
            Ok(c) => all.extend(c),
            Err(e) => {
                tracing::warn!("Live TV: Pluto TV's channels: {e:#}");
                partial = true;
            }
        }
    }
    if set.plex && plex_token(s).await.is_ok() {
        match plex_channels(s).await {
            Ok(c) => all.extend(c),
            Err(e) => {
                tracing::warn!("Live TV: Plex's channels: {e:#}");
                partial = true;
            }
        }
    }
    if set.tubi {
        match tubi_channels(s).await {
            Ok(c) => all.extend(c),
            Err(e) => {
                tracing::warn!("Live TV: Tubi's channels: {e:#}");
                partial = true;
            }
        }
    }
    // (A service that didn't answer this time keeps what it had.)
    if partial && let Some(old) = g.as_ref().filter(|l| l.set == set) {
        let have: HashSet<&str> = all.iter().map(|c| c.source).collect();
        all.extend(old.channels.iter().filter(|c| !have.contains(c.source)).cloned());
    }
    let channels = Arc::new(dedupe(all));
    *g = Some(Lineup { at: Instant::now(), set, channels: channels.clone(), partial });
    Ok(channels)
}

/// The same channel on both services (by name): the first one kept.
fn dedupe(all: Vec<Channel>) -> Vec<Channel> {
    let key = |n: &str| n.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect::<String>();
    let mut seen = HashSet::new();
    all.into_iter().filter(|c| seen.insert(key(&c.name))).collect()
}

fn str_of(v: &Value, path: &[&str]) -> Option<String> {
    let mut v = v;
    for p in path {
        v = v.get(p)?;
    }
    v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(String::from)
}

fn unix(iso: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(iso).ok().map(|d| d.timestamp())
}

fn iso(t: i64) -> String {
    chrono::DateTime::from_timestamp(t, 0).unwrap_or_default().format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

// ------------------------------------------------------------------ Pluto TV

async fn pluto_channels(s: &AppState) -> anyhow::Result<Vec<Channel>> {
    let list: Vec<Value> = s.live.http.get(PLUTO_API).send().await?.error_for_status()?.json().await?;
    let mut out: Vec<Channel> = list
        .iter()
        .filter(|c| c.get("isStitched").and_then(Value::as_bool) != Some(false))
        .filter(|c| str_of(c, &["visibility"]).is_none_or(|v| v == "everyone"))
        // (Channels without a number are Pluto's tests and retired ones: "Testing", "Test Test Test".)
        .filter(|c| c.get("number").and_then(Value::as_i64).is_some_and(|n| n > 0))
        .filter_map(|c| {
            let id = str_of(c, &["_id"])?;
            Some(Channel {
                id: format!("pluto-{id}"),
                source: "pluto",
                number: c.get("number").and_then(Value::as_i64),
                name: str_of(c, &["name"])?,
                logo: str_of(c, &["colorLogoPNG", "path"]).or_else(|| str_of(c, &["logo", "path"])),
                category: str_of(c, &["category"]).unwrap_or_else(|| "Pluto TV".into()),
                summary: str_of(c, &["summary"]).unwrap_or_default(),
                upstream: id,
                grid: None,
            })
        })
        .collect();
    out.sort_by_key(|c| c.number.unwrap_or(i64::MAX));
    Ok(out)
}

/// A Pluto session (it lasts hours): where streams come from, and what they're asked for with.
async fn pluto_boot(s: &AppState, fresh: bool) -> anyhow::Result<(String, String, String)> {
    let mut g = s.live.boot.lock().await;
    if !fresh && let Some(b) = g.as_ref().filter(|b| Instant::now() < b.until) {
        return Ok((b.stitcher.clone(), b.params.clone(), b.token.clone()));
    }
    let device = device_id(s).await?;
    let (stitcher, params, token, secs) = pluto_session(s, &device).await?;
    *g = Some(Boot { until: Instant::now() + Duration::from_secs(secs * 9 / 10), stitcher: stitcher.clone(), params: params.clone(), token: token.clone() });
    Ok((stitcher, params, token))
}

/// A new Pluto session for a client id: (stream server, its parameters, token, how long it lasts).
/// Pluto plays one channel at a time in a session: a second one ends the first's stream.
async fn pluto_session(s: &AppState, client: &str) -> anyhow::Result<(String, String, String, u64)> {
    let url = format!(
        "{PLUTO_BOOT}?appName=web&appVersion={v}&deviceVersion={v}&deviceModel=server&deviceMake=playfish&deviceType=web&clientID={client}&clientModelNumber=1.0.0&serverSideAds=false",
        v = env!("CARGO_PKG_VERSION")
    );
    let b: Value = s.live.http.get(url).send().await?.error_for_status()?.json().await?;
    let stitcher = str_of(&b, &["servers", "stitcher"]).ok_or_else(|| anyhow::anyhow!("no stitcher in Pluto's answer"))?;
    let params = str_of(&b, &["stitcherParams"]).unwrap_or_default();
    let token = str_of(&b, &["sessionToken"]).ok_or_else(|| anyhow::anyhow!("no session in Pluto's answer"))?;
    let secs = b.get("refreshInSec").and_then(Value::as_u64).unwrap_or(3600).clamp(300, 86_400);
    Ok((stitcher, params, token, secs))
}

async fn pluto_stream(s: &AppState, id: &str, fresh: bool) -> anyhow::Result<String> {
    let (stitcher, params, token) = pluto_boot(s, fresh).await?;
    Ok(format!("{stitcher}/v2/stitch/hls/channel/{id}/master.m3u8?{params}&jwt={token}&masterJWTPassthrough=true"))
}

/// Pluto's guide for all its channels (by Playfish's channel id), asked for hourly.
async fn pluto_guide(s: &AppState, to: i64) -> anyhow::Result<Arc<HashMap<String, Vec<Program>>>> {
    let mut g = s.live.pluto_guide.lock().await;
    if let Some(p) = g.as_ref().filter(|p| p.at.elapsed() < PLUTO_GUIDE_FOR && p.to >= to.min(chrono::Utc::now().timestamp() + PLUTO_AHEAD - 3600)) {
        return Ok(p.by_channel.clone());
    }
    let now = chrono::Utc::now().timestamp();
    let (from, until) = (now - now % 3600 - 3600, now - now % 3600 + PLUTO_AHEAD);
    let list: Vec<Value> = s.live.http.get(PLUTO_API).query(&[("start", iso(from)), ("stop", iso(until))]).send().await?.error_for_status()?.json().await?;
    let by_channel: HashMap<String, Vec<Program>> = list
        .iter()
        .filter_map(|c| {
            let id = str_of(c, &["_id"])?;
            let programs = c.get("timelines").and_then(Value::as_array).map(|t| t.iter().filter_map(pluto_program).collect()).unwrap_or_default();
            Some((format!("pluto-{id}"), programs))
        })
        .collect();
    let by_channel = Arc::new(by_channel);
    *g = Some(PlutoGuide { at: Instant::now(), to: until, by_channel: by_channel.clone() });
    Ok(by_channel)
}

fn pluto_program(t: &Value) -> Option<Program> {
    let title = str_of(t, &["title"])?;
    let episode = str_of(t, &["episode", "name"]).filter(|e| *e != title && !title.contains(e.as_str()));
    Some(Program {
        start: unix(&str_of(t, &["start"])?)?,
        end: unix(&str_of(t, &["stop"])?)?,
        episode,
        summary: str_of(t, &["episode", "description"]).unwrap_or_default(),
        rating: str_of(t, &["episode", "rating"]).filter(|r| r != "Not Rated"),
        title,
    })
}

// ------------------------------------------------------------------ Plex

fn plex(req: reqwest::RequestBuilder, device: &str) -> reqwest::RequestBuilder {
    req.header("Accept", "application/json")
        .header("X-Plex-Product", "Playfish")
        .header("X-Plex-Version", env!("CARGO_PKG_VERSION"))
        .header("X-Plex-Client-Identifier", device)
        .header("X-Plex-Platform", "Web")
}

/// The linked Plex account's token (Plex's channels need an account).
async fn plex_token(s: &AppState) -> anyhow::Result<String> {
    db::setting(&s.db, "livetv_plex_token").await?.filter(|t| !t.is_empty()).ok_or_else(|| anyhow::anyhow!("no Plex account is linked"))
}

/// A request to Plex's guide service, with the account's token.
async fn plex_get(s: &AppState, path: &str, query: &[(&str, &str)]) -> anyhow::Result<reqwest::Response> {
    let (device, token) = (device_id(s).await?, plex_token(s).await?);
    Ok(plex(s.live.http.get(format!("{PLEX_EPG}{path}")), &device).header("X-Plex-Token", &token).query(query).send().await?.error_for_status()?)
}

async fn plex_channels(s: &AppState) -> anyhow::Result<Vec<Channel>> {
    let r: Value = plex_get(s, "/lineups/plex/channels", &[]).await?.json().await?;
    let list = r.pointer("/MediaContainer/Channel").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut out: Vec<Channel> = list
        .iter()
        .filter(|c| c.get("hidden").and_then(Value::as_bool) != Some(true))
        .filter(|c| c.pointer("/Media/0/drm").and_then(Value::as_bool) != Some(true))
        .filter_map(|c| {
            let key = c.pointer("/Media/0/Part/0/key").and_then(Value::as_str)?.to_string();
            Some(Channel {
                id: format!("plex-{}", str_of(c, &["id"])?),
                source: "plex",
                number: None,
                name: str_of(c, &["title"])?,
                logo: str_of(c, &["thumb"]),
                category: if str_of(c, &["language"]).as_deref() == Some("es") { "En Español".into() } else { "Plex".into() },
                summary: str_of(c, &["summary"]).unwrap_or_default(),
                upstream: key,
                grid: str_of(c, &["gridKey"]),
            })
        })
        .collect();
    out.sort_by_key(|c| c.name.to_lowercase());
    Ok(out)
}

async fn plex_stream(s: &AppState, key: &str) -> anyhow::Result<String> {
    let token = plex_token(s).await?;
    let sep = if key.contains('?') { '&' } else { '?' };
    Ok(format!("{PLEX_EPG}{key}{sep}X-Plex-Token={token}"))
}

/// A Plex channel's programmes on a day (UTC), kept a while.
async fn plex_day(s: &AppState, grid: &str, date: &str) -> anyhow::Result<Arc<Vec<Program>>> {
    let k = (grid.to_string(), date.to_string());
    if let Some((at, p)) = s.live.plex_guide.lock().unwrap().get(&k)
        && at.elapsed() < PLEX_GUIDE_FOR
    {
        return Ok(p.clone());
    }
    let r: Value = plex_get(s, "/grid", &[("channelGridKey", grid), ("date", date)]).await?.json().await?;
    let items = r.pointer("/MediaContainer/Metadata").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut programs: Vec<Program> = items.iter().filter_map(plex_program).collect();
    programs.sort_by_key(|p| p.start);
    let programs = Arc::new(programs);
    let mut g = s.live.plex_guide.lock().unwrap();
    g.retain(|_, (at, _)| at.elapsed() < PLEX_GUIDE_FOR);
    g.insert(k, (Instant::now(), programs.clone()));
    Ok(programs)
}

fn plex_program(m: &Value) -> Option<Program> {
    let start = m.pointer("/Media/0/beginsAt").and_then(Value::as_i64)?;
    let end = m.pointer("/Media/0/endsAt").and_then(Value::as_i64)?;
    let title = str_of(m, &["title"])?;
    let (title, episode) = match str_of(m, &["grandparentTitle"]) {
        Some(show) if str_of(m, &["type"]).as_deref() == Some("episode") && show != title => (show, Some(title)),
        _ => (title, None),
    };
    Some(Program { start, end, title, episode, summary: str_of(m, &["summary"]).unwrap_or_default(), rating: str_of(m, &["contentRating"]) })
}

// ------------------------------------------------------------------ Tubi

/// Tubi's live channels: the ids on its Live page (by category), then what its guide says of them
/// (name, picture, programmes for two days). Its guide is kept with them.
async fn tubi_channels(s: &AppState) -> anyhow::Result<Vec<Channel>> {
    let page = s.live.http.get(format!("{TUBI}/live")).send().await?.error_for_status()?.text().await?;
    let cats = tubi_categories(&page).ok_or_else(|| anyhow::anyhow!("no channels on Tubi's Live page"))?;
    let ids: Vec<String> = cats.iter().map(|(id, _)| id.clone()).collect();
    let rows = tubi_rows(s, &ids).await?;
    let category: HashMap<&str, &str> = cats.iter().map(|(id, c)| (id.as_str(), c.as_str())).collect();
    let mut guide = HashMap::new();
    let mut out = vec![];
    for row in &rows {
        let Some(cid) = row.get("content_id").and_then(|v| v.as_i64().map(|n| n.to_string()).or_else(|| v.as_str().map(String::from))) else { continue };
        let Some(name) = str_of(row, &["title"]) else { continue };
        let id = format!("tubi-{cid}");
        guide.insert(id.clone(), row.get("programs").and_then(Value::as_array).map(|ps| ps.iter().filter_map(tubi_program).collect()).unwrap_or_default());
        out.push(Channel {
            logo: row.pointer("/images/thumbnail/0").and_then(Value::as_str).map(String::from),
            category: category.get(cid.as_str()).map(|c| c.to_string()).unwrap_or_else(|| "Tubi".into()),
            summary: str_of(row, &["description"]).unwrap_or_default(),
            id,
            source: "tubi",
            number: None,
            name,
            upstream: cid,
            grid: None,
        });
    }
    out.sort_by_key(|c| c.name.to_lowercase());
    *s.live.tubi_guide.lock().await = Some((Instant::now(), Arc::new(guide)));
    Ok(out)
}

/// The channel ids on Tubi's Live page and each one's category, from the page's own data
/// (`window.__data`: `epg.contentIdsByContainer`). Its lists of the moment (Featured, Recently
/// Added, …) aren't categories.
fn tubi_categories(page: &str) -> Option<Vec<(String, String)>> {
    let at = page.find("window.__data")?;
    let start = at + page[at..].find('{')?;
    let end = start + page[start..].find("</script>")?;
    let text = page[start..end].trim().trim_end_matches(';');
    // (The page's data is JavaScript: "undefined" where JSON has null.)
    let text = text.replace(":undefined", ":null").replace(",undefined", ",null").replace("[undefined", "[null");
    let data: Value = serde_json::from_str(&text).ok()?;
    let mut out: Vec<(String, String)> = vec![];
    for c in data.pointer("/epg/contentIdsByContainer")?.as_array()? {
        let name = str_of(c, &["name"]).unwrap_or_default();
        let listing = matches!(name.as_str(), "Favorites" | "Recommended" | "Featured" | "Recently Added");
        let name = if name == "Español" { "En Español".to_string() } else { name };
        for id in c
            .get("contents")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(String::from).or_else(|| v.as_i64().map(|n| n.to_string())))
        {
            match out.iter_mut().find(|(i, _)| *i == id) {
                // (A category for one first seen in a list of the moment.)
                Some((_, cat)) if cat.is_empty() && !listing => *cat = name.clone(),
                Some(_) => {}
                None => out.push((id, if listing { String::new() } else { name.clone() })),
            }
        }
    }
    for (_, cat) in out.iter_mut().filter(|(_, c)| c.is_empty()) {
        *cat = "Tubi".into();
    }
    (!out.is_empty()).then_some(out)
}

/// What Tubi's guide says of some channels (40 at a time).
async fn tubi_rows(s: &AppState, ids: &[String]) -> anyhow::Result<Vec<Value>> {
    let mut rows = vec![];
    for batch in ids.chunks(40) {
        let r: Value = s
            .live
            .http
            .get(format!("{TUBI}/oz/epg/programming"))
            .query(&[("platform", "web"), ("lookahead", "1"), ("content_id", &batch.join(","))])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        rows.extend(r.get("rows").and_then(Value::as_array).cloned().unwrap_or_default());
    }
    Ok(rows)
}

fn tubi_program(p: &Value) -> Option<Program> {
    let title = str_of(p, &["title"])?;
    Some(Program {
        start: unix(&str_of(p, &["start_time"])?)?,
        end: unix(&str_of(p, &["end_time"])?)?,
        episode: str_of(p, &["episode_title"]).filter(|e| *e != title),
        summary: str_of(p, &["description"]).unwrap_or_default(),
        rating: p.pointer("/ratings/0/value").and_then(Value::as_str).map(String::from),
        title,
    })
}

/// Tubi's guide, asked for again when it's old.
async fn tubi_guide(s: &AppState) -> anyhow::Result<Arc<HashMap<String, Vec<Program>>>> {
    if let Some((at, g)) = s.live.tubi_guide.lock().await.as_ref()
        && at.elapsed() < TUBI_GUIDE_FOR
    {
        return Ok(g.clone());
    }
    tubi_channels(s).await?;
    Ok(s.live.tubi_guide.lock().await.as_ref().map(|(_, g)| g.clone()).unwrap_or_default())
}

/// A Tubi channel's stream: its address (with a token) from its guide, asked for now.
async fn tubi_stream(s: &AppState, content_id: &str) -> anyhow::Result<String> {
    let rows = tubi_rows(s, &[content_id.to_string()]).await?;
    rows.first()
        .and_then(|r| r.pointer("/video_resources/0/manifest/url"))
        .and_then(Value::as_str)
        .map(String::from)
        .ok_or_else(|| anyhow::anyhow!("no stream in Tubi's guide"))
}

/// This Playfish, to the services: the same every time (a random id, made once).
async fn device_id(s: &AppState) -> anyhow::Result<String> {
    if let Some(d) = db::setting(&s.db, "livetv_device").await?.filter(|d| d.len() == 36) {
        return Ok(d);
    }
    let b: [u8; 16] = rand::random();
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    let d = format!("{}-{}-4{}-a{}-{}", &h[..8], &h[8..12], &h[13..16], &h[17..20], &h[20..32]);
    db::set_setting(&s.db, "livetv_device", &d).await?;
    Ok(d)
}

// ------------------------------------------------------------------ the API

/// A channel's name.
pub async fn channel_name(s: &AppState, id: &str) -> anyhow::Result<String> {
    let lineup = lineup(s).await.map_err(|e| anyhow::anyhow!("{e:?}"))?;
    Ok(lineup.iter().find(|c| c.id == id).ok_or_else(|| anyhow::anyhow!("the channel isn't in the lineup now"))?.name.clone())
}

/// The address of a channel's stream (its list of qualities), for a recording: Pluto's in a session
/// of the recording's own (`session`: one per recording), so recordings at the same time, and
/// someone watching, don't end each other's streams. Pluto's streams are for browsers: they're
/// asked for with a browser's user agent (`BROWSER`).
pub async fn recording_stream(s: &AppState, id: &str, session: i64) -> anyhow::Result<String> {
    let lineup = lineup(s).await.map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let c = lineup.iter().find(|c| c.id == id).ok_or_else(|| anyhow::anyhow!("the channel isn't in the lineup now"))?;
    match c.source {
        "pluto" => {
            // (This Playfish's id with the recording's number in its last part: a client of its own.)
            let device = device_id(s).await?;
            let client = format!("{}{:012x}", &device[..24], session as u64 & 0xffff_ffff_ffff);
            let (stitcher, params, token, _) = pluto_session(s, &client).await?;
            Ok(format!("{stitcher}/v2/stitch/hls/channel/{}/master.m3u8?{params}&jwt={token}&masterJWTPassthrough=true", c.upstream))
        }
        "tubi" => tubi_stream(s, &c.upstream).await,
        _ => plex_stream(s, &c.upstream).await,
    }
}

/// A browser's user agent (Pluto sends anything else an error clip).
pub const BROWSER: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36";

#[derive(Serialize)]
struct Channels {
    channels: Arc<Vec<Channel>>,
    /// This profile's favourite channels.
    favourites: Vec<String>,
}

async fn channels(State(s): State<AppState>, CurrentUser(u): CurrentUser) -> AppResult<Json<Channels>> {
    allowed(&s, &u).await?;
    let channels = lineup(&s).await?;
    let favourites =
        sqlx::query_scalar("SELECT channel_id FROM livetv_favourites WHERE user_id = ? ORDER BY added_at").bind(u.user_id).fetch_all(&s.db).await?;
    Ok(Json(Channels { channels, favourites }))
}

#[derive(Deserialize)]
struct GuideQ {
    /// Channel ids, comma-separated.
    ids: String,
    from: i64,
    to: i64,
}

/// The programmes on some channels between two times (Unix seconds), by channel id.
async fn guide(State(s): State<AppState>, CurrentUser(u): CurrentUser, Query(q): Query<GuideQ>) -> AppResult<Json<HashMap<String, Vec<Program>>>> {
    allowed(&s, &u).await?;
    if q.to <= q.from || q.to - q.from > 2 * 86_400 {
        return Err(bad("from and to: up to two days apart"));
    }
    let ids: Vec<&str> = q.ids.split(',').filter(|i| !i.is_empty()).take(GUIDE_MAX).collect();
    let lineup = lineup(&s).await?;
    let by_id: HashMap<&str, &Channel> = lineup.iter().map(|c| (c.id.as_str(), c)).collect();
    let within = |p: &Program| p.end > q.from && p.start < q.to;
    let mut out: HashMap<String, Vec<Program>> = HashMap::new();
    if ids.iter().any(|i| i.starts_with("pluto-")) {
        match pluto_guide(&s, q.to).await {
            Ok(g) => {
                for id in ids.iter().filter(|i| i.starts_with("pluto-")) {
                    out.insert(id.to_string(), g.get(*id).map(|p| p.iter().filter(|p| within(p)).cloned().collect()).unwrap_or_default());
                }
            }
            Err(e) => tracing::warn!("Live TV: Pluto TV's guide: {e:#}"),
        }
    }
    if ids.iter().any(|i| i.starts_with("tubi-")) {
        match tubi_guide(&s).await {
            Ok(g) => {
                for id in ids.iter().filter(|i| i.starts_with("tubi-")) {
                    out.insert(id.to_string(), g.get(*id).map(|p| p.iter().filter(|p| within(p)).cloned().collect()).unwrap_or_default());
                }
            }
            Err(e) => tracing::warn!("Live TV: Tubi's guide: {e:#}"),
        }
    }
    // Plex: each channel's days the window covers, a few at a time.
    let days: Vec<String> = {
        let mut d = vec![];
        let mut t = q.from - q.from.rem_euclid(86_400);
        while t < q.to {
            d.push(chrono::DateTime::from_timestamp(t, 0).unwrap_or_default().format("%Y-%m-%d").to_string());
            t += 86_400;
        }
        d
    };
    let wanted: Vec<(String, String)> = ids.iter().filter_map(|i| by_id.get(i)).filter_map(|c| c.grid.clone().map(|g| (c.id.clone(), g))).collect();
    let jobs: Vec<(String, String, String)> = wanted.iter().flat_map(|(id, grid)| days.iter().map(|d| (id.clone(), grid.clone(), d.clone()))).collect();
    let got: Vec<(String, anyhow::Result<Arc<Vec<Program>>>)> = futures::stream::iter(jobs)
        .map(|(id, grid, d)| {
            let s = s.clone();
            async move { (id, plex_day(&s, &grid, &d).await) }
        })
        .buffer_unordered(8)
        .collect()
        .await;
    for (id, r) in got {
        match r {
            Ok(p) => out.entry(id).or_default().extend(p.iter().filter(|p| within(p)).cloned()),
            Err(e) => tracing::warn!("Live TV: Plex's guide for {id}: {e:#}"),
        }
    }
    for p in out.values_mut() {
        p.sort_by_key(|p| p.start);
        p.dedup_by_key(|p| p.start);
    }
    Ok(Json(out))
}

async fn add_favourite(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path(id): Path<String>) -> AppResult<StatusCode> {
    allowed(&s, &u).await?;
    if !(id.starts_with("pluto-") || id.starts_with("plex-") || id.starts_with("tubi-")) || id.len() > 200 {
        return Err(bad("not a channel"));
    }
    sqlx::query("INSERT INTO livetv_favourites (user_id, channel_id, added_at) VALUES (?, ?, ?) ON CONFLICT DO NOTHING")
        .bind(u.user_id)
        .bind(&id)
        .bind(db::now())
        .execute(&s.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_favourite(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path(id): Path<String>) -> AppResult<StatusCode> {
    sqlx::query("DELETE FROM livetv_favourites WHERE user_id = ? AND channel_id = ?").bind(u.user_id).bind(&id).execute(&s.db).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// A channel's playlist (its list of qualities), through Playfish.
async fn play(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path(id): Path<String>, headers: axum::http::HeaderMap) -> AppResult<Response> {
    allowed(&s, &u).await?;
    let lineup = lineup(&s).await?;
    let c = lineup.iter().find(|c| c.id == id.trim_end_matches(".m3u8")).ok_or(AppError::NotFound)?;
    // (A session or token the service no longer takes: a new one, once.)
    let mut last = None;
    for fresh in [false, true] {
        let url = match c.source {
            "pluto" => pluto_stream(&s, &c.upstream, fresh).await,
            "tubi" => tubi_stream(&s, &c.upstream).await,
            _ => plex_stream(&s, &c.upstream).await,
        }
        .map_err(|e| AppError::Internal(e.context(format!("{}'s stream", c.name))))?;
        // (Tubi's video doesn't come to pages but its own: it comes through Playfish too.)
        match fetch_playlist(&s, &url, &headers, c.source == "tubi").await {
            Ok(r) => return Ok(r),
            Err(e) => last = Some(e),
        }
    }
    tracing::warn!("Live TV: {}: {:#}", c.name, last.as_ref().map(|e| e.to_string()).unwrap_or_default());
    Err(AppError::Internal(last.unwrap_or_else(|| anyhow::anyhow!("no stream"))))
}

#[derive(Deserialize)]
struct HlsQ {
    u: String,
    s: String,
    /// Everything in it through Playfish too (video, keys), not only playlists.
    #[serde(default)]
    all: Option<u8>,
}

/// One of a channel's playlists (a quality's, the subtitles'), through Playfish: only ones it handed out.
async fn hls(State(s): State<AppState>, CurrentUser(u): CurrentUser, Query(q): Query<HlsQ>, headers: axum::http::HeaderMap) -> AppResult<Response> {
    allowed(&s, &u).await?;
    if !same(&sign(&s.live.secret, &q.u), &q.s) {
        return Err(AppError::Forbidden);
    }
    fetch_playlist(&s, &q.u, &headers, q.all == Some(1)).await.map_err(AppError::Internal)
}

/// A piece of video, or a key, through Playfish (for a service whose video only comes to its own
/// pages): only ones it handed out.
async fn seg(State(s): State<AppState>, CurrentUser(u): CurrentUser, Query(q): Query<HlsQ>, headers: axum::http::HeaderMap) -> AppResult<Response> {
    allowed(&s, &u).await?;
    if !same(&sign(&s.live.secret, &q.u), &q.s) {
        return Err(AppError::Forbidden);
    }
    let mut req = s.live.http.get(&q.u);
    if let Some(ua) = headers.get(header::USER_AGENT) {
        req = req.header(header::USER_AGENT, ua);
    }
    let r = req.send().await.and_then(|r| r.error_for_status()).map_err(|e| AppError::Internal(e.into()))?;
    let kind = r.headers().get(header::CONTENT_TYPE).cloned().unwrap_or(axum::http::HeaderValue::from_static("application/octet-stream"));
    let body = r.bytes().await.map_err(|e| AppError::Internal(e.into()))?;
    Ok(([(header::CONTENT_TYPE, kind), (header::CACHE_CONTROL, axum::http::HeaderValue::from_static("private, max-age=60"))], body).into_response())
}

/// A playlist, fetched for the viewer: with their browser's user agent (Pluto's streams are for
/// browsers, and send an error clip to anything else; the video then comes to that browser).
async fn fetch_playlist(s: &AppState, url: &str, viewer: &axum::http::HeaderMap, all: bool) -> anyhow::Result<Response> {
    let mut req = s.live.http.get(url);
    if let Some(ua) = viewer.get(header::USER_AGENT) {
        req = req.header(header::USER_AGENT, ua);
    }
    let r = req.send().await?;
    let base = r.url().clone();
    let r = r.error_for_status()?;
    let body = r.text().await?;
    anyhow::ensure!(body.trim_start().starts_with("#EXTM3U"), "not a playlist");
    let out = rewrite(&body, &base, all, |u| sign(&s.live.secret, u));
    Ok(([(header::CONTENT_TYPE, "application/vnd.apple.mpegurl"), (header::CACHE_CONTROL, "no-store")], out).into_response())
}

/// A playlist with its addresses made whole: playlists through Playfish (signed), the rest
/// (video, keys) straight from the service, or through Playfish too (`all`).
fn rewrite(body: &str, base: &Url, all: bool, sign: impl Fn(&str) -> String) -> String {
    let fix = |u: &str| -> String {
        let Ok(abs) = base.join(u) else { return u.to_string() };
        let a = abs.as_str();
        if abs.path().ends_with(".m3u8") {
            format!("/api/livetv/hls?u={}&s={}{}", encode(a), sign(a), if all { "&all=1" } else { "" })
        } else if all {
            format!("/api/livetv/seg?u={}&s={}", encode(a), sign(a))
        } else {
            abs.to_string()
        }
    };
    let mut out = String::with_capacity(body.len() + body.len() / 4);
    for line in body.lines() {
        let t = line.trim();
        if t.is_empty() {
        } else if t.starts_with('#') {
            // Tags with an address in them: URI="…".
            let mut rest = t;
            while let Some(i) = rest.find("URI=\"") {
                let (head, tail) = rest.split_at(i + 5);
                out.push_str(head);
                let Some(j) = tail.find('"') else {
                    rest = tail;
                    break;
                };
                out.push_str(&fix(&tail[..j]));
                rest = &tail[j..];
            }
            out.push_str(rest);
        } else {
            out.push_str(&fix(t));
        }
        out.push('\n');
    }
    out
}

/// Percent-encodes everything but letters, digits and -._~.
fn encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// HMAC-SHA256, the first 16 bytes in hex.
fn sign(secret: &[u8; 32], msg: &str) -> String {
    let mut key = [0u8; 64];
    key[..32].copy_from_slice(secret);
    let pad = |x: u8| key.iter().map(|k| k ^ x).collect::<Vec<u8>>();
    let inner = Sha256::new().chain_update(pad(0x36)).chain_update(msg.as_bytes()).finalize();
    let outer = Sha256::new().chain_update(pad(0x5c)).chain_update(inner).finalize();
    outer[..16].iter().map(|b| format!("{b:02x}")).collect()
}

/// Equal, taking as long whatever the difference.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playlists_through_playfish_the_rest_straight() {
        let base = Url::parse("https://stitcher.example/v2/stitch/hls/channel/abc/master.m3u8?jwt=x").unwrap();
        let body = "#EXTM3U\n#EXT-X-MEDIA:TYPE=SUBTITLES,URI=\"subtitle/en/playlist.m3u8?sid=1\",LANGUAGE=\"en\"\n#EXT-X-STREAM-INF:BANDWIDTH=1\n1042180/playlist.m3u8?sid=1\n\n#EXT-X-KEY:METHOD=AES-128,URI=\"https://cdn.example/key\"\nhttps://cdn.example/seg1.ts\n";
        let out = rewrite(body, &base, false, |_| "SIG".into());
        // (Everything through Playfish: the video and the key too.)
        let all = rewrite(body, &base, true, |_| "SIG".into());
        assert!(all.lines().nth(3).unwrap().ends_with("&s=SIG&all=1"));
        assert_eq!(all.lines().nth(5).unwrap(), "#EXT-X-KEY:METHOD=AES-128,URI=\"/api/livetv/seg?u=https%3A%2F%2Fcdn.example%2Fkey&s=SIG\"");
        assert_eq!(all.lines().nth(6).unwrap(), "/api/livetv/seg?u=https%3A%2F%2Fcdn.example%2Fseg1.ts&s=SIG");
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(
            lines[1],
            "#EXT-X-MEDIA:TYPE=SUBTITLES,URI=\"/api/livetv/hls?u=https%3A%2F%2Fstitcher.example%2Fv2%2Fstitch%2Fhls%2Fchannel%2Fabc%2Fsubtitle%2Fen%2Fplaylist.m3u8%3Fsid%3D1&s=SIG\",LANGUAGE=\"en\""
        );
        assert_eq!(lines[3], "/api/livetv/hls?u=https%3A%2F%2Fstitcher.example%2Fv2%2Fstitch%2Fhls%2Fchannel%2Fabc%2F1042180%2Fplaylist.m3u8%3Fsid%3D1&s=SIG");
        assert_eq!(lines[5], "#EXT-X-KEY:METHOD=AES-128,URI=\"https://cdn.example/key\"");
        assert_eq!(lines[6], "https://cdn.example/seg1.ts");
    }

    #[test]
    fn tubis_live_page() {
        let page = r#"<script>window.__data={"user":{"pic":undefined},"epg":{"contentIdsByContainer":[{"name":"Featured","contents":["400000116"]},{"name":"Sports On Now","contents":["400000116","400000081"]},{"name":"Español","contents":[400000200]}]}};</script>"#;
        assert_eq!(
            tubi_categories(page).unwrap(),
            [("400000116".to_string(), "Sports On Now".to_string()), ("400000081".into(), "Sports On Now".into()), ("400000200".into(), "En Español".into())]
        );
        let p = serde_json::json!({"title": "Games of the Night", "episode_title": "Dec 30 - Games of the Night", "start_time": "2026-12-31T23:00:37Z", "end_time": "2027-01-01T00:09:51Z", "ratings": [{"value": "TV-G"}]});
        let p = tubi_program(&p).unwrap();
        assert_eq!((p.episode.as_deref(), p.rating.as_deref(), p.end - p.start), (Some("Dec 30 - Games of the Night"), Some("TV-G"), 4154));
    }

    #[test]
    fn signatures() {
        let k = [7u8; 32];
        assert_eq!(sign(&k, "a"), sign(&k, "a"));
        assert_ne!(sign(&k, "a"), sign(&k, "b"));
        assert_ne!(sign(&k, "a"), sign(&[8u8; 32], "a"));
        assert!(same("ab", "ab") && !same("ab", "ac") && !same("ab", "abc"));
        // RFC 4231 case 2 can't be used (its key isn't 32 bytes); the construction is the standard one.
    }

    #[test]
    fn programmes() {
        let pluto = serde_json::json!({"start": "2026-12-31T17:41:00.000Z", "stop": "2026-12-31T18:09:00.000Z", "title": "Show", "episode": {"name": "Pilot", "description": "It begins.", "rating": "TV-PG"}});
        assert_eq!(
            pluto_program(&pluto),
            Some(Program {
                start: 1798738860,
                end: 1798740540,
                title: "Show".into(),
                episode: Some("Pilot".into()),
                summary: "It begins.".into(),
                rating: Some("TV-PG".into())
            })
        );
        let plex = serde_json::json!({"type": "episode", "title": "Dead of Night", "grandparentTitle": "Wild Cards", "summary": "S", "Media": [{"beginsAt": 10, "endsAt": 20}]});
        let p = plex_program(&plex).unwrap();
        assert_eq!((p.title.as_str(), p.episode.as_deref(), p.start, p.end), ("Wild Cards", Some("Dead of Night"), 10, 20));
        let movie = serde_json::json!({"type": "movie", "title": "Film", "Media": [{"beginsAt": 1, "endsAt": 2}]});
        assert_eq!(plex_program(&movie).unwrap().episode, None);
        let c = |name: &str, source| Channel {
            id: name.into(),
            source,
            number: None,
            name: name.into(),
            logo: None,
            category: String::new(),
            summary: String::new(),
            upstream: String::new(),
            grid: None,
        };
        assert_eq!(
            dedupe(vec![c("CW Forever", "pluto"), c("cw forever", "plex"), c("Other", "plex")]).iter().map(|c| c.source).collect::<Vec<_>>(),
            ["pluto", "plex"]
        );
    }
}
