// apps/playfish-server/src/live_stream.rs
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Live TV's streams as Playfish serves them: one steady format, whatever the channel sends.

//! A channel's stream is stitched from clips made differently (the programme, each ad, the
//! channel's own bumpers): other picture sizes, other sound, each clip's clock starting again near
//! nought, each clip's streams under other numbers. Players have to follow every change, and a TV's
//! often can't: the picture stops, the sound goes, the two drift apart after an ad.
//!
//! So Playfish plays the channel itself and serves one stream that never changes: it fetches the
//! channel's pieces and unlocks them (as a recording does); puts every clip under the same stream
//! numbers, on one clock that runs on from clip to clip (by the lengths the playlist gives); and
//! has ffmpeg make that into 1280×720 at 30 frames a second, H.264, with stereo AAC at 48 kHz, as
//! HLS in a folder of its own. One stream for each channel being watched, however many watch it;
//! stopped a little after the last one stops asking.

use crate::api::CurrentUser;
use crate::error::{AppError, AppResult};
use crate::state::AppState;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::AsyncWriteExt;

/// A stream no one has asked for in this long is stopped.
const IDLE: Duration = Duration::from_secs(45);
/// Streams at once (each is a conversion).
const MOST: usize = 6;
/// A stream not asked for in this long (milliseconds) isn't being watched: it can make room.
const UNWATCHED: i64 = 8_000;
/// How long a first viewer waits for the stream's first pieces.
const READY_WITHIN: Duration = Duration::from_secs(25);

pub fn routes() -> Router<AppState> {
    Router::new().route("/livetv/s/{sid}/{file}", get(file))
}

/// The streams being made, by channel.
#[derive(Default)]
pub struct Streams {
    by_channel: Mutex<HashMap<String, Arc<Stream>>>,
}

