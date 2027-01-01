// apps/playfish-server/src/recordings.rs
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Live TV reminders (a programme is starting) and recordings (a programme kept to watch later).

//! Reminders and recordings of Live TV programmes, each profile its own.
//!
//! A reminder is kept here; the web app asks for them and says when one starts (with Watch and
//! Close), wherever in Playfish someone is.
//!
//! A recording is made by Playfish itself, in the background: from a minute before the programme
//! to two after it, ffmpeg copies the channel's stream (its best quality) to a file, starting
//! again when the stream drops; then the pieces become one .mp4 (to play in any browser). It's
//! watched in Playfish's player like a film. Recordings go to the folder set in Settings → Live TV
//! (else `recordings` in Playfish's config folder).

use crate::api::{CurrentUser, User};
use crate::db;
use crate::error::{AppError, AppResult, bad};
use crate::state::AppState;
use axum::extract::{Path, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

/// Recording starts this long before the programme, and goes on this long after (guides are a
/// little out, and ads move things).
const BEFORE: i64 = 60;
const AFTER: i64 = 120;
/// How often the recorder looks for recordings to start.
const TICK: Duration = Duration::from_secs(15);

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/livetv/reminders", get(reminders).post(add_reminder))
        .route("/livetv/reminders/{id}", delete(remove_reminder))
        .route("/livetv/recordings", get(recordings).post(add_recording))
        .route("/livetv/recordings/{id}", get(recording).delete(remove_recording))
        .route("/livetv/recordings/{id}/stop", post(stop_recording))
        .route("/stream/recording/{id}", get(stream))
}

/// A programme, as the guide gives it (what a reminder or recording is of).
#[derive(Debug, Deserialize)]
struct ProgramReq {
    channel_id: String,
    start: i64,
    end: i64,
    title: String,
    #[serde(default)]
    episode: Option<String>,
    #[serde(default)]
    summary: String,
}

impl ProgramReq {
    fn check(&self) -> AppResult<()> {
        let now = chrono::Utc::now().timestamp();
        if self.end <= self.start || self.end - self.start > 12 * 3600 {
            return Err(bad("a programme from its start to its end, up to 12 hours"));
        }
        if self.end <= now {
            return Err(bad("that programme is over"));
        }
        if self.title.trim().is_empty() || self.channel_id.is_empty() {
            return Err(bad("which programme, on which channel"));
        }
        Ok(())
    }
}

async fn channel_name(s: &AppState, id: &str) -> String {
    crate::livetv::channel_name(s, id).await.unwrap_or_else(|_| id.to_string())
}

// ------------------------------------------------------------------ reminders

#[derive(Debug, Serialize, sqlx::FromRow)]
struct Reminder {
    id: i64,
    channel_id: String,
    channel_name: String,
    start: i64,
    end: i64,
    title: String,
    episode: Option<String>,
}

/// This profile's reminders of programmes not over yet, soonest first.
async fn reminders(State(s): State<AppState>, CurrentUser(u): CurrentUser) -> AppResult<Json<Vec<Reminder>>> {
    let now = chrono::Utc::now().timestamp();
    Ok(Json(
        sqlx::query_as(
            "SELECT id, channel_id, channel_name, start, \"end\", title, episode FROM livetv_reminders WHERE user_id = ? AND \"end\" > ? ORDER BY start",
        )
        .bind(u.user_id)
        .bind(now)
        .fetch_all(&s.db)
        .await?,
    ))
}

async fn add_reminder(State(s): State<AppState>, CurrentUser(u): CurrentUser, Json(b): Json<ProgramReq>) -> AppResult<Json<Reminder>> {
    b.check()?;
    let name = channel_name(&s, &b.channel_id).await;
    sqlx::query(
        "INSERT INTO livetv_reminders (user_id, channel_id, channel_name, start, \"end\", title, episode, added_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (user_id, channel_id, start) DO NOTHING",
    )
    .bind(u.user_id)
    .bind(&b.channel_id)
    .bind(&name)
    .bind(b.start)
    .bind(b.end)
    .bind(b.title.trim())
    .bind(&b.episode)
    .bind(db::now())
    .execute(&s.db)
    .await?;
    Ok(Json(
        sqlx::query_as(
            "SELECT id, channel_id, channel_name, start, \"end\", title, episode FROM livetv_reminders WHERE user_id = ? AND channel_id = ? AND start = ?",
        )
        .bind(u.user_id)
        .bind(&b.channel_id)
        .bind(b.start)
        .fetch_one(&s.db)
        .await?,
    ))
}

