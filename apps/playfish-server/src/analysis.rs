// apps/playfish-server/src/analysis.rs
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Background jobs for preview thumbnails and intro/credits detection.

//! Work done in the background, one job at a time and at low priority: preview thumbnails for
//! the timeline (one every ten seconds, ten by ten on a sheet), and where a season's intros and
//! credits are (by comparing the sound of neighbouring episodes, see fingerprint.rs).

use crate::fingerprint::{HOP_SECONDS, RATE, fingerprint, shared_span};
use crate::transcode::Probe;
use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;
use tokio::sync::mpsc;

/// Seconds between preview thumbnails.
pub const PREVIEW_EVERY: f64 = 10.0;
const PREVIEW_WIDTH: u32 = 240;
const TILES: u32 = 10;

/// An intro is at least this long and at most…
const INTRO_MIN: f64 = 12.0;
const INTRO_MAX: f64 = 150.0;
/// …and credits at least this long.
const CREDITS_MIN: f64 = 15.0;
/// Shared pieces of sound count from 5 s, and pieces up to 20 s apart are one span (frames).
const PIECE: usize = 50;
const JOIN: usize = 200;

/// A file as it is now (its path, size and time), as a short key.
pub fn file_key(path: &Path) -> Option<String> {
    let m = std::fs::metadata(path).ok()?;
    let time = m.modified().ok()?.duration_since(SystemTime::UNIX_EPOCH).ok()?.as_secs();
    let h = Sha256::digest(format!("{}|{}|{time}", path.display(), m.len()).as_bytes());
    Some(h.iter().take(12).map(|b| format!("{b:02x}")).collect())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreviewManifest {
    /// Seconds between thumbnails.
    pub interval: f64,
    pub width: u32,
    pub height: u32,
    pub columns: u32,
    pub rows: u32,
    pub sheets: u32,
    /// Thumbnails in all.
    pub count: u32,
}

/// An episode of a season to look at.
pub struct SeasonEpisode {
    pub path: PathBuf,
    pub key: String,
    pub duration: f64,
}

enum Job {
    Previews { key: String, input: PathBuf, probe: Probe },
    Season { key: String, episodes: Vec<SeasonEpisode> },
}

pub struct Analysis {
    dir: PathBuf,
    /// Two queues, so a long film's previews don't hold up a season's intros.
    previews_tx: mpsc::UnboundedSender<Job>,
    seasons_tx: mpsc::UnboundedSender<Job>,
    pending: std::sync::Arc<Mutex<HashSet<String>>>,
}

impl Analysis {
    /// Starts the workers; previews are kept in `dir`.
    pub fn start(dir: PathBuf, db: SqlitePool) -> Self {
        let pending = std::sync::Arc::new(Mutex::new(HashSet::new()));
        let previews_tx = Self::worker(dir.clone(), db.clone(), pending.clone());
        let seasons_tx = Self::worker(dir.clone(), db, pending.clone());
        Analysis { dir, previews_tx, seasons_tx, pending }
    }

    fn worker(dir: PathBuf, db: SqlitePool, pending: std::sync::Arc<Mutex<HashSet<String>>>) -> mpsc::UnboundedSender<Job> {
        let (tx, mut rx) = mpsc::unbounded_channel::<Job>();
        let (d, p) = (dir, pending);
        tokio::spawn(async move {
            while let Some(job) = rx.recv().await {
                let key = match &job {
                    Job::Previews { key, .. } | Job::Season { key, .. } => key.clone(),
                };
                let started = std::time::Instant::now();
                let r = match job {
                    Job::Previews { key, input, probe } => previews(&d, &key, &input, &probe).await.map(|m| format!("{} preview sheets", m.sheets)),
                    Job::Season { episodes, .. } => season(&db, &episodes).await,
                };
                match r {
                    Ok(what) => tracing::info!("analysis {key}: {what} ({:.0} s)", started.elapsed().as_secs_f64()),
                    Err(e) => tracing::warn!("analysis {key}: {e:#}"),
                }
                p.lock().unwrap().remove(&key);
            }
        });
        tx
    }

    fn enqueue(&self, key: String, job: Job) {
        if self.pending.lock().unwrap().insert(key) {
            let tx = match job {
                Job::Previews { .. } => &self.previews_tx,
                Job::Season { .. } => &self.seasons_tx,
            };
            let _ = tx.send(job);
        }
    }

    /// A file's preview manifest, or None while it's being made (asking starts it).
    pub fn previews(&self, input: &Path, probe: &Probe) -> Option<PreviewManifest> {
        let key = file_key(input)?;
        if let Some(m) = std::fs::read(self.dir.join(&key).join("manifest.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()) {
            return Some(m);
        }
        if probe.video.is_some() && probe.duration > PREVIEW_EVERY {
            self.enqueue(format!("previews {key}"), Job::Previews { key, input: input.to_path_buf(), probe: probe.clone() });
        }
        None
    }

    /// A preview sheet's file.
    pub fn sheet(&self, input: &Path, n: u32) -> Option<PathBuf> {
        let p = self.dir.join(file_key(input)?).join(format!("sheet{:03}.jpg", n + 1));
        p.is_file().then_some(p)
    }

    /// Looks for a season's intros and credits (unless it's being looked at already).
    pub fn season(&self, key: String, episodes: Vec<SeasonEpisode>) {
        if episodes.len() >= 2 {
            self.enqueue(format!("season {key}"), Job::Season { key, episodes });
        }
    }

    pub fn busy_with(&self, key: &str) -> bool {
        self.pending.lock().unwrap().contains(key)
    }
}

/// ffmpeg at low priority.
fn low_priority() -> tokio::process::Command {
    let mut c = tokio::process::Command::new("nice");
    c.args(["-n", "15", "ffmpeg", "-hide_banner", "-loglevel", "error", "-nostdin"]).kill_on_drop(true);
    c
}

async fn previews(dir: &Path, key: &str, input: &Path, probe: &Probe) -> anyhow::Result<PreviewManifest> {
    let Some(v) = &probe.video else { bail!("no video") };
    let height = ((PREVIEW_WIDTH as f64 * v.height.max(1) as f64 / v.width.max(1) as f64 / 2.0).round() as u32 * 2).max(2);
    let size = if v.hdr {
        format!(
            "zscale=w={PREVIEW_WIDTH}:h={height}:t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,tonemap=tonemap=hable:desat=0,zscale=t=bt709:m=bt709:r=pc,format=yuvj420p"
        )
    } else {
        format!("scale={PREVIEW_WIDTH}:{height},format=yuvj420p")
    };
    let tmp = dir.join(format!("{key}.part"));
    let _ = tokio::fs::remove_dir_all(&tmp).await;
    tokio::fs::create_dir_all(&tmp).await?;
    let out = low_priority()
        // Only keyframes are decoded: much faster, and close enough for thumbnails.
        .args(["-skip_frame", "nokey", "-i"])
        .arg(input)
        .args(["-map", &format!("0:{}", v.index), "-an", "-sn", "-dn", "-vf", &format!("fps=1/{PREVIEW_EVERY},{size},tile={TILES}x{TILES}"), "-q:v", "5"])
        .arg(tmp.join("sheet%03d.jpg"))
        .output()
        .await
        .context("can't run ffmpeg")?;
    if !out.status.success() {
        let _ = tokio::fs::remove_dir_all(&tmp).await;
        bail!("ffmpeg: {}", String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or(""));
    }
    let sheets = std::fs::read_dir(&tmp)?.flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".jpg")).count() as u32;
    if sheets == 0 {
        bail!("ffmpeg made no thumbnails");
    }
    let m = PreviewManifest {
        interval: PREVIEW_EVERY,
        width: PREVIEW_WIDTH,
        height,
        columns: TILES,
        rows: TILES,
        sheets,
        count: (probe.duration / PREVIEW_EVERY).ceil() as u32,
    };
    tokio::fs::write(tmp.join("manifest.json"), serde_json::to_vec(&m)?).await?;
    let done = dir.join(key);
    let _ = tokio::fs::remove_dir_all(&done).await;
    tokio::fs::rename(&tmp, &done).await?;
    Ok(m)
}

