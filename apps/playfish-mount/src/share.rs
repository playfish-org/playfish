// apps/playfish-mount/src/share.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Network share type with mounting, health checking and unmounting.

//! A network share, and mounting, checking and unmounting one.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::process::Command;

/// Options for NFS when none are given: `hard` so a server that goes away makes programs wait
/// instead of failing (which a scan could take for deleted files); the version is negotiated.
pub const DEFAULT_NFS_OPTIONS: &str = "hard";
const MOUNT_TIMEOUT: Duration = Duration::from_secs(40);
const CHECK_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Nfs,
    Smb,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Share {
    /// Mounted at `<shares dir>/<name>`.
    pub name: String,
    pub kind: Kind,
    pub server: String,
    /// NFS: the export (`/mnt/user/media`). SMB: the share, optionally with a folder (`media/tv`).
    pub path: String,
    #[serde(default)]
    pub options: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub domain: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub name: String,
    pub mounted: bool,
    pub source: String,
    pub error: Option<String>,
    pub total_bytes: Option<u64>,
    pub free_bytes: Option<u64>,
}

pub fn valid_name(n: &str) -> bool {
    let b = n.as_bytes();
    !b.is_empty() && b.len() <= 32 && b[0].is_ascii_alphanumeric() && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-' || *c == b'_')
}

impl Share {
    pub fn validate(&self) -> Result<(), String> {
        if !valid_name(&self.name) {
            return Err(format!("{:?} can't be a share name: use lowercase letters, digits, - and _", self.name));
        }
        let server = self.server.trim();
        if server.is_empty() || server.contains(|c: char| c.is_whitespace() || matches!(c, ',' | '/' | '\\' | '@')) {
            return Err(format!("{server:?} isn't a server name or address"));
        }
        let path = self.path.trim();
        match self.kind {
            Kind::Nfs if !path.starts_with('/') => return Err("an NFS export starts with /, e.g. /mnt/user/media".into()),
            Kind::Smb if path.trim_matches('/').is_empty() => return Err("say which share, e.g. media".into()),
            _ => {}
        }
        if path.split('/').any(|p| p == "..") {
            return Err("the path can't contain ..".into());
        }
        let fields = [&self.path, &self.options, &self.username, &self.password, &self.domain];
        if fields.iter().any(|f| f.contains(['\n', '\r', '\0'])) {
            return Err("line breaks aren't allowed".into());
        }
        if [&self.username, &self.domain].iter().any(|f| f.contains(',')) {
            return Err("the user name and domain can't contain commas".into());
        }
        Ok(())
    }

    /// What `mount` is given, and what /proc/mounts shows for it.
    pub fn source(&self) -> String {
        let server = self.server.trim();
        match self.kind {
            Kind::Nfs => format!("{server}:{}", trim_end_slash(self.path.trim())),
            Kind::Smb => format!("//{server}/{}", self.path.trim().trim_matches('/')),
        }
    }

    fn fs_types(&self) -> &'static [&'static str] {
        match self.kind {
            Kind::Nfs => &["nfs", "nfs4"],
            Kind::Smb => &["cifs", "smb3"],
        }
    }

    /// Changes in any of these need a remount.
    pub fn fingerprint(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    pub fn is_mounted_as(&self, m: &MountEntry) -> bool {
        self.fs_types().contains(&m.fs_type.as_str()) && trim_end_slash(&m.source) == trim_end_slash(&self.source())
    }
}

fn trim_end_slash(s: &str) -> &str {
    let t = s.trim_end_matches('/');
    if t.is_empty() || t.ends_with(':') { s } else { t }
}

// ------------------------------------------------------------------ mount table

#[derive(Debug, Clone)]
pub struct MountEntry {
    pub source: String,
    pub target: PathBuf,
    pub fs_type: String,
}

/// /proc/self/mounts escapes space, tab, newline and backslash as octal.
fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\\' {
            let oct: String = it.clone().take(3).collect();
            if oct.len() == 3
                && let Ok(n) = u8::from_str_radix(&oct, 8)
            {
                out.push(n as char);
                for _ in 0..3 {
                    it.next();
                }
                continue;
            }
        }
        out.push(c);
    }
    out
}

