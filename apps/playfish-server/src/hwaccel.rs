// apps/playfish-server/src/hwaccel.rs
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Detects and selects GPU video conversion (NVENC or VAAPI) with CPU fallback.

//! Converting video on a GPU: NVIDIA (NVENC/NVDEC) or Intel and AMD (VAAPI). Playfish tests
//! what works when it starts (a tiny encode on each) and uses the first that does, unless an
//! admin picked one or turned it off. Without a working GPU, video is converted on the CPU.
//!
//! On a GPU, ffmpeg decodes and encodes there; scaling and HDR tone mapping stay on the CPU with
//! the same filters as without a GPU. That's a little slower than doing everything on the GPU,
//! but it works the same on every card, and ffmpeg falls back to decoding on the CPU by itself
//! when the GPU can't decode a file.

use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// NVIDIA.
    Nvenc,
    /// Intel or AMD, through VAAPI.
    Vaapi,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Nvenc => "NVIDIA GPU",
            Kind::Vaapi => "Intel/AMD GPU",
        }
    }
}

/// A GPU to convert on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Accel {
    pub kind: Kind,
    /// The VAAPI render device, e.g. /dev/dri/renderD128.
    pub device: Option<String>,
}

/// What the start-up test found.
#[derive(Debug, Clone, Serialize)]
pub struct Found {
    pub kind: Kind,
    pub device: Option<String>,
    pub works: bool,
    /// Why not, when it doesn't.
    pub message: String,
}

/// The admin's choice (setting "transcode_hw").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// The first GPU that works.
    #[default]
    Auto,
    /// Always the CPU.
    Off,
    Nvenc,
    Vaapi,
}

impl Mode {
    pub fn parse(s: &str) -> Mode {
        match s {
            "off" => Mode::Off,
            "nvenc" => Mode::Nvenc,
            "vaapi" => Mode::Vaapi,
            _ => Mode::Auto,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Auto => "auto",
            Mode::Off => "off",
            Mode::Nvenc => "nvenc",
            Mode::Vaapi => "vaapi",
        }
    }
}

/// The GPU to use, from what works and what the admin chose (`device`: a VAAPI device to
/// prefer).
pub fn choose(mode: Mode, device: Option<&str>, found: &[Found]) -> Option<Accel> {
    let works = |k: Kind| found.iter().filter(move |f| f.kind == k && f.works);
    let vaapi = || {
        let all: Vec<&Found> = works(Kind::Vaapi).collect();
        all.iter().find(|f| device.is_some() && f.device.as_deref() == device).or(all.first()).map(|f| Accel { kind: Kind::Vaapi, device: f.device.clone() })
    };
    let nvenc = || works(Kind::Nvenc).next().map(|_| Accel { kind: Kind::Nvenc, device: None });
    match mode {
        Mode::Off => None,
        Mode::Nvenc => nvenc(),
        Mode::Vaapi => vaapi(),
        Mode::Auto => nvenc().or_else(vaapi),
    }
}

/// The render devices in /dev/dri (Intel and AMD GPUs, as VAAPI sees them).
pub fn render_devices() -> Vec<String> {
    let mut d: Vec<String> = std::fs::read_dir("/dev/dri")
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path().display().to_string())
        .filter(|p| Path::new(p).file_name().is_some_and(|n| n.to_string_lossy().starts_with("renderD")))
        .collect();
    d.sort();
    d
}

/// ffmpeg's arguments for a tiny test encode on `accel`.
fn test_args(accel: &Accel) -> Vec<String> {
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-nostdin"].map(String::from).to_vec();
    if let (Kind::Vaapi, Some(dev)) = (accel.kind, &accel.device) {
        a.extend(["-init_hw_device".into(), format!("vaapi=va:{dev}"), "-filter_hw_device".into(), "va".into()]);
    }
    // Blank frames from /dev/zero: no input devices needed.
    a.extend(["-f", "rawvideo", "-pix_fmt", "yuv420p", "-s", "320x180", "-r", "25", "-i", "/dev/zero", "-frames:v", "10"].map(String::from));
    match accel.kind {
        Kind::Nvenc => a.extend(["-c:v", "h264_nvenc"].map(String::from)),
        Kind::Vaapi => a.extend(["-vf", "format=nv12,hwupload", "-c:v", "h264_vaapi"].map(String::from)),
    }
    a.extend(["-f", "null", "-"].map(String::from));
    a
}