/// The sound of `seconds` of a file from `from`, as fingerprints.
async fn sound(input: &Path, from: f64, seconds: f64) -> anyhow::Result<Vec<u32>> {
    let out = low_priority()
        .args(["-ss", &format!("{from:.2}"), "-t", &format!("{seconds:.2}"), "-i"])
        .arg(input)
        .args(["-map", "0:a:0", "-ac", "1", "-ar", &RATE.to_string(), "-f", "s16le", "-"])
        .output()
        .await
        .context("can't run ffmpeg")?;
    if !out.status.success() {
        bail!("ffmpeg: {}", String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or(""));
    }
    let samples: Vec<i16> = out.stdout.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
    Ok(tokio::task::spawn_blocking(move || fingerprint(&samples)).await?)
}

/// How much of the start and end of an episode is looked at.
fn windows(duration: f64) -> ((f64, f64), (f64, f64)) {
    let start = (600.0f64).min(duration * 0.45);
    let end = (480.0f64).min(duration * 0.35);
    ((0.0, start), (duration - end, end))
}

#[derive(Default, Clone, Copy)]
struct Found {
    intro: Option<(f64, f64)>,
    credits: Option<(f64, f64)>,
}

/// Compares each episode with the next: what they share near the start is the intro, near the
/// end the credits.
async fn season(db: &SqlitePool, episodes: &[SeasonEpisode]) -> anyhow::Result<String> {
    let mut starts = vec![];
    let mut ends = vec![];
    for e in episodes {
        let ((s0, sl), (e0, el)) = windows(e.duration);
        let listen = |from: f64, len: f64| async move {
            sound(&e.path, from, len).await.unwrap_or_else(|err| {
                tracing::warn!("analysis: {}: {err:#}", e.path.display());
                vec![]
            })
        };
        starts.push(listen(s0, sl).await);
        ends.push((e0, listen(e0, el).await));
    }
    // Each episode against up to two on either side: the longest plausible span wins (an intro
    // whose gags differ more from one neighbour than another still comes out whole).
    let mut found = vec![Found::default(); episodes.len()];
    let secs = |f: usize| f as f64 * HOP_SECONDS;
    let starts = std::sync::Arc::new(starts);
    let ends = std::sync::Arc::new(ends);
    for i in 0..episodes.len() {
        let partners: Vec<usize> = [i.wrapping_sub(2), i.wrapping_sub(1), i + 1, i + 2].into_iter().filter(|j| *j < episodes.len() && *j != i).collect();
        let (st, en) = (starts.clone(), ends.clone());
        let (intro, credits) = tokio::task::spawn_blocking(move || {
            let mut intro: Option<(usize, usize)> = None;
            let mut credits: Option<(usize, usize)> = None;
            for j in partners {
                if let Some((fa, _, len)) = shared_span(&st[i], &st[j], PIECE, JOIN)
                    && (INTRO_MIN..=INTRO_MAX).contains(&secs(len))
                    && intro.is_none_or(|(_, l)| len > l)
                {
                    intro = Some((fa, len));
                }
                if let Some((fa, _, len)) = shared_span(&en[i].1, &en[j].1, PIECE, JOIN)
                    && secs(len) >= CREDITS_MIN
                    && credits.is_none_or(|(_, l)| len > l)
                {
                    credits = Some((fa, len));
                }
            }
            (intro, credits)
        })
        .await?;
        found[i].intro = intro.map(|(fa, len)| (secs(fa), secs(fa) + secs(len)));
        found[i].credits = credits.map(|(fa, _)| (ends[i].0 + secs(fa), episodes[i].duration));
    }
    for (e, f) in episodes.iter().zip(&found) {
        save(db, &e.key, f.intro, f.credits).await?;
    }
    let (intros, credits) = (found.iter().filter(|f| f.intro.is_some()).count(), found.iter().filter(|f| f.credits.is_some()).count());
    Ok(format!("intros in {intros} and credits in {credits} of {} episodes", episodes.len()))
}

