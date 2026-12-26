// apps/playfish-server/src/playing.rs
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Tracks who is watching what and lets admins stop streams.

//! Who is watching what, for the Now playing page: a stream starts when the player asks how to
//! play something, and stays listed while the player reports its position (every few seconds).
//! An admin can stop a stream: its conversion ends, its files are refused for a minute, and the
//! player is told when it next reports.

use crate::error::AppError;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// A stream that hasn't reported for this long has ended.
const GONE_AFTER: Duration = Duration::from_secs(45);
/// A stopped stream's files are refused for this long.
const STOPPED_FOR: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Serialize)]
pub struct Stream {
    /// "user:kind:id".
    pub key: String,
    pub user_id: i64,
    pub username: String,
    pub kind: String,
    pub item_id: i64,
    pub title: String,
    pub subtitle: String,
    pub poster_url: Option<String>,
    pub position: f64,
    pub duration: f64,
    pub paused: bool,
    /// direct | repackage | convert
    pub mode: String,
    /// What's being done, e.g. "Converting video HEVC → H.264 (on the NVIDIA GPU)".
    pub summary: String,
    pub session: Option<String>,
    /// "Chrome on macOS".
    pub client: String,
    pub address: String,
    pub started_at: String,
    #[serde(skip)]
    seen: Option<Instant>,
}

#[derive(Default)]
pub struct Playing {
    streams: Mutex<HashMap<String, Stream>>,
    stopped: Mutex<HashMap<String, (Instant, String)>>,
}

pub fn key(user_id: i64, kind: &str, id: i64) -> String {
    format!("{user_id}:{kind}:{id}")
}

/// What started playing.
pub struct Start {
    pub user_id: i64,
    pub username: String,
    pub kind: String,
    pub item_id: i64,
    pub position: f64,
    pub duration: f64,
    pub mode: &'static str,
    pub summary: String,
    pub session: Option<String>,
    pub client: String,
    pub address: String,
}

impl Playing {
    pub fn start(&self, s: Start) {
        let k = key(s.user_id, &s.kind, s.item_id);
        self.stopped.lock().unwrap().remove(&k);
        let mut map = self.streams.lock().unwrap();
        let old = map.remove(&k);
        map.insert(
            k.clone(),
            Stream {
                key: k,
                title: old.as_ref().map(|o| o.title.clone()).unwrap_or_default(),
                subtitle: old.as_ref().map(|o| o.subtitle.clone()).unwrap_or_default(),
                poster_url: old.as_ref().and_then(|o| o.poster_url.clone()),
                started_at: old.as_ref().map(|o| o.started_at.clone()).unwrap_or_else(crate::db::now),
                user_id: s.user_id,
                username: s.username,
                kind: s.kind,
                item_id: s.item_id,
                position: s.position,
                duration: s.duration,
                paused: false,
                mode: s.mode.into(),
                summary: s.summary,
                session: s.session,
                client: s.client,
                address: s.address,
                seen: Some(Instant::now()),
            },
        );
    }

    /// The player's report. Returns why the stream was stopped, if an admin stopped it.
    #[allow(clippy::too_many_arguments)]
    pub fn report(
        &self,
        user_id: i64,
        username: &str,
        kind: &str,
        item_id: i64,
        position: f64,
        duration: f64,
        paused: bool,
        title: &str,
        subtitle: &str,
        poster_url: Option<&str>,
    ) -> Option<String> {
        let k = key(user_id, kind, item_id);
        if let Some((_, why)) = self.stopped.lock().unwrap().get(&k) {
            return Some(why.clone());
        }
        let mut map = self.streams.lock().unwrap();
        let st = map.entry(k.clone()).or_insert_with(|| Stream {
            key: k,
            user_id,
            username: username.into(),
            kind: kind.into(),
            item_id,
            title: String::new(),
            subtitle: String::new(),
            poster_url: None,
            position,
            duration,
            paused,
            mode: "direct".into(),
            summary: String::new(),
            session: None,
            client: String::new(),
            address: String::new(),
            started_at: crate::db::now(),
            seen: None,
        });
        st.position = position;
        st.duration = duration;
        st.paused = paused;
        st.title = title.into();
        st.subtitle = subtitle.into();
        st.poster_url = poster_url.map(String::from);
        st.seen = Some(Instant::now());
        None
    }