pub struct Stream {
    pub sid: String,
    channel: String,
    dir: PathBuf,
    /// When it was last asked for (Unix milliseconds).
    last: AtomicI64,
    stop: tokio::sync::Notify,
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

impl Stream {
    fn touch(&self) {
        self.last.store(now_ms(), Ordering::Relaxed);
    }
    /// How long since it was last asked for (milliseconds).
    fn unasked_for(&self) -> i64 {
        now_ms() - self.last.load(Ordering::Relaxed)
    }
    fn idle(&self) -> bool {
        self.unasked_for() > IDLE.as_millis() as i64
    }
}

/// The playlist of a channel's stream as Playfish makes it, the stream started if it isn't yet
/// (waiting for its first pieces). Its pieces' addresses are Playfish's.
pub async fn playlist(s: &AppState, channel: &str) -> AppResult<Response> {
    let asked = std::time::Instant::now();
    let stream = stream_for(s, channel).inspect_err(|e| tracing::warn!(channel, "LIVE play refused: {e:?}"))?;
    stream.touch();
    let index = stream.dir.join("index.m3u8");
    let deadline = tokio::time::Instant::now() + READY_WITHIN;
    loop {
        if let Ok(text) = tokio::fs::read_to_string(&index).await
            && text.matches("#EXTINF").count() >= 2
        {
            let names: Vec<&str> = text.lines().filter(|l| l.starts_with('s')).collect();
            let seq = text.lines().find_map(|l| l.strip_prefix("#EXT-X-MEDIA-SEQUENCE:")).unwrap_or("?");
            tracing::info!(
                channel,
                "LIVE play -> stream {} media-seq {seq} pieces {}..{} ({} ms)",
                stream.sid,
                names.first().unwrap_or(&"-"),
                names.last().unwrap_or(&"-"),
                asked.elapsed().as_millis()
            );
            let body: String = text
                .lines()
                .map(|l| if !l.is_empty() && !l.starts_with('#') { format!("/api/livetv/s/{}/{l}\n", stream.sid) } else { format!("{l}\n") })
                .collect();
            return Ok(([(header::CONTENT_TYPE, "application/vnd.apple.mpegurl"), (header::CACHE_CONTROL, "no-store")], body).into_response());
        }
        if tokio::time::Instant::now() > deadline || !s.streams.by_channel.lock().unwrap().contains_key(channel) {
            tracing::warn!(channel, "LIVE play -> stream {}: no pieces after {} ms", stream.sid, asked.elapsed().as_millis());
            return Err(AppError::Internal(anyhow::anyhow!("the channel's stream didn't start")));
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

fn stream_for(s: &AppState, channel: &str) -> AppResult<Arc<Stream>> {
    let mut map = s.streams.by_channel.lock().unwrap();
    if let Some(st) = map.get(channel) {
        return Ok(st.clone());
    }
    // (Too many already: the one left longest makes room, if no one's watching it: a player asks
    // for its playlist every two seconds.)
    if map.len() >= MOST {
        let left = map.iter().filter(|(_, st)| st.unasked_for() > UNWATCHED).max_by_key(|(_, st)| st.unasked_for()).map(|(k, _)| k.clone());
        match left {
            Some(k) => {
                if let Some(old) = map.remove(&k) {
                    tracing::info!(channel = %k, "LIVE evict stream {} (not asked for in {} ms) to make room for {channel}", old.sid, old.unasked_for());
                    old.stop.notify_one();
                }
            }
            None => return Err(AppError::Busy("Live TV is busy: too many channels being watched at once".into())),
        }
    }
    let sid: String = (0..12).map(|_| format!("{:x}", rand::random::<u8>() & 15)).collect();
    let dir = s.config_dir.join("cache").join("live").join(&sid);
    let st = Arc::new(Stream { sid, channel: channel.to_string(), dir, last: AtomicI64::new(now_ms()), stop: tokio::sync::Notify::new() });
    map.insert(channel.to_string(), st.clone());
    tracing::info!(channel = %channel, "LIVE start stream {} ({} running)", st.sid, map.len());
    let s2 = s.clone();
    let st2 = st.clone();
    tokio::spawn(async move {
        match run(&s2, &st2).await {
            Ok(()) => tracing::info!(channel = %st2.channel, "LIVE end stream {}: stopped (not asked for in {} ms)", st2.sid, st2.unasked_for()),
            Err(e) => tracing::warn!(channel = %st2.channel, "LIVE end stream {}: failed: {e:#}", st2.sid),
        }
        let mut map = s2.streams.by_channel.lock().unwrap();
        if map.get(&st2.channel).is_some_and(|x| Arc::ptr_eq(x, &st2)) {
            map.remove(&st2.channel);
        }
        drop(map);
        let _ = std::fs::remove_dir_all(&st2.dir);
    });
    Ok(st)
}

/// A piece of a stream being made, by its file name (s000001.ts, index.m3u8).
async fn file(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path((sid, name)): Path<(String, String)>) -> AppResult<Response> {
    if !crate::livetv::available(&s, &u).await? {
        return Err(AppError::NotFound);
    }
    let ok = name == "index.m3u8" || (name.starts_with('s') && name.ends_with(".ts") && name[1..name.len() - 3].bytes().all(|b| b.is_ascii_digit()));
    let stream = s.streams.by_channel.lock().unwrap().values().find(|st| st.sid == sid).cloned();
    let (Some(stream), true) = (stream, ok) else {
        tracing::warn!("LIVE serve {sid}/{name}: 404, no such stream running");
        return Err(AppError::NotFound);
    };
    stream.touch();
    let bytes = tokio::fs::read(stream.dir.join(&name)).await.map_err(|_| {
        tracing::warn!(channel = %stream.channel, "LIVE serve {sid}/{name}: 404, no such piece (deleted or not made yet)");
        AppError::NotFound
    })?;
    tracing::info!(channel = %stream.channel, "LIVE serve {sid}/{name} {} bytes", bytes.len());
    let kind = if name.ends_with(".ts") { "video/mp2t" } else { "application/vnd.apple.mpegurl" };
    Ok(([(header::CONTENT_TYPE, kind), (header::CACHE_CONTROL, "no-store")], bytes).into_response())
}

/// The stream's ffmpeg: the tidied stream in, at 1280×720, 30 frames a second, as HLS in `dir`;
/// the video converted on `gpu` when there is one. (Decoding stays on the CPU: it's the clips'
/// changes of format that a GPU's decoder copes with least.) Whether it's on the GPU.
fn spawn(dir: &std::path::Path, gpu: Option<&crate::hwaccel::Accel>) -> anyhow::Result<(tokio::process::Child, bool)> {
    let a = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let mut args = a(&["-hide_banner", "-loglevel", "warning", "-nostdin"]);
    if let Some(g) = gpu
        && g.kind == crate::hwaccel::Kind::Vaapi
    {
        let dev = g.device.as_deref().unwrap_or("/dev/dri/renderD128");
        args.extend(["-init_hw_device".into(), format!("vaapi=va:{dev}"), "-filter_hw_device".into(), "va".into()]);
    }
    args.extend(a(&[
        "-fflags",
        "+genpts+discardcorrupt",
        "-err_detect",
        "ignore_err",
        "-reinit_filter:v",
        "0",
        "-probesize",
        "5000000",
        "-analyzeduration",
        "5000000",
        "-f",
        "mpegts",
        "-i",
        "pipe:0",
        "-map",
        "0:v:0",
        "-map",
        "0:a:0?",
    ]));
    let tail = gpu.map_or("format=yuv420p", crate::hwaccel::filter_tail);
    args.extend(["-vf".into(), format!("scale=1280:720:force_original_aspect_ratio=decrease,pad=1280:720:(ow-iw)/2:(oh-ih)/2,setsar=1,fps=30,{tail}")]);
    match gpu {
        Some(g) => args.extend(crate::hwaccel::encoder_args(g, 3500)),
        None => args.extend(a(&[
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-profile:v",
            "high",
            "-b:v",
            "3000k",
            "-maxrate",
            "3500k",
            "-bufsize",
            "7000k",
            "-sc_threshold",
            "0",
        ])),
    }
    // (A key frame every 2 s: each piece starts on one.)
    args.extend(a(&["-g", "60", "-keyint_min", "60"]));
    args.extend(a(&["-af", "aresample=async=1000", "-c:a", "aac", "-ar", "48000", "-ac", "2", "-b:a", "160k"]));
    args.extend(a(&[
        "-f",
        "hls",
        "-hls_time",
        "2",
        "-hls_list_size",
        "15",
        "-hls_flags",
        "delete_segments+independent_segments+omit_endlist",
        "-hls_segment_filename",
    ]));
    args.push(dir.join("s%06d.ts").display().to_string());
    args.push(dir.join("index.m3u8").display().to_string());
    let log = std::fs::File::create(dir.join("ffmpeg.log"))?;
    let child = tokio::process::Command::new("ffmpeg")
        .args(&args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(log)
        .kill_on_drop(true)
        .spawn()?;
    Ok((child, gpu.is_some()))
}

/// The first of a channel's addresses (best first) whose master playlist answers: its best picture
/// and its sound (see variants). Each one that doesn't is logged.
pub(crate) async fn first_answering(http: &reqwest::Client, masters: &[String]) -> anyhow::Result<(String, Option<String>)> {
    for (i, m) in masters.iter().enumerate() {
        match variants(http, m).await {
            Some(v) => {
                if i > 0 {
                    tracing::warn!("LIVE the channel's first address didn't answer; using address {} ({})", i + 1, short(m));
                }
                return Ok(v);
            }
            None => tracing::warn!("LIVE no master playlist from {}", short(m)),
        }
    }
    anyhow::bail!("none of the channel's addresses answered")
}

/// From a channel's master playlist: its best picture (the highest bandwidth), and, when the
/// channel sends its sound apart (an audio group with a playlist of its own), that sound's playlist
/// (the group's default; else its first). Addresses made whole.
pub(crate) async fn variants(http: &reqwest::Client, master: &str) -> Option<(String, Option<String>)> {
    let r = http.get(master).send().await.ok()?.error_for_status().ok()?;
    let base = r.url().clone();
    let body = r.text().await.ok()?;
    parse_variants(&body, &base)
}

fn parse_variants(body: &str, base: &reqwest::Url) -> Option<(String, Option<String>)> {
    let attr = |line: &str, name: &str| -> Option<String> {
        let at = line.find(&format!("{name}="))? + name.len() + 1;
        let rest = &line[at..];
        Some(match rest.strip_prefix('"') {
            Some(q) => q.split('"').next()?.to_string(),
            None => rest.split(',').next()?.to_string(),
        })
    };
    // Audio groups: (group, default?, address).
    let sounds: Vec<(String, bool, String)> = body
        .lines()
        .filter(|l| l.starts_with("#EXT-X-MEDIA:") && l.contains("TYPE=AUDIO"))
        .filter_map(|l| Some((attr(l, "GROUP-ID")?, attr(l, "DEFAULT").as_deref() == Some("YES"), attr(l, "URI")?)))
        .collect();
    let mut best: Option<(u64, String, Option<String>)> = None;
    let mut lines = body.lines();
    while let Some(l) = lines.next() {
        if let Some(attrs) = l.strip_prefix("#EXT-X-STREAM-INF:") {
            let bw = attr(attrs, "BANDWIDTH").and_then(|b| b.parse().ok()).unwrap_or(0);
            let group = attr(attrs, "AUDIO");
            if let Some(uri) = lines.by_ref().map(str::trim).find(|x| !x.is_empty() && !x.starts_with('#'))
                && best.as_ref().is_none_or(|(b, _, _)| bw > *b)
            {
                best = Some((bw, uri.to_string(), group));
            }
        }
    }
    // (No qualities to choose from: the address is a playlist of pieces itself, as Tubi's can be.)
    let Some((_, uri, group)) = best else {
        return body.contains("#EXTINF").then(|| (base.to_string(), None));
    };
    let sound = group.and_then(|g| {
        let of: Vec<&(String, bool, String)> = sounds.iter().filter(|(gg, _, _)| *gg == g).collect();
        of.iter().find(|(_, d, _)| *d).or(of.first()).map(|(_, _, u)| u.clone())
    });
    Some((base.join(&uri).ok()?.to_string(), sound.and_then(|u| base.join(&u).ok()).map(|u| u.to_string())))
}

/// An address for the log: its host and the end of its path (no query: that has the session in it).
pub(crate) fn short(u: &str) -> String {
    let Ok(url) = reqwest::Url::parse(u) else { return u.chars().take(80).collect() };
    let path = url.path();
    let tail: String = path.chars().rev().take(110).collect::<Vec<_>>().into_iter().rev().collect();
    format!("{}…{tail}", url.host_str().unwrap_or_default())
}

/// The end of the stream's ffmpeg log (for the log).
fn log_tail(dir: &std::path::Path) -> String {
    let text = std::fs::read_to_string(dir.join("ffmpeg.log")).unwrap_or_default();
    let lines: Vec<&str> = text.lines().rev().take(3).collect();
    lines.into_iter().rev().collect::<Vec<_>>().join(" / ")
}

/// Makes a channel's stream until no one asks for it: the channel's pieces in, tidied, into ffmpeg;
/// HLS out, in the stream's folder.
async fn run(s: &AppState, st: &Stream) -> anyhow::Result<()> {
    tokio::fs::create_dir_all(&st.dir).await?;
    let gpu = s.accel().await;
    let (mut ffmpeg, mut on_gpu) = spawn(&st.dir, gpu.as_ref())?;
    let mut input = ffmpeg.stdin.take().ok_or_else(|| anyhow::anyhow!("no way into ffmpeg"))?;
    let http = reqwest::Client::builder().user_agent(crate::livetv::BROWSER).timeout(Duration::from_secs(30)).build()?;
    // (A session of its own at the service, like a recording's.)
    let session = 1_000_000 + (st.channel.bytes().fold(0u64, |h, b| h.wrapping_mul(31).wrapping_add(b as u64)) % 1_000_000) as i64;
    let mut tidy = Tidy::new();
    let mut keys: HashMap<String, [u8; 16]> = HashMap::new();
    let mut fails = 0;
    let mut why = "first";
    let mut ffmpeg_log_at = 0u64;
    let mut last_out = String::new();
    'session: loop {
        let masters = crate::livetv::recording_stream(s, &st.channel, session).await?;
        let (playlist, sound_playlist) = first_answering(&http, &masters).await?;
        tracing::info!(channel = %st.channel, "LIVE session ({why}) for stream {} on the {}: {}; sound {}", st.sid, if on_gpu { gpu.as_ref().map_or("CPU", |g| g.kind.label()) } else { "CPU" }, short(&playlist), sound_playlist.as_deref().map_or("in the picture's pieces".to_string(), |u| format!("apart: {}", short(u))));
        let mut last: Option<u64> = None;
        // (A new session numbers its clips afresh: its first piece starts a new one.)
        tidy.run = None;
        loop {
            if st.idle() {
                break 'session;
            }
            let asked = std::time::Instant::now();
            let got = async {
                let r = http.get(&playlist).send().await?.error_for_status()?;
                let here = r.url().clone();
                anyhow::Ok((r.text().await?, here))
            };
            let (body, here) = tokio::select! {
                r = got => match r {
                    Ok(x) => x,
                    Err(e) => {
                        fails += 1;
                        tracing::warn!(channel = %st.channel, "LIVE playlist failed ({fails} in a row): {e:#}");
                        anyhow::ensure!(fails < 10, "the channel's playlist: {e:#}");
                        tokio::time::sleep(Duration::from_secs(2)).await;
                        if fails % 3 == 0 {
                            why = "playlist failures";
                            continue 'session;
                        }
                        continue;
                    }
                },
                _ = st.stop.notified() => break 'session,
            };
            let (all, target, ended) = crate::recordings::pieces(&body, &here, false);
            // The channel's sound, when it's sent apart: its pieces by number (the picture's numbers).
            let sounds: HashMap<u64, crate::recordings::Piece> = match &sound_playlist {
                None => HashMap::new(),
                Some(u) => match async {
                    let r = http.get(u).send().await?.error_for_status()?;
                    let here = r.url().clone();
                    anyhow::Ok((r.text().await?, here))
                }
                .await
                {
                    Ok((b, here)) => crate::recordings::pieces(&b, &here, false).0.into_iter().map(|p| (p.seq, p)).collect(),
                    Err(e) => {
                        tracing::warn!(channel = %st.channel, "LIVE sound playlist failed: {e:#}");
                        HashMap::new()
                    }
                },
            };
            let sound_newest = sounds.keys().max().copied();
            let newest = all.last().map(|p| p.seq).unwrap_or(0);
            // (From the live edge at first: the last few pieces.)
            let from = last.map_or(newest.saturating_sub(2), |l| l + 1);
            let oldest = all.first().map(|p| p.seq).unwrap_or(0);
            let discs: Vec<u64> = all.iter().map(|p| p.disc).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
            tracing::info!(channel = %st.channel, "LIVE playlist {oldest}..{newest} ({} pieces, clips {discs:?}, target {target:.1} s{}) in {} ms; taking from {from}{}", all.len(), if ended { ", ENDED" } else { "" }, asked.elapsed().as_millis(), if last.is_some_and(|l| l + 1 < oldest) { " (BEHIND: pieces lost)" } else { "" });
            for p in all.iter().filter(|p| p.seq >= from) {
                // (Its sound not in the sound playlist yet: next time round, with it.)
                if sound_playlist.is_some() && sound_newest.is_some_and(|n| n < p.seq) {
                    tracing::info!(channel = %st.channel, "LIVE piece {} waits for its sound (sound playlist up to {:?})", p.seq, sound_newest);
                    break;
                }
                let took = std::time::Instant::now();
                let data = match fetch(&http, p, &mut keys).await {
                    Ok(d) => d,
                    Err(e) => {
                        tracing::warn!(channel = %st.channel, "LIVE piece {} FAILED ({}): {e:#}", p.seq, short(p.url.as_str()));
                        last = Some(p.seq);
                        continue;
                    }
                };
                fails = 0;
                let sound = match (&sound_playlist, sounds.get(&p.seq)) {
                    (None, _) => None,
                    (Some(_), None) => {
                        tracing::warn!(channel = %st.channel, "LIVE piece {}: no sound piece of its number (silence put in)", p.seq);
                        None
                    }
                    (Some(_), Some(a)) => match fetch(&http, a, &mut keys).await {
                        Ok(d) => Some(d),
                        Err(e) => {
                            tracing::warn!(channel = %st.channel, "LIVE sound piece {} FAILED ({}): {e:#} (silence put in)", p.seq, short(a.url.as_str()));
                            None
                        }
                    },
                };
                let new_clip = tidy.run.is_none_or(|(d, _)| d != p.disc);
                let out = tidy.piece(&data, sound.as_deref(), p.disc, p.dur);
                let path = p.url.path();
                let kind = if !path.contains("/clip/") {
                    "AD"
                } else if path.contains("_ad_bumper") || path.contains("utility_clip") {
                    "BUMPER"
                } else {
                    "PROGRAMME"
                };
                let mut streams = streams_of(&data);
                let apart = sound.as_deref().and_then(|a| streams_of(a).audio);
                if apart.is_some() {
                    streams.audio = apart;
                }
                tracing::info!(channel = %st.channel, "LIVE {} {kind} {} bytes in {} ms, video {:?} sound {:?}{}{} | {}", tidy.report(p.seq, p.disc, p.dur, new_clip), data.len(), took.elapsed().as_millis(), streams.video, streams.audio, if apart.is_some() { " (from the sound playlist)" } else { "" }, if streams.audio.is_none() { " (NO SOUND: silence put in)" } else { "" }, short(p.url.as_str()));
                // (The GPU's encoder failed before the stream started: the CPU's, from here.)
                if on_gpu && !st.dir.join("index.m3u8").exists() && ffmpeg.try_wait().ok().flatten().is_some() {
                    tracing::warn!(channel = %st.channel, "live stream: the GPU's encoder stopped ({}); on the CPU instead", log_tail(&st.dir));
                    (ffmpeg, on_gpu) = spawn(&st.dir, None)?;
                    input = ffmpeg.stdin.take().ok_or_else(|| anyhow::anyhow!("no way into ffmpeg"))?;
                }
                if input.write_all(&out).await.is_err() {
                    anyhow::bail!("ffmpeg stopped: {}", log_tail(&st.dir));
                }
                last = Some(p.seq);
                // ffmpeg's warnings, and each new piece of Playfish's stream, as they come.
                if let Ok(text) = std::fs::read_to_string(st.dir.join("ffmpeg.log"))
                    && text.len() as u64 > ffmpeg_log_at
                {
                    for l in text[ffmpeg_log_at as usize..].lines().filter(|l| !l.trim().is_empty()) {
                        tracing::warn!(channel = %st.channel, "LIVE ffmpeg: {l}");
                    }
                    ffmpeg_log_at = text.len() as u64;
                }
                if let Ok(index) = std::fs::read_to_string(st.dir.join("index.m3u8")) {
                    let out: Vec<&str> = index.lines().filter(|l| l.starts_with('s')).collect();
                    if let Some(newest) = out.last()
                        && *newest != last_out
                    {
                        let durs: Vec<&str> = index.lines().filter_map(|l| l.strip_prefix("#EXTINF:")).map(|d| d.trim_end_matches(',')).collect();
                        tracing::info!(channel = %st.channel, "LIVE out {} .. {newest} (last lengths {:?})", out.first().unwrap_or(&"-"), &durs[durs.len().saturating_sub(3)..]);
                        last_out = newest.to_string();
                    }
                }
            }
            if ended {
                why = "playlist ended";
                continue 'session;
            }
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs_f64((target / 2.0).clamp(1.0, 5.0))) => {}
                _ = st.stop.notified() => break 'session,
            }
        }
    }
    drop(input);
    let _ = tokio::time::timeout(Duration::from_secs(3), ffmpeg.wait()).await;
    let _ = ffmpeg.kill().await;
    Ok(())
}

async fn fetch(http: &reqwest::Client, p: &crate::recordings::Piece, keys: &mut HashMap<String, [u8; 16]>) -> anyhow::Result<Vec<u8>> {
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
            crate::recordings::unlock(&data, &k, *iv, p.seq)?
        }
        None => data.to_vec(),
    })
}

