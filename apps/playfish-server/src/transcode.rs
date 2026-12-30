// apps/playfish-server/src/transcode.rs
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Decides how to play a file (direct, remux or convert) and runs ffmpeg HLS sessions.

//! Playing files the browser can't: ffprobe says what's in a file, the browser says what it can
//! decode, and the file is then played as it is, repackaged (video and sound copied into HLS), or
//! converted (sound to AAC, video to 1080p H.264, tone-mapped when it's HDR).
//!
//! Converted and repackaged files are played as HLS: ffmpeg writes 6-second fMP4 segments into a
//! session folder and the browser fetches them as it plays. A seek past what's been written
//! starts a new session there. ffmpeg is paused when it gets well ahead of the viewer, and a
//! session nobody has asked anything of for a minute is stopped and its folder removed.

use crate::hwaccel::{self, Accel};
use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use tokio::process::Child;

/// Segment length, seconds.
const SEGMENT: u32 = 6;
/// ffmpeg is paused once this many segments are ready beyond the last one asked for…
const AHEAD_PAUSE: i64 = 30;
/// …and carries on when the viewer is within this many.
const AHEAD_RESUME: i64 = 15;
/// A session nobody has asked anything of for this long is stopped.
const IDLE: Duration = Duration::from_secs(60);
/// Converted video is at most this wide.
const MAX_WIDTH: u32 = 1920;

// ------------------------------------------------------------------ what's in a file