async fn try_encode(accel: &Accel) -> Result<(), String> {
    let run = tokio::process::Command::new("ffmpeg").args(test_args(accel)).kill_on_drop(true).output();
    match tokio::time::timeout(Duration::from_secs(20), run).await {
        Err(_) => Err("the test encode didn't finish in 20 seconds".into()),
        Ok(Err(e)) => Err(format!("can't run ffmpeg: {e}")),
        Ok(Ok(out)) if out.status.success() => Ok(()),
        Ok(Ok(out)) => {
            let err = String::from_utf8_lossy(&out.stderr);
            let last = err.lines().rfind(|l| !l.trim().is_empty()).unwrap_or("it failed").trim().to_string();
            Err(explain(accel.kind, &last))
        }
    }
}

/// ffmpeg's complaint, with a hint when it's a usual one.
fn explain(kind: Kind, msg: &str) -> String {
    let l = msg.to_lowercase();
    let hint = if l.contains("unknown encoder") || l.contains("encoder not found") {
        " (this build of Playfish has no support for it on this kind of computer)"
    } else if kind == Kind::Nvenc && (l.contains("cannot load") || l.contains("libcuda") || l.contains("libnvidia")) {
        " (no NVIDIA driver in the container: run it with the NVIDIA runtime, see docker-compose.gpu-nvidia.yml)"
    } else if kind == Kind::Nvenc && l.contains("driver does not support") {
        " (the NVIDIA driver is too old: Playfish needs 520 or newer)"
    } else if kind == Kind::Vaapi && l.contains("permission denied") {
        " (the container's user can't open the GPU: add the render group, see docker-compose.gpu-intel.yml)"
    } else {
        ""
    };
    format!("{msg}{hint}")
}

/// Tests every GPU Playfish can see. PLAYFISH_GPU_SKIP_TEST ("nvenc", or "vaapi:/dev/dri/renderD128")
/// names one to use without testing it, for when the test is wrong about a GPU (if it then fails,
/// conversions fall back to the CPU).
pub async fn detect() -> Vec<Found> {
    let mut found = vec![];
    if let Some(skip) = crate::env("GPU_SKIP_TEST") {
        let (kind, device) = match skip.split_once(':') {
            Some(("vaapi", dev)) => (Kind::Vaapi, Some(dev.to_string())),
            _ if skip == "nvenc" => (Kind::Nvenc, None),
            _ => (Kind::Vaapi, Some("/dev/dri/renderD128".to_string())),
        };
        found.push(Found { kind, device, works: true, message: "not tested (PLAYFISH_GPU_SKIP_TEST)".into() });
        return found;
    }
    let nv = Accel { kind: Kind::Nvenc, device: None };
    // Only worth trying where NVIDIA's runtime put its devices in.
    if Path::new("/dev/nvidiactl").exists() || Path::new("/proc/driver/nvidia/version").exists() {
        let r = try_encode(&nv).await;
        found.push(Found { kind: Kind::Nvenc, device: None, works: r.is_ok(), message: r.err().unwrap_or_default() });
    }
    for dev in render_devices() {
        let accel = Accel { kind: Kind::Vaapi, device: Some(dev.clone()) };
        let r = try_encode(&accel).await;
        found.push(Found { kind: Kind::Vaapi, device: Some(dev), works: r.is_ok(), message: r.err().unwrap_or_default() });
    }
    for f in &found {
        if f.works {
            tracing::info!("GPU: {} {} works", f.kind.label(), f.device.as_deref().unwrap_or(""));
        } else {
            tracing::info!("GPU: {} {} doesn't work: {}", f.kind.label(), f.device.as_deref().unwrap_or(""), f.message);
        }
    }
    if found.is_empty() {
        tracing::info!("GPU: none in the container; converting on the CPU");
    }
    found
}