/// Stops streams no one has asked for in a while.
pub fn start(s: AppState) {
    // (Folders of streams from before a restart.)
    let _ = std::fs::remove_dir_all(s.config_dir.join("cache").join("live"));
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(10)).await;
            let idle: Vec<Arc<Stream>> = s.streams.by_channel.lock().unwrap().values().filter(|st| st.idle()).cloned().collect();
            for st in idle {
                tracing::info!(channel = %st.channel, "LIVE idle stream {} (not asked for in {} ms): stopping", st.sid, st.unasked_for());
                st.stop.notify_one();
            }
        }
    });
}

// ------------------------------------------------------------------ tidying the channel's stream

const TS: usize = 188;
const VIDEO_PID: u16 = 0x100;
const AUDIO_PID: u16 = 0x101;
const PMT_PID: u16 = 0x1000;
const CLOCK: i64 = 90_000;
const WRAP: i64 = 1 << 33;

/// Puts each clip of a channel's stream under the same stream numbers (its video 0x100, its sound
/// 0x101; the rest left out) and on one clock: each run of pieces (a clip) is moved to start where
/// the pieces before it ended, by their lengths as the playlist gives them. ffmpeg then takes the
/// whole as one stream.
#[derive(Default)]
pub(crate) struct Tidy {
    /// Where the pieces so far end, in seconds.
    at: f64,
    /// The clip being tidied, and how far its clock is moved (90 kHz).
    run: Option<(u64, i64)>,
    counters: HashMap<u16, u8>,
    /// (Measuring) the earliest and latest picture and sound times sent for the piece being tidied,
    /// and the latest of all so far (90 kHz, after the shift).
    piece_video: Option<(i64, i64)>,
    piece_sound: Option<(i64, i64)>,
    latest: Option<i64>,
}