/// A reminder taken away (not wanted, or seen: Watch or Close).
async fn remove_reminder(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path(id): Path<i64>) -> AppResult<StatusCode> {
    sqlx::query("DELETE FROM livetv_reminders WHERE id = ? AND user_id = ?").bind(id).bind(u.user_id).execute(&s.db).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ------------------------------------------------------------------ recordings

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Recording {
    pub id: i64,
    pub channel_id: String,
    pub channel_name: String,
    pub start: i64,
    pub end: i64,
    pub title: String,
    pub episode: Option<String>,
    pub summary: String,
    /// scheduled | recording | done | failed
    pub status: String,
    #[serde(skip)]
    pub path: Option<String>,
    /// Bytes, once done.
    pub size: Option<i64>,
    /// Why it failed, or what went wrong on the way (the stream dropped and was picked up again).
    pub error: Option<String>,
}

const COLUMNS: &str = "id, channel_id, channel_name, start, \"end\", title, episode, summary, status, path, size, error";

async fn recordings(State(s): State<AppState>, CurrentUser(u): CurrentUser) -> AppResult<Json<Vec<Recording>>> {
    allowed(&s, &u).await?;
    Ok(Json(sqlx::query_as(&format!("SELECT {COLUMNS} FROM recordings WHERE user_id = ? ORDER BY start DESC")).bind(u.user_id).fetch_all(&s.db).await?))
}

async fn recording(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path(id): Path<i64>) -> AppResult<Json<Recording>> {
    Ok(Json(row(&s, &u, id).await?))
}

async fn row(s: &AppState, u: &User, id: i64) -> AppResult<Recording> {
    sqlx::query_as(&format!("SELECT {COLUMNS} FROM recordings WHERE id = ? AND user_id = ?"))
        .bind(id)
        .bind(u.user_id)
        .fetch_optional(&s.db)
        .await?
        .ok_or(AppError::NotFound)
}

async fn allowed(s: &AppState, u: &User) -> AppResult<()> {
    if crate::livetv::available(s, u).await? { Ok(()) } else { Err(AppError::NotFound) }
}

async fn add_recording(State(s): State<AppState>, CurrentUser(u): CurrentUser, Json(b): Json<ProgramReq>) -> AppResult<Json<Recording>> {
    allowed(&s, &u).await?;
    b.check()?;
    let name = channel_name(&s, &b.channel_id).await;
    sqlx::query(
        "INSERT INTO recordings (user_id, channel_id, channel_name, start, \"end\", title, episode, summary, status, added_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, 'scheduled', ?) ON CONFLICT (user_id, channel_id, start) DO NOTHING",
    )
    .bind(u.user_id)
    .bind(&b.channel_id)
    .bind(&name)
    .bind(b.start)
    .bind(b.end)
    .bind(b.title.trim())
    .bind(&b.episode)
    .bind(&b.summary)
    .bind(db::now())
    .execute(&s.db)
    .await?;
    let id: i64 = sqlx::query_scalar("SELECT id FROM recordings WHERE user_id = ? AND channel_id = ? AND start = ?")
        .bind(u.user_id)
        .bind(&b.channel_id)
        .bind(b.start)
        .fetch_one(&s.db)
        .await?;
    // (One already on: it starts now, not at the next look.)
    WAKE.notify_one();
    Ok(Json(row(&s, &u, id).await?))
}

/// Takes a recording away: one to come isn't made, one being made stops, a made one's file goes.
async fn remove_recording(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path(id): Path<i64>) -> AppResult<StatusCode> {
    let r = row(&s, &u, id).await?;
    if let Some(stop) = RUNNING.lock().unwrap().remove(&id) {
        let _ = stop.send(Stop::Discard);
    }
    sqlx::query("DELETE FROM recordings WHERE id = ?").bind(id).execute(&s.db).await?;
    if let Some(p) = &r.path {
        let _ = tokio::fs::remove_file(p).await;
    }
    // (And whatever else it left: pieces of a recording cut short, a join that didn't finish. A
    // recording being made is stopped first: its pieces go once it has let go of them.)
    let base = base_of(&s, &r).await;
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(2)).await;
        for f in files_of(&base).await {
            let _ = tokio::fs::remove_file(f).await;
        }
    });
    Ok(StatusCode::NO_CONTENT)
}

/// Stops a recording being made, and keeps what it has.
async fn stop_recording(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path(id): Path<i64>) -> AppResult<Json<Recording>> {
    row(&s, &u, id).await?;
    if let Some(stop) = RUNNING.lock().unwrap().remove(&id) {
        let _ = stop.send(Stop::Keep);
    }
    // (Made into its file in a moment.)
    tokio::time::sleep(Duration::from_millis(300)).await;
    Ok(Json(row(&s, &u, id).await?))
}

/// A made recording's file, for the player (`media_file`).
pub async fn file_of(s: &AppState, u: &User, id: i64) -> AppResult<PathBuf> {
    let r = row(s, u, id).await?;
    match (r.status.as_str(), r.path) {
        ("done", Some(p)) => Ok(PathBuf::from(p)),
        _ => Err(AppError::NotFound),
    }
}

async fn stream(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path(id): Path<i64>, req: Request) -> AppResult<Response> {
    let path = file_of(&s, &u, id).await?;
    crate::stream::file(&s, &path.to_string_lossy(), req).await
}

// ------------------------------------------------------------------ the recorder

/// Where recordings go: the folder set, else the one in the config folder.
pub fn folder(s: &AppState, set: &crate::livetv::Settings) -> PathBuf {
    if set.recordings.is_empty() { s.config_dir.join("recordings") } else { PathBuf::from(&set.recordings) }
}

/// Whether Playfish can write to a folder (made if it isn't there).
pub async fn check_folder(dir: &std::path::Path) -> std::io::Result<()> {
    tokio::fs::create_dir_all(dir).await?;
    let probe = dir.join(".playfish-write-test");
    tokio::fs::write(&probe, b"").await?;
    tokio::fs::remove_file(&probe).await
}

enum Stop {
    /// Stop, and keep what was recorded.
    Keep,
    /// Stop, and throw it away (the recording was taken away).
    Discard,
}

static RUNNING: std::sync::LazyLock<Mutex<HashMap<i64, tokio::sync::oneshot::Sender<Stop>>>> = std::sync::LazyLock::new(Default::default);
static WAKE: tokio::sync::Notify = tokio::sync::Notify::const_new();