#[derive(Debug, Clone, Serialize)]
pub struct Probe {
    pub duration: f64,
    /// ffprobe's format name, e.g. "matroska,webm" or "mov,mp4,m4a,3gp,3g2,mj2".
    pub container: String,
    pub video: Option<VideoStream>,
    pub audio: Vec<AudioStream>,
    pub subtitles: Vec<SubtitleStream>,
    /// The whole file's bit rate, bits/s (0: unknown).
    pub bit_rate: u64,
    pub chapters: Vec<Chapter>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Chapter {
    pub start: f64,
    pub end: f64,
    pub title: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SubtitleStream {
    pub index: u32,
    pub codec: String,
    pub language: Option<String>,
    pub title: Option<String>,
    pub forced: bool,
    pub default: bool,
    /// Text (shown over the video) rather than pictures (burned into it).
    pub text: bool,
}

/// Subtitle codecs that are text; the rest (PGS, DVD, DVB) are pictures.
fn text_subtitles(codec: &str) -> bool {
    matches!(codec, "subrip" | "srt" | "ass" | "ssa" | "webvtt" | "mov_text" | "text")
}

#[derive(Debug, Clone, Serialize)]
pub struct VideoStream {
    pub index: u32,
    pub codec: String,
    pub pix_fmt: String,
    pub width: u32,
    pub height: u32,
    pub hdr: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct AudioStream {
    pub index: u32,
    pub codec: String,
    pub channels: u32,
    pub language: Option<String>,
    pub default: bool,
}

#[derive(Deserialize)]
struct FfprobeOut {
    format: FfFormat,
    #[serde(default)]
    streams: Vec<FfStream>,
    #[serde(default)]
    chapters: Vec<FfChapter>,
}

#[derive(Deserialize)]
struct FfChapter {
    start_time: String,
    end_time: String,
    #[serde(default)]
    tags: HashMap<String, String>,
}

#[derive(Deserialize)]
struct FfFormat {
    format_name: String,
    duration: Option<String>,
    bit_rate: Option<String>,
}

#[derive(Deserialize, Default)]
struct FfStream {
    index: u32,
    codec_type: Option<String>,
    codec_name: Option<String>,
    pix_fmt: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    color_transfer: Option<String>,
    channels: Option<u32>,
    #[serde(default)]
    tags: HashMap<String, String>,
    #[serde(default)]
    disposition: HashMap<String, i64>,
}

fn parse_probe(json: &[u8]) -> anyhow::Result<Probe> {
    let out: FfprobeOut = serde_json::from_slice(json).context("ffprobe's answer")?;
    let disp = |s: &FfStream, k: &str| s.disposition.get(k).copied().unwrap_or(0) == 1;
    let video = out
        .streams
        .iter()
        // Cover art is stored as a video stream too.
        .find(|s| s.codec_type.as_deref() == Some("video") && !disp(s, "attached_pic"))
        .map(|s| VideoStream {
            index: s.index,
            codec: s.codec_name.clone().unwrap_or_default(),
            pix_fmt: s.pix_fmt.clone().unwrap_or_default(),
            width: s.width.unwrap_or(0),
            height: s.height.unwrap_or(0),
            hdr: matches!(s.color_transfer.as_deref(), Some("smpte2084" | "arib-std-b67")),
        });
    let audio = out
        .streams
        .iter()
        .filter(|s| s.codec_type.as_deref() == Some("audio"))
        .map(|s| AudioStream {
            index: s.index,
            codec: s.codec_name.clone().unwrap_or_default(),
            channels: s.channels.unwrap_or(2),
            language: s.tags.get("language").cloned(),
            default: disp(s, "default"),
        })
        .collect();
    let subtitles = out
        .streams
        .iter()
        .filter(|s| s.codec_type.as_deref() == Some("subtitle"))
        .map(|s| {
            let codec = s.codec_name.clone().unwrap_or_default();
            let title = s.tags.get("title").cloned();
            SubtitleStream {
                index: s.index,
                text: text_subtitles(&codec),
                forced: disp(s, "forced") || title.as_deref().is_some_and(|t| t.to_lowercase().contains("forced")),
                default: disp(s, "default"),
                language: s.tags.get("language").cloned(),
                title,
                codec,
            }
        })
        .collect();
    Ok(Probe {
        duration: out.format.duration.and_then(|d| d.parse().ok()).unwrap_or(0.0),
        bit_rate: out.format.bit_rate.and_then(|b| b.parse().ok()).unwrap_or(0),
        container: out.format.format_name,
        video,
        audio,
        subtitles,
        chapters: out
            .chapters
            .iter()
            .enumerate()
            .map(|(i, c)| Chapter {
                start: c.start_time.parse().unwrap_or(0.0),
                end: c.end_time.parse().unwrap_or(0.0),
                title: c.tags.get("title").cloned().filter(|t| !t.trim().is_empty()).unwrap_or_else(|| format!("Chapter {}", i + 1)),
            })
            .collect(),
    })
}

/// A file as it is now: path, size and time.
type FileKey = (PathBuf, u64, SystemTime);

/// What's in a file (remembered while the file stays the same).
pub async fn probe(path: &Path) -> anyhow::Result<Probe> {
    static CACHE: Mutex<Option<HashMap<FileKey, Probe>>> = Mutex::new(None);
    let m = tokio::fs::metadata(path).await.with_context(|| format!("{} isn't there", path.display()))?;
    let key = (path.to_path_buf(), m.len(), m.modified().unwrap_or(SystemTime::UNIX_EPOCH));
    if let Some(p) = CACHE.lock().unwrap().get_or_insert_with(HashMap::new).get(&key) {
        return Ok(p.clone());
    }
    let out = tokio::process::Command::new("ffprobe")
        .args(["-v", "error", "-print_format", "json", "-show_format", "-show_streams", "-show_chapters"])
        .arg(path)
        .kill_on_drop(true)
        .output()
        .await
        .context("can't run ffprobe (is ffmpeg installed?)")?;
    if !out.status.success() {
        bail!("ffprobe: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    let p = parse_probe(&out.stdout)?;
    let mut cache = CACHE.lock().unwrap();
    let cache = cache.get_or_insert_with(HashMap::new);
    if cache.len() > 500 {
        cache.clear();
    }
    cache.insert(key, p.clone());
    Ok(p)
}

// ------------------------------------------------------------------ what to do with it

/// What the browser says it can decode.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Caps {
    pub h264: bool,
    pub hevc: bool,
    pub vp9: bool,
    pub av1: bool,
    pub ac3: bool,
    pub eac3: bool,
    pub flac: bool,
    pub opus: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Video {
    Copy,
    Convert,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Audio {
    Copy,
    Convert,
    None,
}

#[derive(Debug, Clone, Serialize)]
pub struct Plan {
    /// The file can be played as it is.
    pub direct: bool,
    pub video: Video,
    pub audio: Audio,
    /// The audio stream used (ffprobe's index).
    #[serde(skip)]
    pub audio_index: Option<u32>,
    /// A picture subtitle stream burned into the video.
    #[serde(skip)]
    pub burn: Option<u32>,
    /// A text subtitle stream written beside the segments as WebVTT (subs.vtt).
    #[serde(skip)]
    pub text_sub: Option<u32>,
    /// Converted video is at most this wide…
    #[serde(skip)]
    pub max_width: u32,
    /// …and this many kbit/s.
    #[serde(skip)]
    pub max_kbps: u32,
    /// x264's speed preset and quality (CRF) for converting on the CPU.
    #[serde(skip)]
    pub preset: String,
    #[serde(skip)]
    pub crf: u32,
    /// Said to the viewer: what's being done and why.
    pub summary: String,
}

/// The quality someone asked for: the file as it is, or a cap on size and bit rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
pub enum Quality {
    #[default]
    #[serde(rename = "original")]
    Original,
    #[serde(rename = "1080p-20")]
    P1080High,
    #[serde(rename = "1080p-12")]
    P1080,
    #[serde(rename = "1080p-8")]
    P1080Low,
    #[serde(rename = "720p-4")]
    P720,
    #[serde(rename = "720p-2")]
    P720Low,
    #[serde(rename = "480p-1.5")]
    P480,
}

impl Quality {
    const ORDER: [Quality; 7] = [Quality::Original, Quality::P1080High, Quality::P1080, Quality::P1080Low, Quality::P720, Quality::P720Low, Quality::P480];

    /// The lower of two qualities (for a person's limit).
    pub fn worse(self, other: Quality) -> Quality {
        let rank = |q: Quality| Self::ORDER.iter().position(|x| *x == q).unwrap_or(0);
        if rank(other) > rank(self) { other } else { self }
    }

    /// (width, kbit/s), None for the original.
    pub fn cap(self) -> Option<(u32, u32)> {
        match self {
            Quality::Original => None,
            Quality::P1080High => Some((1920, 20_000)),
            Quality::P1080 => Some((1920, 12_000)),
            Quality::P1080Low => Some((1920, 8_000)),
            Quality::P720 => Some((1280, 4_000)),
            Quality::P720Low => Some((1280, 2_000)),
            Quality::P480 => Some((854, 1_500)),
        }
    }
}

/// What someone picked: a sound track, subtitles inside the file, a quality.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Choice {
    /// ffprobe's index of the audio stream (None: the default).
    pub audio: Option<u32>,
    /// ffprobe's index of a subtitle stream inside the file. (Subtitle files beside it
    /// don't change how the video is played.)
    pub subtitle: Option<u32>,
    pub quality: Quality,
}

pub fn codec_name(c: &str) -> String {
    match c {
        "h264" => "H.264".into(),
        "hevc" => "HEVC".into(),
        "ac3" => "AC-3".into(),
        "eac3" => "E-AC-3".into(),
        "dts" => "DTS".into(),
        "truehd" => "TrueHD".into(),
        "aac" => "AAC".into(),
        "mpeg4" => "MPEG-4".into(),
        "mpeg2video" => "MPEG-2".into(),
        other => other.to_uppercase(),
    }
}

fn channels(n: u32) -> String {
    match n {
        1 => "mono".into(),
        2 => "stereo".into(),
        6 => "5.1".into(),
        8 => "7.1".into(),
        n => format!("{n} ch"),
    }
}

/// The sound to play: the default stream, else the first.
fn pick_audio(p: &Probe) -> Option<&AudioStream> {
    p.audio.iter().find(|a| a.default).or_else(|| p.audio.first())
}

pub fn plan(p: &Probe, path: &Path, caps: &Caps, choice: &Choice) -> Plan {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let audio = choice.audio.and_then(|i| p.audio.iter().find(|a| a.index == i)).or_else(|| pick_audio(p));
    let ten_bit = |v: &VideoStream| v.pix_fmt.contains("10") || v.pix_fmt.contains("12");
    // Video the browser decodes as it is.
    let video_ok = p.video.as_ref().is_none_or(|v| match v.codec.as_str() {
        "h264" => caps.h264 && !ten_bit(v),
        "hevc" => caps.hevc,
        "vp9" => caps.vp9,
        "av1" => caps.av1,
        _ => false,
    });
    // …and video that can also be copied into HLS's fMP4 segments.
    let video_copy = video_ok && p.video.as_ref().is_some_and(|v| matches!(v.codec.as_str(), "h264" | "hevc"));
    let audio_ok = audio.is_none_or(|a| match a.codec.as_str() {
        "aac" | "mp3" => true,
        "ac3" => caps.ac3,
        "eac3" => caps.eac3,
        "flac" => caps.flac,
        "opus" => caps.opus,
        _ => false,
    });
    // Browsers play a file's first sound track: another one needs repackaging.
    let first_audio = audio.is_none_or(|a| p.audio.first().is_some_and(|f| f.index == a.index));
    let subtitle = choice.subtitle.and_then(|i| p.subtitles.iter().find(|s| s.index == i));
    let burn = subtitle.filter(|s| !s.text).map(|s| s.index);
    let text_sub = subtitle.filter(|s| s.text).map(|s| s.index);
    // A lower quality than the file's: converted down to it.
    let (max_width, max_kbps, capped) = match (choice.quality.cap(), &p.video) {
        (Some((w, kbps)), Some(v)) => (w, kbps, v.width > w || p.bit_rate > u64::from(kbps) * 1000),
        _ => (MAX_WIDTH, 15_000, false),
    };
    let container_ok = matches!(ext.as_str(), "mp4" | "m4v" | "mov" | "webm");
    let video = match &p.video {
        None => Video::None,
        Some(_) if video_copy && burn.is_none() && !capped => Video::Copy,
        Some(_) => Video::Convert,
    };
    let direct = container_ok && video_ok && audio_ok && first_audio && burn.is_none() && text_sub.is_none() && !capped;
    let audio_mode = match audio {
        None => Audio::None,
        // (MP3 plays in a file, but not in HLS's fMP4 segments on every browser: Android TVs' web
        // view turns it down, bufferAddCodecError.)
        Some(a) if audio_ok && (direct || a.codec != "mp3") => Audio::Copy,
        Some(_) => Audio::Convert,
    };
    let summary = if direct {
        "Playing the file as it is".to_string()
    } else {
        let mut parts = vec![];
        if let (Video::Convert, Some(v)) = (video, &p.video) {
            let mut from = codec_name(&v.codec);
            if ten_bit(v) {
                from.push_str(" 10-bit");
            }
            if v.hdr {
                from.push_str(" HDR");
            }
            let to = if capped {
                format!("{}p H.264 at {} Mbit/s", resolution(max_width), f64::from(max_kbps) / 1000.0)
            } else if v.width > MAX_WIDTH {
                "1080p H.264".to_string()
            } else {
                "H.264".to_string()
            };
            parts.push(format!("video {from} → {to}"));
        }
        if let (Audio::Convert, Some(a)) = (audio_mode, audio) {
            parts.push(format!("sound {} {} → AAC stereo", codec_name(&a.codec), channels(a.channels)));
        }
        let mut s =
            if parts.is_empty() { format!("Repackaging the {} file for your browser", ext.to_uppercase()) } else { format!("Converting {}", parts.join(", ")) };
        if burn.is_some() {
            s.push_str(", with the subtitles drawn in");
        }
        s
    };
    Plan {
        direct,
        video,
        audio: audio_mode,
        audio_index: audio.map(|a| a.index),
        burn,
        text_sub,
        max_width,
        max_kbps,
        preset: "veryfast".into(),
        crf: 21,
        summary,
    }
}

/// "1080", "720", "480" for a width.
fn resolution(width: u32) -> u32 {
    match width {
        w if w >= 1920 => 1080,
        w if w >= 1280 => 720,
        _ => 480,
    }
}

/// ffmpeg's arguments for an HLS session into `dir`, from `start` seconds; video that's
/// converted is converted on `accel` when there is one.
pub fn ffmpeg_args(input: &Path, probe: &Probe, plan: &Plan, start: f64, dir: &Path, accel: Option<&Accel>) -> Vec<String> {
    let s = |x: &str| x.to_string();
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-nostdin", "-y"].map(s).to_vec();
    let accel = accel.filter(|_| plan.video == Video::Convert);
    if plan.video == Video::Copy {
        a.extend(["-fflags", "+genpts"].map(s));
    }
    if let Some(acc) = accel {
        a.extend(hwaccel::input_args(acc));
    }
    if start > 0.0 {
        a.extend([s("-ss"), format!("{start:.3}")]);
    }
    a.extend([s("-i"), input.display().to_string()]);
    match (plan.video, &probe.video) {
        (Video::Copy, Some(v)) => {
            a.extend([s("-map"), format!("0:{}", v.index), s("-c:v"), s("copy")]);
            if v.codec == "hevc" {
                a.extend(["-tag:v", "hvc1"].map(s));
            }
        }
        (Video::Convert, Some(v)) => {
            let w = even(v.width.min(plan.max_width));
            let tail = accel.map_or("format=yuv420p", hwaccel::filter_tail);
            // Smaller, and HDR → SDR (to linear light, tone-map, back to BT.709).
            let size = if v.hdr {
                format!("zscale=w={w}:h=-2:t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,tonemap=tonemap=hable:desat=0,zscale=t=bt709:m=bt709:r=tv")
            } else if v.width > w {
                format!("scale={w}:-2:flags=bicubic")
            } else {
                String::new()
            };
            match plan.burn {
                // Picture subtitles are drawn on a 16:9 canvas (like a disc player's screen): the
                // video goes on it letterboxed, the subtitles over it.
                Some(sub) => {
                    let h = even(w * 9 / 16);
                    let fit = format!("scale={w}:{h}:force_original_aspect_ratio=decrease");
                    let video = if size.is_empty() { fit } else { format!("{size},{fit}") };
                    a.extend([
                        s("-filter_complex"),
                        format!(
                            "[0:{}]{video},pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,setsar=1[v];[0:{sub}]scale={w}:{h}[s];[v][s]overlay=eof_action=pass,{tail}[out]",
                            v.index
                        ),
                        s("-map"),
                        s("[out]"),
                    ]);
                }
                None => {
                    let vf = if size.is_empty() { tail.to_string() } else { format!("{size},{tail}") };
                    a.extend([s("-map"), format!("0:{}", v.index), s("-vf"), vf]);
                }
            }
            match accel {
                Some(acc) => a.extend(hwaccel::encoder_args(acc, plan.max_kbps)),
                None => a.extend([
                    s("-c:v"),
                    s("libx264"),
                    s("-preset"),
                    plan.preset.clone(),
                    s("-crf"),
                    plan.crf.to_string(),
                    s("-maxrate"),
                    format!("{}k", plan.max_kbps),
                    s("-bufsize"),
                    format!("{}k", plan.max_kbps * 2),
                    s("-profile:v"),
                    s("high"),
                ]),
            }
            // A keyframe at every segment boundary.
            a.extend([s("-force_key_frames"), format!("expr:gte(t,n_forced*{SEGMENT})")]);
        }
        _ => a.push(s("-vn")),
    }
    if let Some(i) = plan.audio_index {
        a.extend([s("-map"), format!("0:{i}")]);
    }
    match plan.audio {
        Audio::Copy => a.extend(["-c:a", "copy"].map(s)),
        Audio::Convert => a.extend(["-c:a", "aac", "-ac", "2", "-b:a", "192k"].map(s)),
        Audio::None => a.push(s("-an")),
    }
    a.extend(["-sn", "-dn", "-map_metadata", "-1", "-map_chapters", "-1"].map(s));
    a.extend([
        s("-f"),
        s("hls"),
        s("-hls_time"),
        SEGMENT.to_string(),
        s("-hls_list_size"),
        s("0"),
        s("-hls_playlist_type"),
        s("event"),
        s("-hls_segment_type"),
        s("fmp4"),
        s("-hls_fmp4_init_filename"),
        s("init.mp4"),
        s("-hls_flags"),
        s("independent_segments+temp_file"),
        s("-start_number"),
        s("0"),
        s("-hls_segment_filename"),
        dir.join("seg%05d.m4s").display().to_string(),
        dir.join("index.m3u8").display().to_string(),
    ]);
    // Text subtitles: a second output, written as ffmpeg reads along.
    if let Some(i) = plan.text_sub {
        a.extend([
            s("-map"),
            format!("0:{i}"),
            s("-c:s"),
            s("webvtt"),
            s("-flush_packets"),
            s("1"),
            s("-f"),
            s("webvtt"),
            dir.join("subs.vtt").display().to_string(),
        ]);
    }
    a
}

fn even(n: u32) -> u32 {
    n & !1
}

// ------------------------------------------------------------------ sessions

pub struct Session {
    pub id: String,
    pub user_id: i64,
    /// What's playing ("movie:12"), so a new session for it replaces the old.
    pub item: String,
    pub dir: PathBuf,
    child: tokio::sync::Mutex<Child>,
    /// ffmpeg's process id (0: none).
    pid: AtomicU32,
    /// The same session on the CPU, for when the GPU fails before writing anything.
    fallback: Mutex<Option<Vec<String>>>,
    /// What's converting: "CPU" or the GPU's name.
    pub on: Mutex<&'static str>,
    last_access: Mutex<Instant>,
    /// The highest segment asked for.
    wanted: AtomicI64,
    paused: AtomicBool,
    /// It converts video (the heavy kind: counted against the limit).
    pub converts_video: bool,
}

impl Session {
    fn touch(&self) {
        *self.last_access.lock().unwrap() = Instant::now();
    }

    fn signal(&self, stop: bool) {
        let pid = self.pid.load(Ordering::Relaxed);
        if pid != 0 {
            // SAFETY: kill(2) with our own child's pid.
            unsafe {
                libc::kill(pid as i32, if stop { libc::SIGSTOP } else { libc::SIGCONT });
            }
            self.paused.store(stop, Ordering::Relaxed);
        }
    }

    /// The number of segments written so far.
    fn ready(&self) -> i64 {
        std::fs::read_dir(&self.dir).map(|d| d.flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".m4s")).count() as i64).unwrap_or(0)
    }

    /// ffmpeg's exit, if it has exited.
    async fn exited(&self) -> Option<std::process::ExitStatus> {
        self.child.lock().await.try_wait().ok().flatten()
    }

    /// The last lines ffmpeg wrote to its log.
    fn log_tail(&self) -> String {
        let log = std::fs::read_to_string(self.dir.join("ffmpeg.log")).unwrap_or_default();
        log.lines().rev().take(3).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join(" / ")
    }

    /// The GPU failed before writing a segment: the same conversion on the CPU. False when
    /// there's nothing to fall back to.
    async fn fall_back(&self) -> bool {
        let Some(args) = self.fallback.lock().unwrap().take() else { return false };
        tracing::warn!("transcode {}: the GPU failed ({}); converting on the CPU", self.id, self.log_tail());
        let log = std::fs::OpenOptions::new().append(true).create(true).open(self.dir.join("ffmpeg.log"));
        let Ok(log) = log else { return false };
        match spawn_ffmpeg(&args, log) {
            Ok(child) => {
                self.pid.store(child.id().unwrap_or(0), Ordering::Relaxed);
                *self.child.lock().await = child;
                *self.on.lock().unwrap() = "CPU";
                true
            }
            Err(e) => {
                tracing::warn!("transcode {}: {e:#}", self.id);
                false
            }
        }
    }

    async fn stop(&self) {
        self.signal(false);
        let _ = self.child.lock().await.kill().await;
        let _ = tokio::fs::remove_dir_all(&self.dir).await;
    }
}

pub struct Sessions {
    root: PathBuf,
    map: Mutex<HashMap<String, Arc<Session>>>,
    /// ffmpeg pauses this many segments ahead of the viewer (resumes at half).
    ahead: AtomicI64,
}

impl Sessions {
    pub fn new(root: PathBuf) -> Self {
        // Left from before a restart.
        let _ = std::fs::remove_dir_all(&root);
        Sessions { root, map: Mutex::new(HashMap::new()), ahead: AtomicI64::new(AHEAD_PAUSE) }
    }

    /// How far ahead of the viewer ffmpeg may get, in minutes.
    pub fn set_ahead_minutes(&self, minutes: u32) {
        self.ahead.store((i64::from(minutes.max(1)) * 60 / i64::from(SEGMENT)).max(2), Ordering::Relaxed);
    }

    /// Video conversions running now, leaving out `except` (a person's item being replaced).
    pub fn converting(&self, except: Option<(i64, &str)>) -> usize {
        self.map.lock().unwrap().values().filter(|s| s.converts_video && except.is_none_or(|(u, i)| !(s.user_id == u && s.item == i))).count()
    }

    pub fn get(&self, id: &str) -> Option<Arc<Session>> {
        self.map.lock().unwrap().get(id).cloned()
    }

    /// Starts converting `input` from `start` (video on `accel` when there is one); any
    /// session of this person for the same item (an earlier seek) is stopped.
    pub async fn start(
        &self,
        user_id: i64,
        item: String,
        input: &Path,
        probe: &Probe,
        plan: &Plan,
        start: f64,
        accel: Option<&Accel>,
    ) -> anyhow::Result<Arc<Session>> {
        let old: Vec<Arc<Session>> = {
            let mut map = self.map.lock().unwrap();
            let ids: Vec<String> = map.values().filter(|s| s.user_id == user_id && s.item == item).map(|s| s.id.clone()).collect();
            ids.iter().filter_map(|id| map.remove(id)).collect()
        };
        for s in old {
            s.stop().await;
        }
        let id = random_id();
        let dir = self.root.join(&id);
        tokio::fs::create_dir_all(&dir).await.with_context(|| format!("create {}", dir.display()))?;
        let log = std::fs::File::create(dir.join("ffmpeg.log"))?;
        let gpu = accel.filter(|_| plan.video == Video::Convert);
        let args = ffmpeg_args(input, probe, plan, start, &dir, gpu);
        let on = gpu.map_or("CPU", |a| a.kind.label());
        tracing::info!("transcode {id}: {} from {start:.0} s ({}, on the {on})", input.display(), plan.summary);
        let child = spawn_ffmpeg(&args, log)?;
        let s = Arc::new(Session {
            pid: AtomicU32::new(child.id().unwrap_or(0)),
            fallback: Mutex::new(gpu.map(|_| ffmpeg_args(input, probe, plan, start, &dir, None))),
            on: Mutex::new(on),
            child: tokio::sync::Mutex::new(child),
            id: id.clone(),
            user_id,
            item,
            dir,
            last_access: Mutex::new(Instant::now()),
            wanted: AtomicI64::new(0),
            paused: AtomicBool::new(false),
            converts_video: plan.video == Video::Convert,
        });
        self.map.lock().unwrap().insert(id, s.clone());
        Ok(s)
    }

    pub async fn stop(&self, id: &str) {
        let s = self.map.lock().unwrap().remove(id);
        if let Some(s) = s {
            s.stop().await;
        }
    }

    /// Every few seconds: pause ffmpeg when it's well ahead, resume it when the viewer catches
    /// up, and stop sessions nobody is watching.
    pub fn supervise(self: &Arc<Self>) {
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(2)).await;
                let all: Vec<Arc<Session>> = me.map.lock().unwrap().values().cloned().collect();
                for s in all {
                    let idle = s.last_access.lock().unwrap().elapsed() > IDLE;
                    if idle {
                        tracing::info!("transcode {}: stopped (nobody watching)", s.id);
                        me.stop(&s.id).await;
                        continue;
                    }
                    let ahead = s.ready() - s.wanted.load(Ordering::Relaxed);
                    let paused = s.paused.load(Ordering::Relaxed);
                    let limit = me.ahead.load(Ordering::Relaxed);
                    if !paused && ahead > limit {
                        s.signal(true);
                    } else if paused && ahead < limit / 2 {
                        s.signal(false);
                    }
                }
            }
        });
    }
}