/// A piece's streams: (number, type) of its video and its sound.
#[derive(Debug, Default, PartialEq, Clone, Copy)]
struct Streams2 {
    video: Option<(u16, u8)>,
    audio: Option<(u16, u8)>,
}

impl Tidy {
    /// (The clock from 1 s, not nought: a picture's decoding time comes a little before its showing
    /// time, and below nought it would wrap round.)
    pub(crate) fn new() -> Self {
        Tidy { at: 1.0, ..Default::default() }
    }

    /// A piece tidied: its picture from `data`, its sound from `data` too or, on a channel that sends
    /// its sound apart, from `sound` (the sound playlist's piece of the same number: the same clock).
    pub(crate) fn piece(&mut self, data: &[u8], sound: Option<&[u8]>, disc: u64, length: f64) -> Vec<u8> {
        let mut streams = streams_of(data);
        let apart = sound.map(|a| (a, streams_of(a).audio)).filter(|(_, s)| s.is_some());
        if let Some((_, a)) = apart {
            streams.audio = a;
        }
        let first = [first_pts(data, &Streams2 { audio: None, ..streams }), apart.and_then(|(a, st)| first_pts(a, &Streams2 { video: None, audio: st }))]
            .into_iter()
            .flatten()
            .min();
        // A new clip: its clock moved to start where the last piece ended.
        if self.run.is_none_or(|(d, _)| d != disc)
            && let Some(first) = first
        {
            let shift = (self.at * CLOCK as f64).round() as i64 - first;
            self.run = Some((disc, shift));
        }
        let shift = self.run.map_or(0, |(_, s)| s);
        let starts = self.at;
        self.at += length;
        let mut out = Vec::with_capacity(data.len() + 2 * TS);
        // (A clip with no sound, some bumpers and slates: silence in its place, so the stream's sound
        // never stops.)
        let silent = streams.audio.is_none() && streams.video.is_some();
        let declared = Streams2 { video: streams.video, audio: if silent { Some((0, 0x0f)) } else { streams.audio } };
        out.extend(self.tables(&declared));
        if silent {
            out.extend(self.silence((starts * CLOCK as f64).round() as i64, length));
        }
        let video_only = Streams2 { audio: None, ..streams };
        let parts: [(&[u8], &Streams2); 2] = match apart {
            // (The sound first: it's small, and ffmpeg, starting, finds it in the first bytes.)
            Some((a, _)) => [(a, &Streams2 { video: None, audio: streams.audio }), (data, &video_only)],
            None => [(data, &streams), (&[], &streams)],
        };
        for (pkt, streams) in parts.iter().flat_map(|(d, st)| d.chunks_exact(TS).filter(|p| p[0] == 0x47).map(move |p| (p, *st))) {
            let pid = ((pkt[1] as u16 & 0x1f) << 8) | pkt[2] as u16;
            let to = if streams.video.is_some_and(|(p, _)| p == pid) {
                VIDEO_PID
            } else if streams.audio.is_some_and(|(p, _)| p == pid) {
                AUDIO_PID
            } else {
                continue;
            };
            let mut p = [0u8; TS];
            p.copy_from_slice(pkt);
            p[1] = (p[1] & 0xe0) | (to >> 8) as u8;
            p[2] = to as u8;
            let has_payload = p[3] & 0x10 != 0;
            if has_payload {
                let cc = self.counters.entry(to).or_insert(15);
                *cc = (*cc + 1) & 15;
                p[3] = (p[3] & 0xf0) | *cc;
            }
            if let Some(pts) = shift_times(&mut p, shift) {
                self.seen(to, pts);
            }
            out.extend_from_slice(&p);
        }
        out
    }