/// Starts the recorder: recordings whose time has come are made, in the background.
pub fn start(s: AppState) {
    tokio::spawn(async move {
        // Being made when Playfish stopped: carried on when it's still on (into more pieces); else
        // made from the pieces it got.
        let now = chrono::Utc::now().timestamp();
        let _ =
            sqlx::query("UPDATE recordings SET status = 'scheduled' WHERE status = 'recording' AND \"end\" + ? > ?").bind(AFTER).bind(now).execute(&s.db).await;
        let cut: Vec<Recording> =
            sqlx::query_as(&format!("SELECT {COLUMNS} FROM recordings WHERE status IN ('recording', 'finishing')")).fetch_all(&s.db).await.unwrap_or_default();
        for r in cut {
            let _ = sqlx::query("UPDATE recordings SET status = 'finishing' WHERE id = ?").bind(r.id).execute(&s.db).await;
            let base = base_of(&s, &r).await;
            let parts = parts_of(&base).await;
            let outcome =
                if parts.is_empty() { Err(anyhow::anyhow!("Playfish was restarted while it was recording")) } else { finish(&r, &base, &parts, &[]).await };
            let _ = match outcome {
                Ok((path, size)) => {
                    sqlx::query("UPDATE recordings SET status = 'done', encoded = 1, path = ?, size = ?, error = ? WHERE id = ?")
                        .bind(path.to_string_lossy().into_owned())
                        .bind(size as i64)
                        .bind("Playfish was restarted while it was recording: part of it may be missing")
                        .bind(r.id)
                        .execute(&s.db)
                        .await
                }
                Err(e) => sqlx::query("UPDATE recordings SET status = 'failed', error = ? WHERE id = ?").bind(format!("{e:#}")).bind(r.id).execute(&s.db).await,
            };
        }
        // (In the background: a recording to make now isn't kept waiting.)
        {
            let s = s.clone();
            tokio::spawn(async move { mend(&s).await });
        }
        loop {
            if let Err(e) = tick(&s).await {
                tracing::warn!("recorder: {e:#}");
            }
            tokio::select! {
                _ = tokio::time::sleep(TICK) => {}
                _ = WAKE.notified() => {}
            }
        }
    });
}

async fn tick(s: &AppState) -> anyhow::Result<()> {
    let now = chrono::Utc::now().timestamp();
    sqlx::query("UPDATE recordings SET status = 'failed', error = 'Playfish wasn''t running when it was on' WHERE status = 'scheduled' AND \"end\" <= ?")
        .bind(now)
        .execute(&s.db)
        .await?;
    let due: Vec<Recording> = sqlx::query_as(&format!("SELECT {COLUMNS} FROM recordings WHERE status = 'scheduled' AND start - ? <= ? ORDER BY start"))
        .bind(BEFORE)
        .bind(now)
        .fetch_all(&s.db)
        .await?;
    for r in due {
        sqlx::query("UPDATE recordings SET status = 'recording', error = NULL WHERE id = ?").bind(r.id).execute(&s.db).await?;
        let (tx, rx) = tokio::sync::oneshot::channel();
        RUNNING.lock().unwrap().insert(r.id, tx);
        let s = s.clone();
        tokio::spawn(async move {
            let id = r.id;
            let outcome = record(&s, &r, rx).await;
            RUNNING.lock().unwrap().remove(&id);
            match outcome {
                Ok(Some((path, size, note))) => {
                    let done = sqlx::query("UPDATE recordings SET status = 'done', encoded = 1, path = ?, size = ?, error = ? WHERE id = ?")
                        .bind(path.to_string_lossy().into_owned())
                        .bind(size as i64)
                        .bind(note)
                        .bind(id)
                        .execute(&s.db)
                        .await;
                    // (Taken away while it was being finished: its file goes too.)
                    if done.is_ok_and(|d| d.rows_affected() == 0) {
                        let _ = tokio::fs::remove_file(&path).await;
                    }
                }
                Ok(None) => {} // (taken away while it was made)
                Err(e) => {
                    tracing::warn!(recording = id, "recording {}: {e:#}", r.title);
                    let _ = sqlx::query("UPDATE recordings SET status = 'failed', error = ? WHERE id = ?").bind(format!("{e:#}")).bind(id).execute(&s.db).await;
                }
            }
        });
    }
    Ok(())
}

/// Makes one recording, until its end (or it's stopped). Some((file, bytes, a note)) when there's
/// something to keep; None when it was taken away.
async fn record(s: &AppState, r: &Recording, mut stop: tokio::sync::oneshot::Receiver<Stop>) -> anyhow::Result<Option<(PathBuf, u64, Option<String>)>> {
    let set = crate::livetv::settings(&s.db).await.map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let dir = folder(s, &set);
    check_folder(&dir).await.map_err(|e| anyhow::anyhow!("can't write to {}: {e}", dir.display()))?;
    let base = dir.join(file_name(r));
    let until = r.end + AFTER;
    let http = reqwest::Client::builder().user_agent(crate::livetv::BROWSER).timeout(Duration::from_secs(30)).build()?;
    // (Begun before Playfish was restarted: on from the pieces it has.)
    // (Pieces from before a restart: their lengths unknown, none taken for ads.)
    let before = parts_of(&base).await;
    let resumed = !before.is_empty();
    let mut parts = Parts { lengths: vec![0.0; before.len()], ads: vec![false; before.len()], files: before };
    let mut drops = 0;
    let mut kept = true;
    // (The stream again after it dropped: a new session, on into new files.)
    while until - chrono::Utc::now().timestamp() > 5 {
        let got = match crate::livetv::recording_stream(s, &r.channel_id, r.id).await {
            Ok(masters) => crate::live_stream::first_answering(&http, &masters).await,
            Err(e) => Err(e),
        };
        let (url, sound) = match got {
            Ok(v) => v,
            Err(e) => {
                drops += 1;
                anyhow::ensure!(drops <= 20, "the channel's stream: {e:#}");
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(15)) => continue,
                    how = &mut stop => { kept = !matches!(how, Ok(Stop::Discard)); break; }
                }
            }
        };
        match copy_hls(&http, &url, sound.as_deref(), &base, &mut parts, r.channel_id.starts_with("pluto-"), until, &mut stop).await {
            Ok(Copied::Ended) => break,
            Ok(Copied::Stopped(discard)) => {
                kept = !discard;
                break;
            }
            Err(e) => {
                drops += 1;
                tracing::info!(recording = r.id, "{}: the stream dropped ({e:#}); again", r.title);
                anyhow::ensure!(drops <= 20, "the stream kept dropping: {e:#}");
                tokio::time::sleep(Duration::from_secs(3)).await;
            }
        }
    }
    let remove = |files: &[PathBuf]| {
        for f in files {
            let _ = std::fs::remove_file(f);
        }
    };
    if !kept {
        remove(&parts.files);
        return Ok(None);
    }
    let kept_parts: Vec<(PathBuf, f64, bool)> = parts
        .files
        .into_iter()
        .zip(parts.lengths)
        .zip(parts.ads)
        .map(|((p, l), a)| (p, l, a))
        .filter(|(p, ..)| std::fs::metadata(p).is_ok_and(|m| m.len() > 0))
        .collect();
    // The ad breaks left out (when set, and when there's programme to keep).
    let skip = set.skip_ads && kept_parts.iter().any(|(_, _, a)| !a);
    let (left_out, cut): (Vec<_>, f64) = if skip {
        let ads: Vec<&(PathBuf, f64, bool)> = kept_parts.iter().filter(|(_, _, a)| *a).collect();
        (ads.iter().map(|(p, ..)| p.clone()).collect(), ads.iter().map(|(_, l, _)| *l).sum())
    } else {
        (vec![], 0.0)
    };
    let (chunks, lengths): (Vec<PathBuf>, Vec<f64>) = kept_parts.iter().filter(|(p, ..)| !left_out.contains(p)).map(|(p, l, _)| (p.clone(), *l)).unzip();
    anyhow::ensure!(!chunks.is_empty(), "nothing came from the channel's stream");
    let note = match (resumed, drops) {
        (true, _) => Some("Playfish was restarted while it was recording: part of it may be missing".to_string()),
        (false, 0) => None,
        (false, n) => Some(format!("The stream dropped {n} time{} and was picked up again", if n == 1 { "" } else { "s" })),
    };
    // (Made into its file now: a few minutes, shown as finishing.)
    let _ = sqlx::query("UPDATE recordings SET status = 'finishing' WHERE id = ?").bind(r.id).execute(&s.db).await;
    let (file, size) = finish(r, &base, &chunks, &lengths).await?;
    for p in &left_out {
        let _ = tokio::fs::remove_file(p).await;
    }
    let note = match (note, cut >= 1.0) {
        (n, false) => n,
        (Some(n), true) => Some(format!("{n}. Ads left out: {}", minutes(cut))),
        (None, true) => Some(format!("Ads left out: {}", minutes(cut))),
    };
    Ok(Some((file, size, note)))
}