pub async fn save(db: &SqlitePool, key: &str, intro: Option<(f64, f64)>, credits: Option<(f64, f64)>) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO markers (file_key, intro_start, intro_end, credits_start, credits_end, scanned_at) VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT (file_key) DO UPDATE SET intro_start = excluded.intro_start, intro_end = excluded.intro_end,
             credits_start = excluded.credits_start, credits_end = excluded.credits_end, scanned_at = excluded.scanned_at",
    )
    .bind(key)
    .bind(intro.map(|x| x.0))
    .bind(intro.map(|x| x.1))
    .bind(credits.map(|x| x.0))
    .bind(credits.map(|x| x.1))
    .bind(crate::db::now())
    .execute(db)
    .await?;
    Ok(())
}

#[derive(Debug, Clone, Copy, Serialize, sqlx::FromRow)]
pub struct Markers {
    pub intro_start: Option<f64>,
    pub intro_end: Option<f64>,
    pub credits_start: Option<f64>,
    pub credits_end: Option<f64>,
}

pub async fn markers(db: &SqlitePool, key: &str) -> sqlx::Result<Option<Markers>> {
    sqlx::query_as("SELECT intro_start, intro_end, credits_start, credits_end FROM markers WHERE file_key = ?").bind(key).fetch_optional(db).await
}

/// Intro and credits from chapter names, when a file has them ("Opening", "Intro", "Credits").
pub fn from_chapters(probe: &Probe) -> Markers {
    let named = |words: &[&str]| probe.chapters.iter().find(|c| words.iter().any(|w| c.title.to_lowercase().contains(w)));
    let intro = named(&["intro", "opening"]);
    let credits = named(&["credits", "end titles", "ending"]);
    Markers {
        intro_start: intro.map(|c| c.start),
        intro_end: intro.map(|c| c.end),
        credits_start: credits.map(|c| c.start),
        credits_end: credits.map(|c| c.end),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_at_the_ends() {
        let close = |a: ((f64, f64), (f64, f64)), b: ((f64, f64), (f64, f64))| {
            [a.0.0 - b.0.0, a.0.1 - b.0.1, a.1.0 - b.1.0, a.1.1 - b.1.1].iter().all(|d| d.abs() < 1e-6)
        };
        assert!(close(windows(1300.0), ((0.0, 585.0), (845.0, 455.0))), "a 22-minute episode");
        assert!(close(windows(5400.0), ((0.0, 600.0), (4920.0, 480.0))), "a film-length one");
    }
}