    /// `length` seconds of silent AAC (48 kHz, stereo) from `from` seconds, as sound packets.
    fn silence(&mut self, from: i64, length: f64) -> Vec<u8> {
        const FRAME: [u8; 13] = [0xff, 0xf1, 0x4c, 0x80, 0x01, 0xbf, 0xfc, 0x21, 0x10, 0x04, 0x60, 0x8c, 0x1c];
        const TICKS: f64 = 1024.0 * CLOCK as f64 / 48_000.0;
        let frames = (length * CLOCK as f64 / TICKS).ceil() as usize;
        let start = from as f64;
        let mut out = vec![];
        // (Fifteen frames, a third of a second, in each PES.)
        for group in (0..frames).step_by(15) {
            let n = (frames - group).min(15);
            let mut pes = vec![0, 0, 1, 0xc0, 0, 0, 0x80, 0x80, 5, 0, 0, 0, 0, 0];
            write_ts(&mut pes[9..14], (start + group as f64 * TICKS).round() as i64);
            pes[9] = (pes[9] & 0x0f) | 0x20;
            for _ in 0..n {
                pes.extend(FRAME);
            }
            let len = pes.len() - 6;
            pes[4] = (len >> 8) as u8;
            pes[5] = len as u8;
            out.extend(self.packets(AUDIO_PID, &pes));
        }
        out
    }

    /// A PES in packets (the last one stuffed to size by its adaptation field).
    fn packets(&mut self, pid: u16, pes: &[u8]) -> Vec<u8> {
        let mut out = vec![];
        let mut rest = pes;
        let mut first = true;
        while !rest.is_empty() {
            let cc = self.counters.entry(pid).or_insert(15);
            *cc = (*cc + 1) & 15;
            let mut p = [0xffu8; TS];
            p[0] = 0x47;
            p[1] = (if first { 0x40 } else { 0 }) | (pid >> 8) as u8;
            p[2] = pid as u8;
            let take = rest.len().min(TS - 4);
            if take == TS - 4 {
                p[3] = 0x10 | *cc;
                p[4..].copy_from_slice(&rest[..take]);
            } else {
                // Adaptation field: its length byte, then flags and stuffing.
                let af = TS - 4 - take - 1;
                p[3] = 0x30 | *cc;
                p[4] = af as u8;
                if af > 0 {
                    p[5] = 0;
                }
                p[TS - take..].copy_from_slice(&rest[..take]);
            }
            rest = &rest[take..];
            first = false;
            out.extend_from_slice(&p);
        }
        out
    }

    fn seen(&mut self, pid: u16, pts: i64) {
        let slot = if pid == VIDEO_PID { &mut self.piece_video } else { &mut self.piece_sound };
        *slot = Some(slot.map_or((pts, pts), |(a, b)| (a.min(pts), b.max(pts))));
    }