/// Makes the recording's file from its pieces: one .mp4 of them, one after another (browsers play
/// it, seeking and all); the pieces go. (The file, its bytes.)
/// `lengths`: each piece's length (0: not known), for joining them end to end (ffmpeg only guesses
/// a piece's length from its size, and each wrong guess leaves the sound and the picture apart
/// from there on).
async fn finish(r: &Recording, base: &std::path::Path, chunks: &[PathBuf], lengths: &[f64]) -> anyhow::Result<(PathBuf, u64)> {
    let remove = |files: &[PathBuf]| {
        for f in files {
            let _ = std::fs::remove_file(f);
        }
    };
    let list = named(base, "parts.txt");
    let lines: String = chunks
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let file = format!("file '{}'\n", c.to_string_lossy().replace('\'', "'\\''"));
            match lengths.get(i).filter(|l| **l > 0.0) {
                Some(l) => format!("{file}duration {l:.6}\n"),
                None => file,
            }
        })
        .collect();
    tokio::fs::write(&list, lines).await?;
    let mp4 = named(base, "mp4");
    let made = to_mp4(&["-f", "concat", "-safe", "0"], &list, &mp4).await;
    let _ = tokio::fs::remove_file(&list).await;
    let made = made?;
    if !(made.status.success() && std::fs::metadata(&mp4).is_ok_and(|m| m.len() > 0)) {
        // (The pieces stay: glued together as they are, their clocks start again at each ad, and
        // a player loses the sound's place against the picture.)
        let _ = tokio::fs::remove_file(&mp4).await;
        let why = String::from_utf8_lossy(&made.stderr).trim().lines().last().unwrap_or_default().to_string();
        tracing::warn!(recording = r.id, "{}: into an .mp4: {}", r.title, String::from_utf8_lossy(&made.stderr).trim());
        anyhow::bail!("it couldn't be made into a file to play: {why}");
    }
    remove(chunks);
    let file = mp4;
    let size = tokio::fs::metadata(&file).await?.len();
    Ok((file, size))
}

/// An .mp4 of a recording's stream, encoded anew: one H.264 stream every player takes. (A copy of
/// the service's stitched clips keeps their setup data, which some TVs' decoders refuse, showing
/// nothing; and broken bits of sound at the joins, which stop a copy.) About a minute for half an
/// hour, at a low priority.
async fn to_mp4(input_opts: &[&str], input: &std::path::Path, out: &std::path::Path) -> std::io::Result<std::process::Output> {
    tokio::process::Command::new("nice")
        .args(["-n", "10", "ffmpeg", "-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-fflags", "+genpts+discardcorrupt", "-err_detect", "ignore_err"])
        .args(input_opts)
        .arg("-i")
        .arg(input)
        .args(["-map", "0:v?", "-map", "0:a?", "-c:v", "libx264", "-preset", "veryfast", "-crf", "21", "-pix_fmt", "yuv420p", "-profile:v", "high"])
        .args(["-c:a", "aac", "-b:a", "160k", "-movflags", "+faststart"])
        .arg(out)
        .kill_on_drop(true)
        .output()
        .await
}

/// Recordings made before Playfish encoded them itself (a .ts, or an .mp4 of the service's stream
/// as it was): encoded now, one at a time, in place.
async fn mend(s: &AppState) {
    let kept: Vec<(i64, String)> =
        sqlx::query_as("SELECT id, path FROM recordings WHERE status = 'done' AND encoded = 0 AND path IS NOT NULL").fetch_all(&s.db).await.unwrap_or_default();
    for (id, path) in kept {
        let old = PathBuf::from(&path);
        let stem = old.file_stem().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
        let mp4 = old.with_file_name(format!("{stem}.mp4"));
        let making = old.with_file_name(format!("{stem}.encoding.mp4"));
        let ok = match to_mp4(&[], &old, &making).await {
            Ok(o) if o.status.success() && std::fs::metadata(&making).is_ok_and(|m| m.len() > 0) => true,
            Ok(o) => {
                tracing::warn!(recording = id, "encoding it: {}", String::from_utf8_lossy(&o.stderr).trim());
                false
            }
            Err(e) => {
                tracing::warn!(recording = id, "encoding it: {e}");
                false
            }
        };
        if !ok {
            let _ = tokio::fs::remove_file(&making).await;
            continue;
        }
        if old != mp4 {
            let _ = tokio::fs::remove_file(&old).await;
        }
        if tokio::fs::rename(&making, &mp4).await.is_err() {
            continue;
        }
        let size = std::fs::metadata(&mp4).map(|m| m.len()).unwrap_or(0);
        let _ = sqlx::query("UPDATE recordings SET path = ?, size = ?, encoded = 1 WHERE id = ?")
            .bind(mp4.to_string_lossy().into_owned())
            .bind(size as i64)
            .bind(id)
            .execute(&s.db)
            .await;
        tracing::info!(recording = id, "encoded: {}", mp4.display());
    }
}