pub fn parse_mounts(text: &str) -> Vec<MountEntry> {
    text.lines()
        .filter_map(|l| {
            let mut f = l.split(' ');
            let (source, target, fs_type) = (f.next()?, f.next()?, f.next()?);
            Some(MountEntry { source: unescape(source), target: PathBuf::from(unescape(target)), fs_type: fs_type.to_string() })
        })
        .collect()
}

pub fn mounts() -> Vec<MountEntry> {
    parse_mounts(&std::fs::read_to_string("/proc/self/mounts").unwrap_or_default())
}

/// The mount at exactly `target` (the last one, if several are stacked there).
pub fn mount_at(target: &Path) -> Option<MountEntry> {
    mounts().into_iter().rev().find(|m| m.target == target)
}

// ------------------------------------------------------------------ mount / unmount / check

async fn run(mut cmd: Command) -> Result<(), String> {
    cmd.kill_on_drop(true).stdin(std::process::Stdio::null());
    let out = match tokio::time::timeout(MOUNT_TIMEOUT, cmd.output()).await {
        Err(_) => return Err(format!("no answer within {} seconds", MOUNT_TIMEOUT.as_secs())),
        Ok(Err(e)) => return Err(format!("couldn't run mount: {e}")),
        Ok(Ok(o)) => o,
    };
    if out.status.success() {
        return Ok(());
    }
    let msg = clean_error(&String::from_utf8_lossy(&out.stderr));
    Err(if msg.is_empty() { format!("mount failed ({})", out.status) } else { msg })
}

/// mount.nfs falls back to NFSv3 after a v4 failure and then also complains about locking
/// (rpc.statd), which buries the server's actual answer.
fn clean_error(stderr: &str) -> String {
    let lines: Vec<&str> = stderr.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let useful: Vec<&str> = lines.iter().copied().filter(|l| !l.contains("rpc.statd") && !l.contains("-o nolock")).collect();
    if useful.is_empty() { lines.join(" ") } else { useful.join(" ") }
}

pub struct Owner {
    pub uid: u32,
    pub gid: u32,
}

pub async fn mount(share: &Share, target: &Path, owner: &Owner, scratch: &Path) -> Result<(), String> {
    let mut cmd = Command::new("mount");
    let mut creds = None;
    match share.kind {
        Kind::Nfs => {
            let opts = if share.options.trim().is_empty() { DEFAULT_NFS_OPTIONS } else { share.options.trim() };
            cmd.args(["-t", "nfs", "-o", opts]);
        }
        Kind::Smb => {
            let mut opts = format!("uid={},gid={},forceuid,forcegid,file_mode=0664,dir_mode=0775", owner.uid, owner.gid);
            if share.username.trim().is_empty() {
                opts.push_str(",guest");
            } else {
                // A credentials file keeps the password out of the process list.
                let file = scratch.join(format!("cred-{:016x}", rand::random::<u64>()));
                let mut body = format!("username={}\npassword={}\n", share.username.trim(), share.password);
                if !share.domain.trim().is_empty() {
                    body.push_str(&format!("domain={}\n", share.domain.trim()));
                }
                write_private(&file, &body).map_err(|e| format!("couldn't write the credentials file: {e}"))?;
                opts.push_str(&format!(",credentials={}", file.display()));
                creds = Some(file);
            }
            if !share.options.trim().is_empty() {
                opts.push(',');
                opts.push_str(share.options.trim());
            }
            cmd.args(["-t", "cifs", "-o", &opts]);
        }
    }
    cmd.arg(share.source()).arg(target);
    let res = run(cmd).await;
    if let Some(f) = creds {
        let _ = std::fs::remove_file(f);
    }
    res
}

fn write_private(path: &Path, body: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?;
    f.write_all(body.as_bytes())
}

/// Detach the mount even if it's busy or the server is gone; open files keep working.
pub async fn unmount(target: &Path) -> Result<(), String> {
    let mut cmd = Command::new("umount");
    cmd.arg("-l").arg(target);
    run(cmd).await
}