    /// (Measuring) one line for a piece just tidied: its stated length, the times its picture and
    /// sound were given (seconds), and at a new clip how it meets the last one.
    fn report(&mut self, seq: u64, disc: u64, length: f64, new_clip: bool) -> String {
        let s = |t: i64| t as f64 / CLOCK as f64;
        let (v, a) = (self.piece_video.take(), self.piece_sound.take());
        let first = [v, a].iter().flatten().map(|x| x.0).min();
        let last = [v, a].iter().flatten().map(|x| x.1).max();
        let join = match (new_clip, first, self.latest) {
            (true, Some(f), Some(l)) => format!(" JOIN: starts {:+.3} s after the last clip's latest time", s(f - l)),
            _ => String::new(),
        };
        if let Some(l) = last {
            self.latest = Some(self.latest.map_or(l, |x| x.max(l)));
        }
        let span = |x: Option<(i64, i64)>| x.map_or("none".into(), |(a, b)| format!("{:.3}-{:.3} ({:.3} s)", s(a), s(b), s(b - a)));
        format!("piece {seq} clip {disc} stated {length:.3} s; picture {}; sound {}; stream clock at {:.3} s{join}", span(v), span(a), self.at)
    }

    /// Playfish's own PAT and PMT, before each piece (the piece's own are left out).
    fn tables(&mut self, streams: &Streams2) -> Vec<u8> {
        let mut out = Vec::with_capacity(2 * TS);
        // PAT: programme 1's PMT at PMT_PID.
        let pat = [0x00, 0xb0, 0x0d, 0x00, 0x01, 0xc1, 0x00, 0x00, 0x00, 0x01, 0xe0 | (PMT_PID >> 8) as u8, PMT_PID as u8];
        out.extend(self.section(0, &pat));
        let mut es = vec![];
        if let Some((_, t)) = streams.video {
            es.extend([t, 0xe0 | (VIDEO_PID >> 8) as u8, VIDEO_PID as u8, 0xf0, 0x00]);
        }
        if let Some((_, t)) = streams.audio {
            es.extend([t, 0xe0 | (AUDIO_PID >> 8) as u8, AUDIO_PID as u8, 0xf0, 0x00]);
        }
        let len = 9 + es.len() + 4;
        let pcr = if streams.video.is_some() { VIDEO_PID } else { AUDIO_PID };
        let mut pmt = vec![0x02, 0xb0 | (len >> 8) as u8, len as u8, 0x00, 0x01, 0xc1, 0x00, 0x00, 0xe0 | (pcr >> 8) as u8, pcr as u8, 0xf0, 0x00];
        pmt.extend(es);
        out.extend(self.section(PMT_PID, &pmt));
        out
    }

    /// A table in one packet: its section, with its CRC, after a pointer field.
    fn section(&mut self, pid: u16, section: &[u8]) -> [u8; TS] {
        let mut p = [0xffu8; TS];
        let cc = self.counters.entry(pid).or_insert(15);
        *cc = (*cc + 1) & 15;
        p[..4].copy_from_slice(&[0x47, 0x40 | (pid >> 8) as u8, pid as u8, 0x10 | *cc]);
        p[4] = 0;
        p[5..5 + section.len()].copy_from_slice(section);
        let crc = crc32(section);
        p[5 + section.len()..9 + section.len()].copy_from_slice(&crc.to_be_bytes());
        p
    }
}

/// Where a packet's payload starts (after its adaptation field), if it has one.
fn payload_at(p: &[u8]) -> Option<usize> {
    let afc = (p[3] >> 4) & 3;
    if afc & 1 == 0 {
        return None;
    }
    let at = if afc & 2 != 0 { 5 + p[4] as usize } else { 4 };
    (at < TS).then_some(at)
}

/// The video and sound streams a piece's PMT names.
fn streams_of(data: &[u8]) -> Streams2 {
    let mut pmt: Option<u16> = None;
    let mut out = Streams2::default();
    for p in data.chunks_exact(TS).filter(|p| p[0] == 0x47 && p[1] & 0x40 != 0) {
        let pid = ((p[1] as u16 & 0x1f) << 8) | p[2] as u16;
        let Some(at) = payload_at(p) else { continue };
        let s = at + 1 + p[at] as usize; // (after the pointer field)
        if s + 12 > TS {
            continue;
        }
        if pid == 0 && p[s] == 0x00 && pmt.is_none() {
            // PAT: the first programme's PMT.
            let len = (((p[s + 1] as usize) & 0x0f) << 8) | p[s + 2] as usize;
            let mut i = s + 8;
            while i + 4 <= (s + 3 + len).saturating_sub(4).min(TS) {
                let prog = ((p[i] as u16) << 8) | p[i + 1] as u16;
                if prog != 0 {
                    pmt = Some(((p[i + 2] as u16 & 0x1f) << 8) | p[i + 3] as u16);
                    break;
                }
                i += 4;
            }
        } else if Some(pid) == pmt && p[s] == 0x02 {
            let len = (((p[s + 1] as usize) & 0x0f) << 8) | p[s + 2] as usize;
            let info = (((p[s + 10] as usize) & 0x0f) << 8) | p[s + 11] as usize;
            let mut i = s + 12 + info;
            let end = (s + 3 + len).saturating_sub(4).min(TS);
            while i + 5 <= end {
                let (t, es) = (p[i], ((p[i + 1] as u16 & 0x1f) << 8) | p[i + 2] as u16);
                let more = (((p[i + 3] as usize) & 0x0f) << 8) | p[i + 4] as usize;
                match t {
                    0x01 | 0x02 | 0x1b | 0x24 | 0x10 if out.video.is_none() => out.video = Some((es, t)),
                    0x03 | 0x04 | 0x0f | 0x11 | 0x81 | 0x87 if out.audio.is_none() => out.audio = Some((es, t)),
                    _ => {}
                }
                i += 5 + more;
            }
            break;
        }
    }
    out
}

/// The PTS of a PES header starting in this payload, and where it is.
fn pes_times(p: &[u8], at: usize) -> Option<(usize, u8)> {
    if p[1] & 0x40 == 0 || at + 14 > TS || p[at..at + 3] != [0, 0, 1] {
        return None;
    }
    let flags = p[at + 7] >> 6;
    (flags >= 2).then_some((at + 9, flags))
}

fn read_ts(b: &[u8]) -> i64 {
    ((b[0] as i64 >> 1) & 7) << 30 | (b[1] as i64) << 22 | ((b[2] as i64) >> 1) << 15 | (b[3] as i64) << 7 | (b[4] as i64) >> 1
}

fn write_ts(b: &mut [u8], v: i64) {
    let v = v.rem_euclid(WRAP);
    b[0] = (b[0] & 0xf0) | (((v >> 30) & 7) as u8) << 1 | 1;
    b[1] = (v >> 22) as u8;
    b[2] = ((((v >> 15) & 0x7f) as u8) << 1) | 1;
    b[3] = (v >> 7) as u8;
    b[4] = (((v & 0x7f) as u8) << 1) | 1;
}