/// ffmpeg arguments before the input: decoding on the GPU (frames come back to the CPU).
pub fn input_args(accel: &Accel) -> Vec<String> {
    match (accel.kind, &accel.device) {
        (Kind::Nvenc, _) => vec!["-hwaccel".into(), "cuda".into()],
        (Kind::Vaapi, dev) => vec![
            "-init_hw_device".into(),
            format!("vaapi=va:{}", dev.as_deref().unwrap_or("/dev/dri/renderD128")),
            "-filter_hw_device".into(),
            "va".into(),
            "-hwaccel".into(),
            "vaapi".into(),
            "-hwaccel_device".into(),
            "va".into(),
        ],
    }
}

/// The end of the video filter: hand the frames to the encoder.
pub fn filter_tail(accel: &Accel) -> &'static str {
    match accel.kind {
        Kind::Nvenc => "format=yuv420p",
        Kind::Vaapi => "format=nv12,hwupload",
    }
}

/// The H.264 encoder and its settings (similar quality to the CPU's CRF 21), at most `max_kbps`.
pub fn encoder_args(accel: &Accel, max_kbps: u32) -> Vec<String> {
    let s = |x: &str| x.to_string();
    let (max, buf) = (format!("{max_kbps}k"), format!("{}k", max_kbps * 2));
    match accel.kind {
        Kind::Nvenc => vec![
            s("-c:v"),
            s("h264_nvenc"),
            s("-preset"),
            s("p4"),
            s("-rc"),
            s("vbr"),
            s("-cq"),
            s("23"),
            s("-b:v"),
            s("0"),
            s("-maxrate"),
            max,
            s("-bufsize"),
            buf,
            s("-profile:v"),
            s("high"),
            s("-forced-idr"),
            s("1"),
        ],
        Kind::Vaapi => vec![
            s("-c:v"),
            s("h264_vaapi"),
            s("-rc_mode"),
            s("VBR"),
            s("-b:v"),
            format!("{}k", max_kbps * 2 / 3),
            s("-maxrate"),
            max,
            s("-bufsize"),
            buf,
            s("-profile:v"),
            s("high"),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(kind: Kind, device: Option<&str>, works: bool) -> Found {
        Found { kind, device: device.map(String::from), works, message: String::new() }
    }

    #[test]
    fn choosing() {
        let all =
            vec![found(Kind::Vaapi, Some("/dev/dri/renderD128"), true), found(Kind::Vaapi, Some("/dev/dri/renderD129"), true), found(Kind::Nvenc, None, true)];
        assert_eq!(choose(Mode::Auto, None, &all).unwrap().kind, Kind::Nvenc, "NVIDIA first");
        assert_eq!(choose(Mode::Off, None, &all), None);
        let v = choose(Mode::Vaapi, Some("/dev/dri/renderD129"), &all).unwrap();
        assert_eq!(v.device.as_deref(), Some("/dev/dri/renderD129"), "the device asked for");
        let broken_nv = vec![found(Kind::Nvenc, None, false), found(Kind::Vaapi, Some("/dev/dri/renderD128"), true)];
        assert_eq!(choose(Mode::Auto, None, &broken_nv).unwrap().kind, Kind::Vaapi, "past a GPU that doesn't work");
        assert_eq!(choose(Mode::Nvenc, None, &broken_nv), None, "no NVIDIA that works: the CPU");
        assert_eq!(choose(Mode::Auto, None, &[]), None);
    }

    #[test]
    fn test_encodes() {
        let s = test_args(&Accel { kind: Kind::Vaapi, device: Some("/dev/dri/renderD128".into()) }).join(" ");
        assert!(s.contains("-init_hw_device vaapi=va:/dev/dri/renderD128") && s.contains("hwupload -c:v h264_vaapi") && s.ends_with("-f null -"));
        assert!(test_args(&Accel { kind: Kind::Nvenc, device: None }).join(" ").contains("-c:v h264_nvenc"));
    }

    #[test]
    fn hints() {
        assert!(explain(Kind::Vaapi, "Failed to open /dev/dri/renderD128: Permission denied").contains("render group"));
        assert!(explain(Kind::Nvenc, "Cannot load libcuda.so.1").contains("NVIDIA runtime"));
        assert!(explain(Kind::Nvenc, "Unknown encoder 'h264_nvenc'").contains("no support"));
    }
}