    /// What's playing now (streams that stopped reporting are dropped).
    pub fn list(&self) -> Vec<Stream> {
        let mut map = self.streams.lock().unwrap();
        map.retain(|_, s| s.seen.is_some_and(|t| t.elapsed() < GONE_AFTER));
        let mut all: Vec<Stream> = map.values().cloned().collect();
        all.sort_by(|a, b| a.started_at.cmp(&b.started_at));
        all
    }

    /// Stops a stream; returns it (for its conversion to be stopped too).
    pub fn stop(&self, key: &str, why: &str) -> Option<Stream> {
        let s = self.streams.lock().unwrap().remove(key);
        let mut stopped = self.stopped.lock().unwrap();
        stopped.retain(|_, (t, _)| t.elapsed() < STOPPED_FOR);
        stopped.insert(key.to_string(), (Instant::now(), why.to_string()));
        s
    }

    /// Refuses a stopped stream's files for a while.
    pub fn check_not_stopped(&self, user_id: i64, kind: &str, item_id: i64) -> Result<(), AppError> {
        let k = key(user_id, kind, item_id);
        let mut stopped = self.stopped.lock().unwrap();
        match stopped.get(&k) {
            Some((t, why)) if t.elapsed() < STOPPED_FOR => Err(AppError::Stopped(why.clone())),
            Some(_) => {
                stopped.remove(&k);
                Ok(())
            }
            None => Ok(()),
        }
    }
}

/// "Chrome on macOS" from a User-Agent.
pub fn client_name(ua: &str) -> String {
    // Playfish's own TV apps.
    if ua.contains("PlayfishTV/") {
        return "Playfish on Android TV".into();
    }
    if ua.starts_with("Playfish/") && ua.contains("Apple TV") {
        return "Playfish on Apple TV".into();
    }
    let browser = if ua.contains("Edg/") {
        "Edge"
    } else if ua.contains("Firefox/") {
        "Firefox"
    } else if ua.contains("Chrome/") || ua.contains("CriOS/") {
        "Chrome"
    } else if ua.contains("Safari/") {
        "Safari"
    } else {
        "A browser"
    };
    let os = if ua.contains("iPhone") {
        "iPhone"
    } else if ua.contains("iPad") {
        "iPad"
    } else if ua.contains("Android") {
        "Android"
    } else if ua.contains("Mac OS X") || ua.contains("Macintosh") {
        "macOS"
    } else if ua.contains("Windows") {
        "Windows"
    } else if ua.contains("CrOS") {
        "ChromeOS"
    } else if ua.contains("Linux") {
        "Linux"
    } else {
        ""
    };
    if os.is_empty() { browser.into() } else { format!("{browser} on {os}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start(p: &Playing) {
        p.start(Start {
            user_id: 2,
            username: "kid".into(),
            kind: "movie".into(),
            item_id: 7,
            position: 0.0,
            duration: 100.0,
            mode: "convert",
            summary: "Converting".into(),
            session: Some("abc".into()),
            client: "Chrome on macOS".into(),
            address: "10.0.0.5".into(),
        });
    }

    #[test]
    fn streams() {
        let p = Playing::default();
        start(&p);
        assert_eq!(p.report(2, "kid", "movie", 7, 12.0, 100.0, false, "Movie", "2009", None), None);
        let l = p.list();
        assert_eq!((l.len(), l[0].position, l[0].mode.as_str(), l[0].title.as_str()), (1, 12.0, "convert", "Movie"));
        let s = p.stop(&key(2, "movie", 7), "Stopped by michael").unwrap();
        assert_eq!(s.session.as_deref(), Some("abc"));
        assert!(p.list().is_empty());
        assert!(p.check_not_stopped(2, "movie", 7).is_err());
        assert_eq!(p.report(2, "kid", "movie", 7, 13.0, 100.0, false, "", "", None).as_deref(), Some("Stopped by michael"));
        // Starting it again is allowed.
        start(&p);
        assert!(p.check_not_stopped(2, "movie", 7).is_ok());
    }

    #[test]
    fn clients() {
        assert_eq!(
            client_name("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Safari/537.36"),
            "Chrome on macOS"
        );
        assert_eq!(
            client_name(
                "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1"
            ),
            "Safari on iPhone"
        );
        assert_eq!(client_name("Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:133.0) Gecko/20100101 Firefox/133.0"), "Firefox on Windows");
        assert_eq!(
            client_name("Mozilla/5.0 (Linux; Android 14; wv) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0 Mobile Safari/537.36 PlayfishTV/0.1.0"),
            "Playfish on Android TV"
        );
        assert_eq!(client_name("Playfish/0.1.0 (Apple TV; tvOS 26.0)"), "Playfish on Apple TV");
    }
}