/// The earliest PTS of the piece's video or sound.
fn first_pts(data: &[u8], streams: &Streams2) -> Option<i64> {
    let wanted: Vec<u16> = [streams.video, streams.audio].iter().flatten().map(|(p, _)| *p).collect();
    let mut best: Option<i64> = None;
    let mut found = 0;
    for p in data.chunks_exact(TS).filter(|p| p[0] == 0x47) {
        let pid = ((p[1] as u16 & 0x1f) << 8) | p[2] as u16;
        if !wanted.contains(&pid) {
            continue;
        }
        if let Some(at) = payload_at(p)
            && let Some((t, _)) = pes_times(p, at)
        {
            let v = read_ts(&p[t..t + 5]);
            best = Some(best.map_or(v, |b: i64| b.min(v)));
            found += 1;
            if found >= 8 {
                break;
            }
        }
    }
    best
}

/// Moves a packet's times (its PCR, its PES header's PTS and DTS) by `shift` (90 kHz); the PES's
/// new PTS, if one starts in it.
fn shift_times(p: &mut [u8; TS], shift: i64) -> Option<i64> {
    let afc = (p[3] >> 4) & 3;
    // PCR, in the adaptation field.
    if afc & 2 != 0 && p[4] >= 7 && p[5] & 0x10 != 0 {
        let base = (p[6] as i64) << 25 | (p[7] as i64) << 17 | (p[8] as i64) << 9 | (p[9] as i64) << 1 | (p[10] as i64) >> 7;
        let base = (base + shift).rem_euclid(WRAP);
        p[6] = (base >> 25) as u8;
        p[7] = (base >> 17) as u8;
        p[8] = (base >> 9) as u8;
        p[9] = (base >> 1) as u8;
        p[10] = (p[10] & 0x7f) | (((base & 1) as u8) << 7);
    }
    if let Some(at) = payload_at(p)
        && let Some((t, flags)) = pes_times(p, at)
    {
        let pts = read_ts(&p[t..t + 5]);
        write_ts(&mut p[t..t + 5], pts + shift);
        if flags == 3 && t + 10 <= TS {
            let dts = read_ts(&p[t + 5..t + 10]);
            write_ts(&mut p[t + 5..t + 10], dts + shift);
        }
        return Some(pts + shift);
    }
    None
}

