//! Playing files the browser can't: ffprobe says what's in a file, the browser says what it can
//! decode, and the file is then played as it is, repackaged (video and sound copied into HLS), or
//! converted (sound to AAC, video to 1080p H.264, tone-mapped when it's HDR).
//!
//! Converted and repackaged files are played as HLS: ffmpeg writes 6-second fMP4 segments into a
//! session folder and the browser fetches them as it plays. A seek past what's been written
//! starts a new session there. ffmpeg is paused when it gets well ahead of the viewer, and a
//! session nobody has asked anything of for a minute is stopped and its folder removed.

use anyhow::{bail, Context};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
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
}

#[derive(Deserialize)]
struct FfFormat {
    format_name: String,
    duration: Option<String>,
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
    Ok(Probe {
        duration: out.format.duration.and_then(|d| d.parse().ok()).unwrap_or(0.0),
        container: out.format.format_name,
        video,
        audio,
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
        .args(["-v", "error", "-print_format", "json", "-show_format", "-show_streams"])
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
    /// Said to the viewer: what's being done and why.
    pub summary: String,
}

fn codec_name(c: &str) -> String {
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

pub fn plan(p: &Probe, path: &Path, caps: &Caps) -> Plan {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let audio = pick_audio(p);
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
    let container_ok = matches!(ext.as_str(), "mp4" | "m4v" | "mov" | "webm");
    let video = match &p.video {
        None => Video::None,
        Some(_) if video_copy => Video::Copy,
        Some(_) => Video::Convert,
    };
    let audio_mode = match audio {
        None => Audio::None,
        Some(_) if audio_ok => Audio::Copy,
        Some(_) => Audio::Convert,
    };
    let direct = container_ok && video_ok && audio_ok;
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
            let to = if v.width > MAX_WIDTH { "1080p H.264" } else { "H.264" };
            parts.push(format!("video {from} → {to}"));
        }
        if let (Audio::Convert, Some(a)) = (audio_mode, audio) {
            parts.push(format!("sound {} {} → AAC stereo", codec_name(&a.codec), channels(a.channels)));
        }
        if parts.is_empty() { format!("Repackaging the {} file for your browser", ext.to_uppercase()) } else { format!("Converting {}", parts.join(", ")) }
    };
    Plan { direct, video, audio: audio_mode, audio_index: audio.map(|a| a.index), summary }
}

/// ffmpeg's arguments for an HLS session into `dir`, from `start` seconds.
pub fn ffmpeg_args(input: &Path, probe: &Probe, plan: &Plan, start: f64, dir: &Path) -> Vec<String> {
    let mut a: Vec<String> = vec!["-hide_banner".into(), "-loglevel".into(), "error".into(), "-nostdin".into(), "-y".into()];
    if plan.video == Video::Copy {
        a.extend(["-fflags".into(), "+genpts".into()]);
    }
    if start > 0.0 {
        a.extend(["-ss".into(), format!("{start:.3}")]);
    }
    a.extend(["-i".into(), input.display().to_string()]);
    if let Some(v) = &probe.video {
        a.extend(["-map".into(), format!("0:{}", v.index)]);
    }
    if let Some(i) = plan.audio_index {
        a.extend(["-map".into(), format!("0:{i}")]);
    }
    a.extend(["-sn".into(), "-dn".into(), "-map_metadata".into(), "-1".into(), "-map_chapters".into(), "-1".into()]);
    match (plan.video, &probe.video) {
        (Video::Copy, Some(v)) => {
            a.extend(["-c:v".into(), "copy".into()]);
            if v.codec == "hevc" {
                a.extend(["-tag:v".into(), "hvc1".into()]);
            }
        }
        (Video::Convert, Some(v)) => {
            let w = v.width.min(MAX_WIDTH);
            let filter = if v.hdr {
                // HDR → SDR: to linear light, tone-map, back to BT.709 (and smaller first).
                format!("zscale=w={w}:h=-2:t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,tonemap=tonemap=hable:desat=0,zscale=t=bt709:m=bt709:r=tv,format=yuv420p")
            } else if v.width > MAX_WIDTH {
                format!("scale={w}:-2:flags=bicubic,format=yuv420p")
            } else {
                "format=yuv420p".into()
            };
            a.extend([
                "-vf".into(),
                filter,
                "-c:v".into(),
                "libx264".into(),
                "-preset".into(),
                "veryfast".into(),
                "-crf".into(),
                "21".into(),
                "-maxrate".into(),
                "15M".into(),
                "-bufsize".into(),
                "30M".into(),
                "-profile:v".into(),
                "high".into(),
                // A keyframe at every segment boundary.
                "-force_key_frames".into(),
                format!("expr:gte(t,n_forced*{SEGMENT})"),
            ]);
        }
        _ => a.push("-vn".into()),
    }
    match plan.audio {
        Audio::Copy => a.extend(["-c:a".into(), "copy".into()]),
        Audio::Convert => a.extend(["-c:a".into(), "aac".into(), "-ac".into(), "2".into(), "-b:a".into(), "192k".into()]),
        Audio::None => a.push("-an".into()),
    }
    a.extend([
        "-f".into(),
        "hls".into(),
        "-hls_time".into(),
        SEGMENT.to_string(),
        "-hls_list_size".into(),
        "0".into(),
        "-hls_playlist_type".into(),
        "event".into(),
        "-hls_segment_type".into(),
        "fmp4".into(),
        "-hls_fmp4_init_filename".into(),
        "init.mp4".into(),
        "-hls_flags".into(),
        "independent_segments+temp_file".into(),
        "-start_number".into(),
        "0".into(),
        "-hls_segment_filename".into(),
        dir.join("seg%05d.m4s").display().to_string(),
        dir.join("index.m3u8").display().to_string(),
    ]);
    a
}

// ------------------------------------------------------------------ sessions

pub struct Session {
    pub id: String,
    pub user_id: i64,
    /// What's playing ("movie:12"), so a new session for it replaces the old.
    pub item: String,
    pub dir: PathBuf,
    child: tokio::sync::Mutex<Child>,
    pid: Option<u32>,
    last_access: Mutex<Instant>,
    /// The highest segment asked for.
    wanted: AtomicI64,
    paused: AtomicBool,
}

impl Session {
    fn touch(&self) {
        *self.last_access.lock().unwrap() = Instant::now();
    }