fn spawn_ffmpeg(args: &[String], log: std::fs::File) -> anyhow::Result<Child> {
    tokio::process::Command::new("ffmpeg")
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(log)
        .kill_on_drop(true)
        .spawn()
        .context("can't run ffmpeg (is it installed?)")
}

fn random_id() -> String {
    use rand::RngCore;
    let mut b = [0u8; 12];
    rand::rngs::OsRng.fill_bytes(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// A file of a session: the playlist, the init segment or a media segment. Waits (up to a
/// minute) for it to be written. None: the name isn't one of a session's files.
pub enum Wait {
    Ready(PathBuf),
    /// ffmpeg stopped without writing it; its last words.
    Failed(String),
    TimedOut,
}

pub fn segment_number(name: &str) -> Option<i64> {
    name.strip_prefix("seg")?.strip_suffix(".m4s")?.parse().ok()
}

pub fn valid_name(name: &str) -> bool {
    name == "index.m3u8" || name == "init.mp4" || name == "subs.vtt" || segment_number(name).is_some()
}

pub async fn wait_for(s: &Session, name: &str) -> Wait {
    s.touch();
    if let Some(n) = segment_number(name) {
        s.wanted.fetch_max(n, Ordering::Relaxed);
        if s.paused.load(Ordering::Relaxed) && s.ready() - n < AHEAD_RESUME {
            s.signal(false);
        }
    }
    let path = s.dir.join(name);
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if path.exists() {
            return Wait::Ready(path);
        }
        if let Some(status) = s.exited().await {
            // Finished: one more look (it may have just been renamed into place).
            if path.exists() {
                return Wait::Ready(path);
            }
            if !status.success() && s.ready() == 0 && s.fall_back().await {
                continue;
            }
            return Wait::Failed(if status.success() { "past the end".into() } else { s.log_tail() });
        }
        if Instant::now() > deadline {
            return Wait::TimedOut;
        }
        s.touch();
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}

/// ffmpeg's playlist, told to start at the beginning (it's an "event" playlist that grows as
/// segments are written, which players would otherwise join at the end).
pub fn playlist(text: &str) -> String {
    text.replacen("#EXTM3U\n", "#EXTM3U\n#EXT-X-START:TIME-OFFSET=0,PRECISE=YES\n", 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bourne() -> Probe {
        parse_probe(br#"{"format":{"format_name":"matroska,webm","duration":"7107.142"},"streams":[
            {"index":0,"codec_type":"video","codec_name":"hevc","pix_fmt":"yuv420p10le","width":3840,"height":2160,"color_transfer":"smpte2084","disposition":{"default":1}},
            {"index":1,"codec_type":"audio","codec_name":"ac3","channels":6,"tags":{"language":"eng"},"disposition":{"default":1}},
            {"index":2,"codec_type":"subtitle","codec_name":"hdmv_pgs_subtitle"},
            {"index":17,"codec_type":"video","codec_name":"mjpeg","disposition":{"attached_pic":1}}]}"#)
        .unwrap()
    }

    fn chrome() -> Caps {
        Caps { h264: true, vp9: true, flac: true, opus: true, ..Default::default() }
    }

    #[test]
    fn reads_chapters() {
        let p = parse_probe(
            br#"{"format":{"format_name":"matroska","duration":"100"},"streams":[],"chapters":[
            {"start_time":"0.000","end_time":"40.5","tags":{"title":"Opening"}},{"start_time":"40.5","end_time":"100","tags":{}}]}"#,
        )
        .unwrap();
        assert_eq!(p.chapters.len(), 2);
        assert_eq!((p.chapters[0].title.as_str(), p.chapters[1].start), ("Opening", 40.5));
        assert_eq!(p.chapters[1].title, "Chapter 2");
    }

    #[test]
    fn reads_ffprobe() {
        let p = bourne();
        assert_eq!(p.duration, 7107.142);
        let v = p.video.as_ref().unwrap();
        assert_eq!((v.index, v.codec.as_str(), v.hdr, v.width), (0, "hevc", true, 3840), "cover art isn't the video");
        assert_eq!(p.audio.len(), 1);
    }

    #[test]
    fn hevc_hdr_in_chrome_is_converted() {
        let p = bourne();
        let plan = plan(&p, Path::new("/m/Bourne.mkv"), &chrome(), &Choice::default());
        assert!(!plan.direct);
        assert_eq!((plan.video, plan.audio), (Video::Convert, Audio::Convert));
        assert_eq!(plan.summary, "Converting video HEVC 10-bit HDR → 1080p H.264, sound AC-3 5.1 → AAC stereo");
        let args = ffmpeg_args(Path::new("/m/Bourne.mkv"), &p, &plan, 60.0, Path::new("/t/s"), None);
        let s = args.join(" ");
        assert!(s.contains("-ss 60.000 -i /m/Bourne.mkv -map 0:0 -vf") && s.contains("-map 0:1 -c:a aac"));
        assert!(s.contains("tonemap=tonemap=hable") && s.contains("zscale=w=1920"));
        assert!(s.contains("-c:a aac -ac 2"));
        assert!(s.ends_with("/t/s/seg%05d.m4s /t/s/index.m3u8"));
    }

    #[test]
    fn hevc_on_a_mac_is_only_repackaged() {
        let p = bourne();
        let safari = Caps { h264: true, hevc: true, ac3: true, eac3: true, ..Default::default() };
        let plan = plan(&p, Path::new("/m/Bourne.mkv"), &safari, &Choice::default());
        assert_eq!((plan.direct, plan.video, plan.audio), (false, Video::Copy, Audio::Copy));
        assert_eq!(plan.summary, "Repackaging the MKV file for your browser");
        let s = ffmpeg_args(Path::new("/m/Bourne.mkv"), &p, &plan, 0.0, Path::new("/t/s"), None).join(" ");
        assert!(s.contains("-c:v copy -tag:v hvc1 -map 0:1 -c:a copy") && !s.contains("-ss"));
    }

    #[test]
    fn plain_mp4_plays_as_it_is() {
        let p = parse_probe(
            br#"{"format":{"format_name":"mov,mp4","duration":"60"},"streams":[
            {"index":0,"codec_type":"video","codec_name":"h264","pix_fmt":"yuv420p","width":1920,"height":1080},
            {"index":1,"codec_type":"audio","codec_name":"aac","channels":2}]}"#,
        )
        .unwrap();
        assert!(plan(&p, Path::new("/m/x.mp4"), &chrome(), &Choice::default()).direct);
        // The same streams in MKV: repackaged, nothing converted.
        let mkv = plan(&p, Path::new("/m/x.mkv"), &chrome(), &Choice::default());
        assert_eq!((mkv.direct, mkv.video, mkv.audio), (false, Video::Copy, Audio::Copy));
    }

    #[test]
    fn mp3_plays_in_a_file_but_is_converted_in_a_stream() {
        let probe = |video: &str| {
            parse_probe(
                format!(
                    r#"{{"format":{{"format_name":"avi","duration":"60"}},"streams":[
                    {{"index":0,"codec_type":"video","codec_name":"{video}","pix_fmt":"yuv420p","width":856,"height":480}},
                    {{"index":1,"codec_type":"audio","codec_name":"mp3","channels":2}}]}}"#
                )
                .as_bytes(),
            )
            .unwrap()
        };
        // An MP4 with H.264 and MP3: the file as it is.
        assert!(plan(&probe("h264"), Path::new("/m/x.mp4"), &chrome(), &Choice::default()).direct);
        // Xvid and MP3 (Android TVs turn down MP3 in HLS's segments): both converted.
        let xvid = plan(&probe("mpeg4"), Path::new("/m/x.avi"), &chrome(), &Choice::default());
        assert_eq!((xvid.direct, xvid.video, xvid.audio), (false, Video::Convert, Audio::Convert));
        assert_eq!(xvid.summary, "Converting video MPEG-4 → H.264, sound MP3 stereo → AAC stereo");
    }

    #[test]
    fn ten_bit_h264_and_dts_are_converted() {
        let p = parse_probe(
            br#"{"format":{"format_name":"matroska","duration":"60"},"streams":[
            {"index":0,"codec_type":"video","codec_name":"h264","pix_fmt":"yuv420p10le","width":1280,"height":720},
            {"index":1,"codec_type":"audio","codec_name":"aac","channels":2},
            {"index":2,"codec_type":"audio","codec_name":"dts","channels":6,"disposition":{"default":1}}]}"#,
        )
        .unwrap();
        let plan = plan(&p, Path::new("/m/x.mkv"), &chrome(), &Choice::default());
        assert_eq!((plan.video, plan.audio, plan.audio_index), (Video::Convert, Audio::Convert, Some(2)), "the default sound, not the first");
        assert_eq!(plan.summary, "Converting video H.264 10-bit → H.264, sound DTS 5.1 → AAC stereo");
        let s = ffmpeg_args(Path::new("/m/x.mkv"), &p, &plan, 0.0, Path::new("/t"), None).join(" ");
        assert!(s.contains("-vf format=yuv420p"), "no scaling below 1080p");
    }

    #[test]
    fn on_a_gpu() {
        let p = bourne();
        let plan = plan(&p, Path::new("/m/Bourne.mkv"), &chrome(), &Choice::default());
        let nv = Accel { kind: hwaccel::Kind::Nvenc, device: None };
        let s = ffmpeg_args(Path::new("/m/Bourne.mkv"), &p, &plan, 0.0, Path::new("/t"), Some(&nv)).join(" ");
        assert!(s.contains("-hwaccel cuda -i /m/Bourne.mkv"), "decoded on the GPU");
        assert!(s.contains("tonemap=hable:desat=0,zscale=t=bt709:m=bt709:r=tv,format=yuv420p -c:v h264_nvenc"), "tone-mapped on the CPU, encoded on the GPU");
        assert!(s.contains("-forced-idr 1") && s.contains("-force_key_frames"));
        let va = Accel { kind: hwaccel::Kind::Vaapi, device: Some("/dev/dri/renderD128".into()) };
        let s = ffmpeg_args(Path::new("/m/Bourne.mkv"), &p, &plan, 0.0, Path::new("/t"), Some(&va)).join(" ");
        assert!(s.starts_with(
            "-hide_banner -loglevel error -nostdin -y -init_hw_device vaapi=va:/dev/dri/renderD128 -filter_hw_device va -hwaccel vaapi -hwaccel_device va -i"
        ));
        assert!(s.contains(",format=nv12,hwupload -c:v h264_vaapi"));
        // Repackaging never touches the GPU.
        let safari = Caps { h264: true, hevc: true, ac3: true, ..Default::default() };
        let copy = super::plan(&p, Path::new("/m/Bourne.mkv"), &safari, &Choice::default());
        assert!(!ffmpeg_args(Path::new("/m/Bourne.mkv"), &p, &copy, 0.0, Path::new("/t"), Some(&nv)).join(" ").contains("hwaccel"));
    }

    fn two_tracks() -> Probe {
        parse_probe(
            br#"{"format":{"format_name":"mov,mp4","duration":"60","bit_rate":"30000000"},"streams":[
            {"index":0,"codec_type":"video","codec_name":"h264","pix_fmt":"yuv420p","width":1920,"height":800},
            {"index":1,"codec_type":"audio","codec_name":"aac","channels":2,"tags":{"language":"eng"},"disposition":{"default":1}},
            {"index":2,"codec_type":"audio","codec_name":"aac","channels":2,"tags":{"language":"fre"}},
            {"index":3,"codec_type":"subtitle","codec_name":"subrip","tags":{"language":"eng"}},
            {"index":4,"codec_type":"subtitle","codec_name":"hdmv_pgs_subtitle","tags":{"language":"eng","title":"Forced"}}]}"#,
        )
        .unwrap()
    }

    #[test]
    fn reads_subtitle_tracks() {
        let p = two_tracks();
        assert_eq!(p.bit_rate, 30_000_000);
        assert_eq!(p.subtitles.len(), 2);
        assert!(p.subtitles[0].text && !p.subtitles[0].forced);
        assert!(!p.subtitles[1].text && p.subtitles[1].forced, "forced from its title");
    }

    #[test]
    fn another_sound_track_is_repackaged() {
        let p = two_tracks();
        let path = Path::new("/m/x.mp4");
        assert!(plan(&p, path, &chrome(), &Choice::default()).direct);
        let fr = plan(&p, path, &chrome(), &Choice { audio: Some(2), ..Default::default() });
        assert_eq!((fr.direct, fr.video, fr.audio, fr.audio_index), (false, Video::Copy, Audio::Copy, Some(2)));
        assert!(ffmpeg_args(path, &p, &fr, 0.0, Path::new("/t"), None).join(" ").contains("-map 0:2 -c:a copy"));
    }

    #[test]
    fn text_subtitles_go_beside_the_segments() {
        let p = two_tracks();
        let path = Path::new("/m/x.mp4");
        let pl = plan(&p, path, &chrome(), &Choice { subtitle: Some(3), ..Default::default() });
        assert_eq!((pl.direct, pl.video, pl.text_sub, pl.burn), (false, Video::Copy, Some(3), None), "no converting for text");
        let s = ffmpeg_args(path, &p, &pl, 30.0, Path::new("/t"), None).join(" ");
        assert!(s.ends_with("/t/index.m3u8 -map 0:3 -c:s webvtt -flush_packets 1 -f webvtt /t/subs.vtt"));
    }

    #[test]
    fn picture_subtitles_are_drawn_in() {
        let p = two_tracks();
        let path = Path::new("/m/x.mp4");
        let pl = plan(&p, path, &chrome(), &Choice { subtitle: Some(4), ..Default::default() });
        assert_eq!((pl.video, pl.burn), (Video::Convert, Some(4)));
        assert!(pl.summary.ends_with("with the subtitles drawn in"));
        let s = ffmpeg_args(path, &p, &pl, 0.0, Path::new("/t"), None).join(" ");
        assert!(s.contains("-filter_complex [0:0]scale=1920:1080:force_original_aspect_ratio=decrease,pad=1920:1080:(ow-iw)/2:(oh-ih)/2,setsar=1[v];[0:4]scale=1920:1080[s];[v][s]overlay=eof_action=pass,format=yuv420p[out] -map [out]"));
        assert!(!s.contains(" -vf "));
    }

    #[test]
    fn lower_quality_converts_down() {
        let p = two_tracks();
        let path = Path::new("/m/x.mp4");
        let pl = plan(&p, path, &chrome(), &Choice { quality: Quality::P720, ..Default::default() });
        assert_eq!((pl.direct, pl.video, pl.max_width, pl.max_kbps), (false, Video::Convert, 1280, 4000));
        assert!(pl.summary.contains("720p H.264 at 4 Mbit/s"));
        let s = ffmpeg_args(path, &p, &pl, 0.0, Path::new("/t"), None).join(" ");
        assert!(s.contains("-vf scale=1280:-2:flags=bicubic,format=yuv420p") && s.contains("-maxrate 4000k -bufsize 8000k"));
        // Already under the cap: left alone.
        let under = plan(&p, path, &chrome(), &Choice { quality: Quality::P1080High, ..Default::default() });
        assert!(!under.direct && under.video == Video::Convert, "30 Mbit/s is over 20");
        let small = parse_probe(br#"{"format":{"format_name":"mp4","duration":"60","bit_rate":"3000000"},"streams":[{"index":0,"codec_type":"video","codec_name":"h264","pix_fmt":"yuv420p","width":1280,"height":720}]}"#).unwrap();
        assert!(plan(&small, path, &chrome(), &Choice { quality: Quality::P720, ..Default::default() }).direct);
    }

    #[test]
    fn names_and_playlists() {
        assert_eq!(segment_number("seg00012.m4s"), Some(12));
        assert!(valid_name("index.m3u8") && valid_name("init.mp4") && valid_name("seg00000.m4s") && valid_name("subs.vtt"));
        assert!(!valid_name("../x") && !valid_name("ffmpeg.log") && !valid_name("seg.m4s"));
        assert!(playlist("#EXTM3U\n#EXT-X-VERSION:7\n").starts_with("#EXTM3U\n#EXT-X-START:TIME-OFFSET=0"));
    }
}