/// MPEG-2's CRC-32 (for PSI tables).
fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in data {
        crc ^= (b as u32) << 24;
        for _ in 0..8 {
            crc = if crc & 0x8000_0000 != 0 { (crc << 1) ^ 0x04c1_1db7 } else { crc << 1 };
        }
    }
    crc
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A packet: its PID, start flag, and payload (the rest stuffing).
    fn pkt(pid: u16, start: bool, payload: &[u8]) -> Vec<u8> {
        let mut p = vec![0xffu8; TS];
        p[..4].copy_from_slice(&[0x47, (if start { 0x40 } else { 0 }) | (pid >> 8) as u8, pid as u8, 0x10]);
        p[4..4 + payload.len()].copy_from_slice(payload);
        p
    }

    fn pes(pts: i64) -> Vec<u8> {
        let mut h = vec![0, 0, 1, 0xe0, 0, 0, 0x80, 0x80, 5, 0x21, 0, 1, 0, 1];
        write_ts(&mut h[9..14], pts);
        h.extend([9, 9, 9]);
        h
    }

    /// A clip's piece: its own PAT, PMT (video at `v`, sound at `a`) and a video PES at `pts`.
    fn piece(v: u16, a: u16, pts: i64) -> Vec<u8> {
        let pat = [0x00, 0x00, 0xb0, 0x0d, 0x00, 0x01, 0xc1, 0x00, 0x00, 0x00, 0x01, 0xe0 | 0x01, 0x00, 0, 0, 0, 0];
        let pmt = [
            0x00,
            0x02,
            0xb0,
            0x17,
            0x00,
            0x01,
            0xc1,
            0x00,
            0x00,
            0xe0 | (v >> 8) as u8,
            v as u8,
            0xf0,
            0x00,
            0x1b,
            0xe0 | (v >> 8) as u8,
            v as u8,
            0xf0,
            0x00,
            0x0f,
            0xe0 | (a >> 8) as u8,
            a as u8,
            0xf0,
            0x00,
        ];
        [pkt(0, true, &pat), pkt(0x100, true, &pmt), pkt(v, true, &pes(pts)), pkt(0x1fff, false, &[])].concat()
    }

    #[test]
    fn clips_under_one_numbering_on_one_clock() {
        assert_eq!(streams_of(&piece(0x44, 0x45, 0)), Streams2 { video: Some((0x44, 0x1b)), audio: Some((0x45, 0x0f)) });
        let mut t = Tidy::default();
        // A clip whose clock starts at 10 s, then an ad whose clock starts again near nought.
        let a = t.piece(&piece(0x44, 0x45, 10 * CLOCK), None, 0, 6.0);
        let b = t.piece(&piece(0x60, 0x61, CLOCK / 10), None, 1, 6.0);
        for out in [&a, &b] {
            // Playfish's PAT and PMT, then the video under 0x100; the clip's own tables and the stuffing left out.
            let pids: Vec<u16> = out.chunks_exact(TS).map(|p| ((p[1] as u16 & 0x1f) << 8) | p[2] as u16).collect();
            assert_eq!(pids, [0, PMT_PID, VIDEO_PID]);
            assert_eq!(streams_of(out), Streams2 { video: Some((VIDEO_PID, 0x1b)), audio: Some((AUDIO_PID, 0x0f)) });
        }
        let pts = |out: &[u8]| read_ts(&out[2 * TS + 4 + 9..2 * TS + 4 + 14]);
        // The first clip starts at nought; the ad right after the first clip's 6 s.
        assert_eq!(pts(&a), 0);
        assert_eq!(pts(&b), 6 * CLOCK);
        // A clip with no sound: silence, under 0x101, from where the pieces so far end (12 s).
        let mut quiet = piece(0x44, 0x45, 0);
        quiet[TS + 4 + 18..TS + 4 + 23].fill(0xff); // (its PMT without the sound)
        let pmt_len = 0x17 - 5;
        quiet[TS + 4 + 2] = pmt_len;
        let c = t.piece(&quiet, None, 2, 1.0);
        assert_eq!(streams_of(&c).audio, Some((AUDIO_PID, 0x0f)));
        let audio: Vec<&[u8]> = c.chunks_exact(TS).filter(|p| ((p[1] as u16 & 0x1f) << 8 | p[2] as u16) == AUDIO_PID).collect();
        assert!(!audio.is_empty() && audio[0][1] & 0x40 != 0);
        assert_eq!(read_ts(&audio[0][4 + 9..4 + 14]), 12 * CLOCK);
        // A channel that sends its sound apart: the picture from one piece, the sound from the other,
        // both on the stream's clock and under the stream's numbers.
        let picture = quiet.clone();
        let mut sound = piece(0x44, 0x102, 0);
        // (The sound piece's PES is at 0x102; its video entry in the PMT names 0x44, which it doesn't have.)
        sound[2 * TS + 1] = (sound[2 * TS + 1] & 0xe0) | 0x01;
        sound[2 * TS + 2] = 0x02;
        let d = t.piece(&picture, Some(&sound), 3, 1.0);
        let pids: Vec<u16> = d.chunks_exact(TS).map(|p| ((p[1] as u16 & 0x1f) << 8) | p[2] as u16).collect();
        assert_eq!(pids, [0, PMT_PID, AUDIO_PID, VIDEO_PID], "the sound's packet, then the picture's");
        assert_eq!(streams_of(&d).audio, Some((AUDIO_PID, 0x0f)));
        // The tables' CRCs check out (a whole section's CRC, CRC included, is nought).
        let sec = &a[5..5 + 12 + 4];
        assert_eq!(crc32(sec), 0);
    }

    #[test]
    fn the_same_ad_twice() {
        // Pluto can send the very same ad twice in a row, as a new clip: the second copy is sent on,
        // after the first, its clock going on from where the first ended (not back to its start).
        let mut t = Tidy::new();
        let ad = piece(0x44, 0x45, 20 * CLOCK);
        let pts = |out: &[u8]| read_ts(&out[2 * TS + 4 + 9..2 * TS + 4 + 14]);
        let first = t.piece(&ad, None, 7, 5.0);
        let again = t.piece(&ad, None, 8, 5.0);
        assert_eq!(pts(&first), CLOCK, "the stream's clock starts at 1 s");
        assert_eq!(pts(&again), 6 * CLOCK, "the repeat right after the first copy's 5 s");
    }

    #[test]
    fn sound_sent_apart() {
        let base = reqwest::Url::parse("https://stitcher.example/v2/stitch/hls/channel/abc/master.m3u8?jwt=x").unwrap();
        let apart = "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"English [Original]\",DEFAULT=YES,URI=\"audio/en/audio.m3u8?s=1\"\n#EXT-X-STREAM-INF:BANDWIDTH=1042180,AUDIO=\"audio\"\nv(1)h(576)/playlist.m3u8?s=1\n#EXT-X-STREAM-INF:BANDWIDTH=3321280,AUDIO=\"audio\"\nv(1)h(720)/playlist.m3u8?s=1\n";
        let (v, a) = parse_variants(apart, &base).unwrap();
        assert!(v.ends_with("/channel/abc/v(1)h(720)/playlist.m3u8?s=1"), "{v}");
        assert_eq!(a.as_deref(), Some("https://stitcher.example/v2/stitch/hls/channel/abc/audio/en/audio.m3u8?s=1"));
        // The old way: the sound in the picture's pieces (an audio group with no playlist of its own, or none).
        let inside = "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"Original\",DEFAULT=YES\n#EXT-X-STREAM-INF:BANDWIDTH=3321280,AUDIO=\"audio\"\n3321280/playlist.m3u8\n";
        assert_eq!(parse_variants(inside, &base).unwrap().1, None);
        assert_eq!(parse_variants("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\n1/playlist.m3u8\n", &base).unwrap().1, None);
        // A playlist of pieces itself (no qualities): that address, as it is.
        assert_eq!(parse_variants("#EXTM3U\n#EXTINF:5,\na.ts\n", &base), Some((base.to_string(), None)));
        assert_eq!(parse_variants("not a playlist", &base), None);
    }

    /// (Against Pluto, by hand: `cargo test -p playfish-server real_channel -- --ignored`, with
    /// PF_CHANNEL and PF_OUT set.) A real channel's pieces through the live stream's own code.
    #[tokio::test]
    #[ignore]
    async fn real_channel() {
        let ch = std::env::var("PF_CHANNEL").unwrap();
        let out = std::env::var("PF_OUT").unwrap();
        let http = reqwest::Client::builder().user_agent(crate::livetv::BROWSER).build().unwrap();
        let client = format!("{:032x}", rand::random::<u128>());
        let boot: serde_json::Value = http
            .get(format!("https://boot.pluto.tv/v4/start?appName=web&appVersion=0.3.0&deviceVersion=0.3.0&deviceModel=server&deviceMake=playfish&deviceType=web&clientID={client}&clientModelNumber=1.0.0&serverSideAds=false"))
            .send().await.unwrap().json().await.unwrap();
        let path = format!(
            "/v2/stitch/hls/channel/{ch}/master.m3u8?{}&jwt={}&masterJWTPassthrough=true",
            boot["stitcherParams"].as_str().unwrap_or_default(),
            boot["sessionToken"].as_str().unwrap()
        );
        // (As Playfish asks: pluto.tv's playout address first, the stitcher's own after.)
        let masters = [format!("https://ipv4.pluto.tv/api/tn/video/playout{path}"), format!("{}{path}", boot["servers"]["stitcher"].as_str().unwrap())];
        let (video, sound) = first_answering(&http, &masters).await.unwrap();
        println!("picture {}\nsound {:?}", short(&video), sound.as_deref().map(short));
        let get = |u: String| {
            let http = http.clone();
            async move {
                let r = http.get(&u).send().await.unwrap();
                let here = r.url().clone();
                (r.text().await.unwrap(), here)
            }
        };
        let (vb, vh) = get(video).await;
        let vs = crate::recordings::pieces(&vb, &vh, false).0;
        let sounds: HashMap<u64, crate::recordings::Piece> = match sound {
            Some(u) => {
                let (b, h) = get(u).await;
                crate::recordings::pieces(&b, &h, false).0.into_iter().map(|p| (p.seq, p)).collect()
            }
            None => HashMap::new(),
        };
        let mut keys = HashMap::new();
        let mut tidy = Tidy::new();
        let mut all = vec![];
        for p in vs.iter().take(3) {
            let data = fetch(&http, p, &mut keys).await.unwrap();
            let a = match sounds.get(&p.seq) {
                Some(a) => Some(fetch(&http, a, &mut keys).await.unwrap()),
                None => None,
            };
            let new_clip = tidy.run.is_none_or(|(d, _)| d != p.disc);
            all.extend(tidy.piece(&data, a.as_deref(), p.disc, p.dur));
            println!("{} | sound piece {}", tidy.report(p.seq, p.disc, p.dur, new_clip), if a.is_some() { "paired" } else { "none" });
        }
        std::fs::write(&out, all).unwrap();
    }
}