/// Where a recording's files are made: its folder and name, without an extension.
async fn base_of(s: &AppState, r: &Recording) -> PathBuf {
    let set = crate::livetv::settings(&s.db).await.unwrap_or_default();
    folder(s, &set).join(file_name(r))
}

/// All the files a recording has beside `base` (its pieces, the list for joining them, the file).
async fn files_of(base: &std::path::Path) -> Vec<PathBuf> {
    let (Some(dir), Some(name)) = (base.parent(), base.file_name().map(|n| format!("{}.", n.to_string_lossy()))) else { return vec![] };
    let mut out = vec![];
    if let Ok(mut d) = tokio::fs::read_dir(dir).await {
        while let Ok(Some(e)) = d.next_entry().await {
            if e.file_name().to_string_lossy().starts_with(&name) {
                out.push(e.path());
            }
        }
    }
    out.sort();
    out
}

/// A recording's pieces so far (part0001.ts, …), in order, not empty.
async fn parts_of(base: &std::path::Path) -> Vec<PathBuf> {
    let name = base.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    files_of(base)
        .await
        .into_iter()
        .filter(|p| {
            let f = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            f.strip_prefix(&name).is_some_and(|rest| rest.starts_with(".part") && rest.ends_with(".ts")) && std::fs::metadata(p).is_ok_and(|m| m.len() > 0)
        })
        .collect()
}

/// A recording's files so far: each one's length (seconds, from the playlist; 0: not known) and
/// whether it's an ad.
#[derive(Default)]
struct Parts {
    files: Vec<PathBuf>,
    lengths: Vec<f64>,
    ads: Vec<bool>,
}

enum Copied {
    /// Its time is up (or the stream ended).
    Ended,
    /// Stopped: to throw away (true) or keep.
    Stopped(bool),
}

/// One piece of a live stream: its number, address, and the key it's locked with (and IV).
#[derive(Debug, PartialEq)]
pub(crate) struct Piece {
    pub(crate) seq: u64,
    /// How long it is (seconds), as the playlist says.
    pub(crate) dur: f64,
    /// Which run of pieces it's in (a new one after each #EXT-X-DISCONTINUITY: an ad, a new clip).
    pub(crate) disc: u64,
    /// An ad: between the playlist's #EXT-X-CUE-OUT and #EXT-X-CUE-IN (Tubi marks its ad breaks so),
    /// or by its address on Pluto TV (see `is_ad`).
    pub(crate) ad: bool,
    pub(crate) url: reqwest::Url,
    pub(crate) key: Option<(reqwest::Url, Option<[u8; 16]>)>,
}

/// A live playlist's pieces, how long each is meant to be (seconds), and whether it has ended.
/// `pluto`: Pluto TV's (its ads are told by their addresses).
pub(crate) fn pieces(body: &str, base: &reqwest::Url, pluto: bool) -> (Vec<Piece>, f64, bool) {
    let mut seq = 0u64;
    let mut disc = 0u64;
    let mut target = 6.0;
    let mut key: Option<(reqwest::Url, Option<[u8; 16]>)> = None;
    let mut out = vec![];
    let mut ended = false;
    let mut dur = 0.0;
    let mut cue = false;
    let attr = |line: &str, name: &str| -> Option<String> {
        let at = line.find(&format!("{name}="))? + name.len() + 1;
        let rest = &line[at..];
        Some(match rest.strip_prefix('"') {
            Some(q) => q.split('"').next().unwrap_or_default().to_string(),
            None => rest.split(',').next().unwrap_or_default().to_string(),
        })
    };
    for l in body.lines().map(str::trim) {
        if let Some(n) = l.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            seq = n.trim().parse().unwrap_or(0);
        } else if let Some(n) = l.strip_prefix("#EXT-X-DISCONTINUITY-SEQUENCE:") {
            disc = n.trim().parse().unwrap_or(0);
        } else if l == "#EXT-X-DISCONTINUITY" {
            disc += 1;
        } else if let Some(t) = l.strip_prefix("#EXT-X-TARGETDURATION:") {
            target = t.trim().parse().unwrap_or(6.0);
        } else if l.starts_with("#EXT-X-KEY:") {
            key = match attr(l, "METHOD").as_deref() {
                Some("AES-128") => attr(l, "URI").and_then(|u| base.join(&u).ok()).map(|u| {
                    let iv = attr(l, "IV").and_then(|h| {
                        let h = h.trim_start_matches("0x").trim_start_matches("0X");
                        let mut b = [0u8; 16];
                        (h.len() == 32 && (0..16).all(|i| u8::from_str_radix(&h[i * 2..i * 2 + 2], 16).map(|v| b[i] = v).is_ok())).then_some(b)
                    });
                    (u, iv)
                }),
                _ => None,
            };
        } else if l.starts_with("#EXT-X-CUE-OUT") {
            // (#EXT-X-CUE-OUT starts an ad break; #EXT-X-CUE-OUT-CONT: still in one.)
            cue = true;
        } else if l.starts_with("#EXT-X-CUE-IN") {
            cue = false;
        } else if let Some(d) = l.strip_prefix("#EXTINF:") {
            dur = d.split(',').next().and_then(|x| x.trim().parse().ok()).unwrap_or(0.0);
        } else if l == "#EXT-X-ENDLIST" {
            ended = true;
        } else if !l.is_empty() && !l.starts_with('#') {
            if let Ok(url) = base.join(l) {
                let ad = cue || (pluto && is_ad(&url));
                out.push(Piece { seq, dur, disc, ad, url, key: key.clone() });
                dur = 0.0;
            }
            seq += 1;
        }
    }
    (out, target, ended)
}