    fn signal(&self, stop: bool) {
        if let Some(pid) = self.pid {
            // SAFETY: kill(2) with our own child's pid.
            unsafe {
                libc::kill(pid as i32, if stop { libc::SIGSTOP } else { libc::SIGCONT });
            }
            self.paused.store(stop, Ordering::Relaxed);
        }
    }

    /// The number of segments written so far.
    fn ready(&self) -> i64 {
        std::fs::read_dir(&self.dir)
            .map(|d| d.flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".m4s")).count() as i64)
            .unwrap_or(0)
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

    async fn stop(&self) {
        self.signal(false);
        let _ = self.child.lock().await.kill().await;
        let _ = tokio::fs::remove_dir_all(&self.dir).await;
    }
}

pub struct Sessions {
    root: PathBuf,
    map: Mutex<HashMap<String, Arc<Session>>>,
}

impl Sessions {
    pub fn new(root: PathBuf) -> Self {
        // Left from before a restart.
        let _ = std::fs::remove_dir_all(&root);
        Sessions { root, map: Mutex::new(HashMap::new()) }
    }

    pub fn get(&self, id: &str) -> Option<Arc<Session>> {
        self.map.lock().unwrap().get(id).cloned()
    }

    /// Starts converting `input` from `start`; any session of this person for the same item
    /// (an earlier seek) is stopped.
    pub async fn start(&self, user_id: i64, item: String, input: &Path, probe: &Probe, plan: &Plan, start: f64) -> anyhow::Result<Arc<Session>> {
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
        let args = ffmpeg_args(input, probe, plan, start, &dir);
        tracing::info!("transcode {id}: {} from {start:.0} s ({})", input.display(), plan.summary);
        let child = tokio::process::Command::new("ffmpeg")
            .args(&args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(log)
            .kill_on_drop(true)
            .spawn()
            .context("can't run ffmpeg (is it installed?)")?;
        let s = Arc::new(Session {
            pid: child.id(),
            child: tokio::sync::Mutex::new(child),
            id: id.clone(),
            user_id,
            item,
            dir,
            last_access: Mutex::new(Instant::now()),
            wanted: AtomicI64::new(0),
            paused: AtomicBool::new(false),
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
                    if !paused && ahead > AHEAD_PAUSE {
                        s.signal(true);
                    } else if paused && ahead < AHEAD_RESUME {
                        s.signal(false);
                    }
                }
            }
        });
    }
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
    name == "index.m3u8" || name == "init.mp4" || segment_number(name).is_some()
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
        let plan = plan(&p, Path::new("/m/Bourne.mkv"), &chrome());
        assert!(!plan.direct);
        assert_eq!((plan.video, plan.audio), (Video::Convert, Audio::Convert));
        assert_eq!(plan.summary, "Converting video HEVC 10-bit HDR → 1080p H.264, sound AC-3 5.1 → AAC stereo");
        let args = ffmpeg_args(Path::new("/m/Bourne.mkv"), &p, &plan, 60.0, Path::new("/t/s"));
        let s = args.join(" ");
        assert!(s.contains("-ss 60.000 -i /m/Bourne.mkv -map 0:0 -map 0:1"));
        assert!(s.contains("tonemap=tonemap=hable") && s.contains("zscale=w=1920"));
        assert!(s.contains("-c:a aac -ac 2"));
        assert!(s.ends_with("/t/s/seg%05d.m4s /t/s/index.m3u8"));
    }

    #[test]
    fn hevc_on_a_mac_is_only_repackaged() {
        let p = bourne();
        let safari = Caps { h264: true, hevc: true, ac3: true, eac3: true, ..Default::default() };
        let plan = plan(&p, Path::new("/m/Bourne.mkv"), &safari);
        assert_eq!((plan.direct, plan.video, plan.audio), (false, Video::Copy, Audio::Copy));
        assert_eq!(plan.summary, "Repackaging the MKV file for your browser");
        let s = ffmpeg_args(Path::new("/m/Bourne.mkv"), &p, &plan, 0.0, Path::new("/t/s")).join(" ");
        assert!(s.contains("-c:v copy -tag:v hvc1 -c:a copy") && !s.contains("-ss"));
    }

    #[test]
    fn plain_mp4_plays_as_it_is() {
        let p = parse_probe(br#"{"format":{"format_name":"mov,mp4","duration":"60"},"streams":[
            {"index":0,"codec_type":"video","codec_name":"h264","pix_fmt":"yuv420p","width":1920,"height":1080},
            {"index":1,"codec_type":"audio","codec_name":"aac","channels":2}]}"#)
        .unwrap();
        assert!(plan(&p, Path::new("/m/x.mp4"), &chrome()).direct);
        // The same streams in MKV: repackaged, nothing converted.
        let mkv = plan(&p, Path::new("/m/x.mkv"), &chrome());
        assert_eq!((mkv.direct, mkv.video, mkv.audio), (false, Video::Copy, Audio::Copy));
    }

    #[test]
    fn ten_bit_h264_and_dts_are_converted() {
        let p = parse_probe(br#"{"format":{"format_name":"matroska","duration":"60"},"streams":[
            {"index":0,"codec_type":"video","codec_name":"h264","pix_fmt":"yuv420p10le","width":1280,"height":720},
            {"index":1,"codec_type":"audio","codec_name":"aac","channels":2},
            {"index":2,"codec_type":"audio","codec_name":"dts","channels":6,"disposition":{"default":1}}]}"#)
        .unwrap();
        let plan = plan(&p, Path::new("/m/x.mkv"), &chrome());
        assert_eq!((plan.video, plan.audio, plan.audio_index), (Video::Convert, Audio::Convert, Some(2)), "the default sound, not the first");
        assert_eq!(plan.summary, "Converting video H.264 10-bit → H.264, sound DTS 5.1 → AAC stereo");
        let s = ffmpeg_args(Path::new("/m/x.mkv"), &p, &plan, 0.0, Path::new("/t")).join(" ");
        assert!(s.contains("-vf format=yuv420p"), "no scaling below 1080p");
    }

    #[test]
    fn names_and_playlists() {
        assert_eq!(segment_number("seg00012.m4s"), Some(12));
        assert!(valid_name("index.m3u8") && valid_name("init.mp4") && valid_name("seg00000.m4s"));
        assert!(!valid_name("../x") && !valid_name("ffmpeg.log") && !valid_name("seg.m4s"));
        assert!(playlist("#EXTM3U\n#EXT-X-VERSION:7\n").starts_with("#EXTM3U\n#EXT-X-START:TIME-OFFSET=0"));
    }
}