/// Can the share be read? Returns (total, free) bytes. A stale handle, an I/O error or a server
/// that doesn't answer (a `hard` mount then blocks; the thread is given up on) all count as broken.
pub async fn check(target: &Path) -> Result<(u64, u64), String> {
    let t = target.to_path_buf();
    let job = tokio::task::spawn_blocking(move || -> Result<(u64, u64), String> {
        let mut rd = std::fs::read_dir(&t).map_err(|e| e.to_string())?;
        if let Some(Err(e)) = rd.next() {
            return Err(e.to_string());
        }
        space(&t).map_err(|e| e.to_string())
    });
    match tokio::time::timeout(CHECK_TIMEOUT, job).await {
        Err(_) => Err(format!("the server didn't answer within {} seconds", CHECK_TIMEOUT.as_secs())),
        Ok(Err(e)) => Err(e.to_string()),
        Ok(Ok(r)) => r,
    }
}

fn space(path: &Path) -> std::io::Result<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` is a valid NUL-terminated path and `st` a properly sized out-parameter.
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    let frag = st.f_frsize as u64;
    Ok((st.f_blocks as u64 * frag, st.f_bavail as u64 * frag))
}

/// Top-level entries of a freshly mounted share (for Test), folders first.
pub fn peek(target: &Path, max: usize) -> std::io::Result<(Vec<String>, usize)> {
    let mut names: Vec<(bool, String)> = std::fs::read_dir(target)?
        .filter_map(|e| e.ok())
        .map(|e| (!e.file_type().map(|t| t.is_dir()).unwrap_or(false), e.file_name().to_string_lossy().into_owned()))
        .filter(|(_, n)| !n.starts_with('.'))
        .collect();
    names.sort();
    let total = names.len();
    Ok((names.into_iter().take(max).map(|(_, n)| n).collect(), total))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn share(kind: Kind, server: &str, path: &str) -> Share {
        Share {
            name: "media".into(),
            kind,
            server: server.into(),
            path: path.into(),
            options: String::new(),
            username: String::new(),
            password: String::new(),
            domain: String::new(),
        }
    }

    #[test]
    fn names() {
        assert!(valid_name("media"));
        assert!(valid_name("nas-2_tv"));
        assert!(!valid_name(""));
        assert!(!valid_name("-x"));
        assert!(!valid_name("Media"));
        assert!(!valid_name("a/b"));
        assert!(!valid_name(".."));
    }

    #[test]
    fn sources_and_validation() {
        assert_eq!(share(Kind::Nfs, "192.168.1.10", "/mnt/user/media/").source(), "192.168.1.10:/mnt/user/media");
        assert_eq!(share(Kind::Nfs, "nas", "/").source(), "nas:/");
        assert_eq!(share(Kind::Smb, "nas", "/media/tv/").source(), "//nas/media/tv");
        assert!(share(Kind::Nfs, "nas", "media").validate().is_err());
        assert!(share(Kind::Nfs, "nas", "/a/../b").validate().is_err());
        assert!(share(Kind::Nfs, "nas,ro", "/x").validate().is_err());
        assert!(share(Kind::Smb, "nas", "/").validate().is_err());
        assert!(share(Kind::Smb, "nas", "media").validate().is_ok());
        let mut s = share(Kind::Smb, "nas", "media");
        s.password = "a\nb".into();
        assert!(s.validate().is_err());
    }

    #[test]
    fn mount_table() {
        let m = parse_mounts(
            "overlay / overlay rw 0 0\n192.168.1.10:/mnt/user/media /shares/media nfs4 rw,vers=4.1 0 0\n//nas/my\\040share /shares/a\\040b cifs rw 0 0\n",
        );
        assert_eq!(m.len(), 3);
        assert_eq!(m[2].source, "//nas/my share");
        assert_eq!(m[2].target, PathBuf::from("/shares/a b"));
        let s = share(Kind::Nfs, "192.168.1.10", "/mnt/user/media/");
        assert!(s.is_mounted_as(&m[1]));
        assert!(!share(Kind::Smb, "192.168.1.10", "/mnt/user/media").is_mounted_as(&m[1]));
    }
}