/// "3 min 20 s".
fn minutes(secs: f64) -> String {
    let s = secs.round() as i64;
    if s >= 60 { format!("{} min {} s", s / 60, s % 60) } else { format!("{s} s") }
}

/// Whether a piece of Pluto TV's stream is an ad: its programmes' clips are "…/clip/<id>_<Show>…";
/// ads come from its ad server's addresses ("/mp4/v1/c(ts)/…", "/v1/mp4/…"), and its own bumpers
/// between them are "…/clip/…_ad_bumper_…" in a "utility_clip". (Plex's streams aren't sorted.)
fn is_ad(url: &reqwest::Url) -> bool {
    let p = url.path().to_ascii_lowercase();
    !p.contains("/clip/") || p.contains("_ad_bumper") || p.contains("utility_clip") || p.contains("plutotv_error")
}

/// Unlocks an AES-128 piece (the IV: the playlist's, else its number).
pub(crate) fn unlock(data: &[u8], key: &[u8; 16], iv: Option<[u8; 16]>, seq: u64) -> anyhow::Result<Vec<u8>> {
    use aes::cipher::{BlockDecryptMut, KeyIvInit, block_padding::Pkcs7};
    let iv = iv.unwrap_or_else(|| {
        let mut b = [0u8; 16];
        b[8..].copy_from_slice(&seq.to_be_bytes());
        b
    });
    cbc::Decryptor::<aes::Aes128>::new(key.into(), &iv.into()).decrypt_padded_vec_mut::<Pkcs7>(data).map_err(|_| anyhow::anyhow!("a piece wouldn't unlock"))
}

/// Copies a live stream (one quality's playlist) into files beside `base` until `until` (Unix
/// seconds), its end, or a stop: a new file for each run of pieces (an ad or a clip can come as
/// other streams in the transport stream, which ffmpeg only sees in a file of their own), named in
/// `parts`. Err: it dropped (asked for again by the caller, with a new session).
/// `sound`: the channel's sound playlist, when its sound comes apart from the picture (each picture
/// piece is then written with the sound piece of its number, put together as the live stream does).
#[allow(clippy::too_many_arguments)]
async fn copy_hls(
    http: &reqwest::Client,
    playlist: &str,
    sound: Option<&str>,
    base: &std::path::Path,
    parts: &mut Parts,
    pluto: bool,
    until: i64,
    stop: &mut tokio::sync::oneshot::Receiver<Stop>,
) -> anyhow::Result<Copied> {
    use tokio::io::AsyncWriteExt;
    // (The file being written, and its run of pieces; a new file each time this starts.)
    let mut file: Option<(tokio::fs::File, (u64, bool))> = None;
    let mut keys: HashMap<String, [u8; 16]> = HashMap::new();
    // (Putting picture and sound together, when they come apart: one for each file.)
    let mut tidy = crate::live_stream::Tidy::new();
    let mut last: Option<u64> = None;
    let mut fails = 0;
    loop {
        if chrono::Utc::now().timestamp() >= until {
            return Ok(Copied::Ended);
        }
        let got = async {
            let r = http.get(playlist).send().await?.error_for_status()?;
            let here = r.url().clone();
            anyhow::Ok((r.text().await?, here))
        }
        .await;
        let (body, here) = match got {
            Ok(x) => x,
            Err(e) => {
                fails += 1;
                anyhow::ensure!(fails <= 5, "its playlist: {e:#}");
                tokio::time::sleep(Duration::from_secs(2)).await;
                continue;
            }
        };
        fails = 0;
        let (all, target, ended) = pieces(&body, &here, pluto);
        // The sound's pieces by number, when it comes apart (the picture's numbers).
        let sounds: HashMap<u64, Piece> = match sound {
            None => HashMap::new(),
            Some(u) => {
                let got = async {
                    let r = http.get(u).send().await?.error_for_status()?;
                    let here = r.url().clone();
                    anyhow::Ok((r.text().await?, here))
                }
                .await;
                match got {
                    Ok((b, here)) => pieces(&b, &here, pluto).0.into_iter().map(|p| (p.seq, p)).collect(),
                    Err(e) => {
                        fails += 1;
                        anyhow::ensure!(fails <= 5, "its sound playlist: {e:#}");
                        tokio::time::sleep(Duration::from_secs(2)).await;
                        continue;
                    }
                }
            }
        };
        let sound_newest = sounds.keys().max().copied();
        // From the live edge at first (the last few pieces), then each new one.
        let newest = all.last().map(|p| p.seq).unwrap_or(0);
        let from = last.map_or(newest.saturating_sub(2), |l| l + 1);
        for p in all.iter().filter(|p| p.seq >= from) {
            // (Its sound not in the sound playlist yet: next time round, with it.)
            if sound.is_some() && sound_newest.is_some_and(|n| n < p.seq) {
                break;
            }
            match stop.try_recv() {
                Ok(how) => return Ok(Copied::Stopped(matches!(how, Stop::Discard))),
                Err(tokio::sync::oneshot::error::TryRecvError::Closed) => return Ok(Copied::Stopped(false)),
                Err(_) => {}
            }
            let data = fetch_piece(http, p, &mut keys).await?;
            let new_file = file.as_ref().is_none_or(|(_, (d, a))| *d != p.disc || *a != p.ad);
            let data = match sound {
                None => data,
                Some(_) => {
                    // (Its sound piece; silence in its place if there's none, or it didn't come.)
                    let a = match sounds.get(&p.seq) {
                        Some(a) => fetch_piece(http, a, &mut keys).await.ok(),
                        None => None,
                    };
                    if new_file {
                        tidy = crate::live_stream::Tidy::new();
                    }
                    tidy.piece(&data, a.as_deref(), p.disc, p.dur)
                }
            };
            // (A new file for each run of pieces, and where ads start or stop within one.)
            if new_file {
                if let Some((mut f, _)) = file.take() {
                    f.flush().await?;
                }
                let path = named(base, &format!("part{:04}.ts", parts.files.len() + 1));
                file = Some((tokio::fs::File::create(&path).await?, (p.disc, p.ad)));
                parts.files.push(path);
                parts.lengths.push(0.0);
                parts.ads.push(p.ad);
            }
            if let Some((f, _)) = file.as_mut() {
                f.write_all(&data).await?;
            }
            if let Some(l) = parts.lengths.last_mut() {
                *l += p.dur;
            }
            last = Some(p.seq);
        }
        if let Some((f, _)) = file.as_mut() {
            f.flush().await?;
        }
        if ended {
            // (Ended before its time: the service ended this session's stream. Picked up again.)
            anyhow::ensure!(chrono::Utc::now().timestamp() >= until - 10, "the stream ended early");
            return Ok(Copied::Ended);
        }
        let wait = Duration::from_secs_f64((target / 2.0).clamp(1.0, 6.0));
        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
            how = &mut *stop => return Ok(Copied::Stopped(matches!(how, Ok(Stop::Discard)))),
        }
    }
}

/// A piece of a playlist, unlocked if it's locked.
async fn fetch_piece(http: &reqwest::Client, p: &Piece, keys: &mut HashMap<String, [u8; 16]>) -> anyhow::Result<Vec<u8>> {
    let data = http.get(p.url.clone()).send().await?.error_for_status()?.bytes().await?;
    Ok(match &p.key {
        Some((u, iv)) => {
            let k = match keys.get(u.as_str()) {
                Some(k) => *k,
                None => {
                    let b = http.get(u.clone()).send().await?.error_for_status()?.bytes().await?;
                    let k: [u8; 16] = b.as_ref().try_into().map_err(|_| anyhow::anyhow!("a key that isn't 16 bytes"))?;
                    keys.insert(u.to_string(), k);
                    k
                }
            };
            unlock(&data, &k, *iv, p.seq)?
        }
        None => data.to_vec(),
    })
}

/// A file next to `base` with an extension added (not swapped: the name ends "…20.00)").
fn named(base: &std::path::Path, ext: &str) -> PathBuf {
    let mut s = base.as_os_str().to_os_string();
    s.push(".");
    s.push(ext);
    PathBuf::from(s)
}

/// "Title - Episode (Channel, 2026-12-31 20.00)", made safe as a file name.
fn file_name(r: &Recording) -> String {
    let when = chrono::DateTime::from_timestamp(r.start, 0).map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d %H.%M").to_string()).unwrap_or_default();
    let mut name = r.title.clone();
    if let Some(e) = r.episode.as_deref().filter(|e| !e.is_empty()) {
        name = format!("{name} - {e}");
    }
    let name = format!("{name} ({}, {when})", r.channel_name);
    let safe: String =
        name.chars().map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() { '_' } else { c }).collect();
    safe.chars().take(180).collect::<String>().trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_live_playlist() {
        let base = reqwest::Url::parse("https://cdn.example/ch/720/playlist.m3u8?jwt=x").unwrap();
        let body = "#EXTM3U\n#EXT-X-TARGETDURATION:5\n#EXT-X-MEDIA-SEQUENCE:41\n#EXT-X-KEY:METHOD=AES-128,URI=\"https://keys.example/k1\"\n#EXTINF:5,\nseg41.ts\n#EXT-X-DISCONTINUITY\n#EXT-X-KEY:METHOD=NONE\n#EXTINF:5,\nhttps://ads.example/ad.ts\n#EXT-X-KEY:METHOD=AES-128,URI=\"k2\",IV=0x000102030405060708090a0b0c0d0e0f\n#EXTINF:5,\nseg43.ts\n";
        let (p, target, ended) = pieces(body, &base, true);
        assert_eq!((target, ended, p.len()), (5.0, false, 3));
        assert_eq!((p[0].seq, p[0].url.as_str(), p[0].dur), (41, "https://cdn.example/ch/720/seg41.ts", 5.0));
        assert_eq!(p[0].key.as_ref().map(|k| k.0.as_str()), Some("https://keys.example/k1"));
        assert_eq!((p[1].seq, p[1].key.is_none()), (42, true));
        // (A new run after the discontinuity: the ad, and what follows it.)
        assert_eq!((p[0].disc, p[1].disc, p[2].disc), (0, 1, 1));
        // (Not Pluto's programme clips: these are all "ads".)
        assert!(p[1].ad);
        let (u, iv) = p[2].key.clone().unwrap();
        assert_eq!(u.as_str(), "https://cdn.example/ch/720/k2");
        assert_eq!(iv.unwrap()[15], 0x0f);
    }

    #[test]
    fn cued_ads() {
        let base = reqwest::Url::parse("https://cdn.example/v.m3u8").unwrap();
        let body = "#EXTM3U\n#EXTINF:6,\na.ts\n#EXT-X-CUE-OUT:Duration=60\n#EXTINF:6,\nad1.ts\n#EXT-X-CUE-OUT-CONT:ElapsedTime=6,Duration=60\n#EXTINF:6,\nad2.ts\n#EXT-X-CUE-IN\n#EXTINF:6,\nb.ts\n";
        let (p, ..) = pieces(body, &base, false);
        assert_eq!(p.iter().map(|x| x.ad).collect::<Vec<_>>(), [false, true, true, false]);
    }

    #[test]
    fn pluto_ads() {
        let u = |s: &str| reqwest::Url::parse(s).unwrap();
        assert!(!is_ad(&u("https://siloh-ns1.plutotv.net/991_CBS_TV/clip/6b05e18ee94c65a6a1da8837_Cheers_Bar_Wars_VII_S11E19/720pDRM/20261124/hls_1.ts")));
        assert!(is_ad(&u("https://siloh-ns1.plutotv.net/mp4/v1/c(ts)/h(default)/abc/seg_1.ts")));
        assert!(is_ad(&u("https://siloh-ns1.plutotv.net/v1/mp4/c(ts)/h(default)/abc/seg_1.ts")));
        assert!(is_ad(&u(
            "https://siloh-ns1.plutotv.net/534_pluto_tv_o_o/clip/6b05e18ee94c65a6a1da8837_ptv-7423_ad_bumper_animation_orbit_10/1080p_utility_clip_static/x.ts"
        )));
        assert_eq!(minutes(200.4), "3 min 20 s");
    }

    #[test]
    fn pieces_unlock() {
        use aes::cipher::{BlockEncryptMut, KeyIvInit, block_padding::Pkcs7};
        let key = [7u8; 16];
        let plain = b"a transport stream piece, more or less".to_vec();
        // (No IV in the playlist: the piece's number, as 16 bytes.)
        let mut iv = [0u8; 16];
        iv[8..].copy_from_slice(&42u64.to_be_bytes());
        let locked = cbc::Encryptor::<aes::Aes128>::new(&key.into(), &iv.into()).encrypt_padded_vec_mut::<Pkcs7>(&plain);
        assert_eq!(unlock(&locked, &key, None, 42).unwrap(), plain);
        assert!(unlock(&locked, &key, None, 43).is_err() || unlock(&locked, &key, None, 43).unwrap() != plain);
    }

    #[tokio::test]
    async fn a_recordings_own_files() {
        let dir = std::env::temp_dir().join(format!("pf-rec-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let base = dir.join("Show (Ch, 2026-12-31 20.00)");
        for (f, bytes) in [
            ("Show (Ch, 2026-12-31 20.00).part0002.ts", 3),
            ("Show (Ch, 2026-12-31 20.00).part0001.ts", 3),
            ("Show (Ch, 2026-12-31 20.00).part0003.ts", 0),
            ("Show (Ch, 2026-12-31 20.00).parts.txt", 1),
            // (Another recording whose name begins the same: not this one's.)
            ("Show (Ch, 2026-12-31 20.00) 2.part0001.ts", 3),
            ("Show (Ch, 2026-12-31 21.00).part0001.ts", 3),
        ] {
            std::fs::write(dir.join(f), vec![0u8; bytes]).unwrap();
        }
        let names = |v: Vec<PathBuf>| v.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>();
        assert_eq!(names(parts_of(&base).await), ["Show (Ch, 2026-12-31 20.00).part0001.ts", "Show (Ch, 2026-12-31 20.00).part0002.ts"]);
        assert_eq!(files_of(&base).await.len(), 4);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn file_names() {
        let r = Recording {
            id: 1,
            channel_id: "pluto-1".into(),
            channel_name: "Pluto TV Sci-Fi".into(),
            start: 1798749000,
            end: 1798752600,
            title: "Star Trek: Voyager".into(),
            episode: Some("Caretaker / Part 1?".into()),
            summary: String::new(),
            status: "scheduled".into(),
            path: None,
            size: None,
            error: None,
        };
        let n = file_name(&r);
        assert!(n.starts_with("Star Trek_ Voyager - Caretaker _ Part 1_ (Pluto TV Sci-Fi, "), "{n}");
        assert!(!n.contains('/') && !n.contains(':'));
        assert!(named(std::path::Path::new("/r/X (C, 2026-12-31 20.00)"), "mp4").to_string_lossy().ends_with("20.00).mp4"));
    }

    /// (Against Pluto, by hand: `cargo test -p playfish-server real_recording -- --ignored`, with
    /// PF_CHANNEL and PF_DIR set.) The recorder's copying, twenty seconds of a real channel.
    #[tokio::test]
    #[ignore]
    async fn real_recording() {
        let ch = std::env::var("PF_CHANNEL").unwrap();
        let dir = std::path::PathBuf::from(std::env::var("PF_DIR").unwrap());
        let http = reqwest::Client::builder().user_agent(crate::livetv::BROWSER).timeout(Duration::from_secs(30)).build().unwrap();
        let client = format!("{:032x}", rand::random::<u128>());
        let boot: serde_json::Value = http
            .get(format!("https://boot.pluto.tv/v4/start?appName=web&appVersion=0.3.0&deviceVersion=0.3.0&deviceModel=server&deviceMake=playfish&deviceType=web&clientID={client}&clientModelNumber=1.0.0&serverSideAds=false"))
            .send().await.unwrap().json().await.unwrap();
        let path = format!(
            "/v2/stitch/hls/channel/{ch}/master.m3u8?{}&jwt={}&masterJWTPassthrough=true",
            boot["stitcherParams"].as_str().unwrap_or_default(),
            boot["sessionToken"].as_str().unwrap()
        );
        let masters = [format!("https://ipv4.pluto.tv/api/tn/video/playout{path}"), format!("{}{path}", boot["servers"]["stitcher"].as_str().unwrap())];
        let (video, sound) = crate::live_stream::first_answering(&http, &masters).await.unwrap();
        println!("picture {}\nsound {:?}", crate::live_stream::short(&video), sound.as_deref().map(crate::live_stream::short));
        let mut parts = Parts { lengths: vec![], ads: vec![], files: vec![] };
        let (_keep, mut stop) = tokio::sync::oneshot::channel();
        let until = chrono::Utc::now().timestamp() + 20;
        let done = copy_hls(&http, &video, sound.as_deref(), &dir.join("rec"), &mut parts, true, until, &mut stop).await;
        println!("copied: {:?}", done.map(|c| matches!(c, Copied::Ended)));
        for ((f, l), a) in parts.files.iter().zip(&parts.lengths).zip(&parts.ads) {
            println!("part {} {:.1} s ad={a} {} bytes", f.display(), l, std::fs::metadata(f).map(|m| m.len()).unwrap_or(0));
        }
    }
}
