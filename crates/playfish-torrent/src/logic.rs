// crates/playfish-torrent/src/logic.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Pure decision logic for the torrent daemon, free of librqbit types for testing.

//! Pure decision logic, kept free of librqbit types so it can be unit tested.

use std::path::{Component, Path};

use torrent_api::TorrentState;

/// What the engine (or our own magnet resolver) says about a torrent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineKind {
    /// Magnet link whose metadata is still being fetched by us.
    ResolvingMetadata,
    /// Magnet link that was paused before its metadata arrived.
    MetadataPaused,
    /// Magnet resolution failed.
    MetadataError,
    /// librqbit is checking existing data.
    Initializing,
    Live,
    Paused,
    Error,
}

/// Map an engine state to the API state.
///
/// `seeding_goal_reached` is our own flag, set when the seeding-limit task stopped the torrent;
/// a finished torrent paused for that reason is `Completed`, one paused by the user is `Paused`.
pub fn map_state(kind: EngineKind, finished: bool, seeding_goal_reached: bool) -> TorrentState {
    match kind {
        EngineKind::ResolvingMetadata => TorrentState::Metadata,
        EngineKind::MetadataPaused => TorrentState::Paused,
        EngineKind::MetadataError | EngineKind::Error => TorrentState::Error,
        EngineKind::Initializing => TorrentState::Checking,
        EngineKind::Live if finished => TorrentState::Seeding,
        EngineKind::Live => TorrentState::Downloading,
        EngineKind::Paused if finished && seeding_goal_reached => TorrentState::Completed,
        EngineKind::Paused => TorrentState::Paused,
    }
}

/// Should a seeding torrent be stopped because it reached its ratio or seed-time goal?
pub fn seeding_goal_reached(ratio: f64, completed_at: Option<i64>, now: i64, ratio_limit: Option<f64>, seed_time_limit_minutes: Option<u64>) -> bool {
    if let Some(limit) = ratio_limit
        && ratio >= limit
    {
        return true;
    }
    if let (Some(minutes), Some(done)) = (seed_time_limit_minutes, completed_at) {
        let seeded = now.saturating_sub(done).max(0) as u64;
        if seeded >= minutes.saturating_mul(60) {
            return true;
        }
    }
    false
}

/// uploaded / total_size, 0 when the size is unknown.
pub fn ratio(uploaded: u64, total_size: u64) -> f64 {
    if total_size == 0 { 0.0 } else { uploaded as f64 / total_size as f64 }
}

pub fn progress(have: u64, total: u64, finished: bool) -> f64 {
    if total == 0 {
        return if finished { 1.0 } else { 0.0 };
    }
    (have as f64 / total as f64).clamp(0.0, 1.0)
}

/// Seconds until done at the current rate; None when finished or stalled.
pub fn eta(have: u64, total: u64, rate: u64, finished: bool) -> Option<u64> {
    if finished || rate == 0 || total == 0 || have >= total {
        return None;
    }
    Some((total - have).div_ceil(rate))
}

/// Constant-time token comparison (length is not hidden).
pub fn token_matches(expected: &str, given: &str) -> bool {
    use subtle::ConstantTimeEq;
    expected.as_bytes().ct_eq(given.as_bytes()).into()
}

/// Extract the token from an `Authorization: Bearer <token>` header value.
pub fn bearer_token(header: &str) -> Option<&str> {
    let (scheme, rest) = header.trim().split_once(' ')?;
    scheme.eq_ignore_ascii_case("bearer").then(|| rest.trim())
}

/// Normalise and validate an info hash path parameter (40 hex chars, returned lowercase).
pub fn parse_info_hash(s: &str) -> Option<String> {
    (s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())).then(|| s.to_ascii_lowercase())
}

/// A category becomes a directory name, so it must be one plain path component.
pub fn valid_category(c: &str) -> bool {
    !c.is_empty() && c.len() <= 128 && !c.contains(['/', '\\', '\0']) && is_single_component(c)
}

/// True when `name` is exactly one normal path component (no `..`, no separators).
pub fn is_single_component(name: &str) -> bool {
    let mut comps = Path::new(name).components();
    matches!((comps.next(), comps.next()), (Some(Component::Normal(_)), None)) && !name.contains('/')
}

/// Join path components with `/` for the API.
pub fn slash_path<'a>(parts: impl IntoIterator<Item = &'a str>) -> String {
    parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join("/")
}

/// Upload accounting. librqbit's uploaded counter starts at 0 every time a torrent goes live,
/// so we keep a running base and fold the live counter into it whenever it resets.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UploadCounter {
    #[serde(default)]
    pub base: u64,
    #[serde(default)]
    pub live: u64,
}

impl UploadCounter {
    /// Record the current live counter (None when not live). Returns the total.
    pub fn observe(&mut self, live_value: Option<u64>) -> u64 {
        if let Some(v) = live_value {
            if v < self.live {
                self.base += self.live;
            }
            self.live = v;
        }
        self.total()
    }

    /// The live session ended (pause, restart): move its count into the base.
    pub fn fold(&mut self) {
        self.base += self.live;
        self.live = 0;
    }

    pub fn total(&self) -> u64 {
        self.base + self.live
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_mapping() {
        use EngineKind::*;
        assert_eq!(map_state(ResolvingMetadata, false, false), TorrentState::Metadata);
        assert_eq!(map_state(MetadataPaused, false, false), TorrentState::Paused);
        assert_eq!(map_state(MetadataError, false, false), TorrentState::Error);
        assert_eq!(map_state(Initializing, false, false), TorrentState::Checking);
        assert_eq!(map_state(Live, false, false), TorrentState::Downloading);
        assert_eq!(map_state(Live, true, false), TorrentState::Seeding);
        // A resumed torrent that had reached its goal is seeding again.
        assert_eq!(map_state(Live, true, true), TorrentState::Seeding);
        assert_eq!(map_state(Paused, false, false), TorrentState::Paused);
        assert_eq!(map_state(Paused, true, false), TorrentState::Paused);
        assert_eq!(map_state(Paused, true, true), TorrentState::Completed);
        // Not finished: never Completed even if the flag is stale.
        assert_eq!(map_state(Paused, false, true), TorrentState::Paused);
        assert_eq!(map_state(Error, true, true), TorrentState::Error);
    }

    #[test]
    fn seeding_limits() {
        let now = 1_000_000;
        assert!(!seeding_goal_reached(5.0, Some(0), now, None, None));
        assert!(seeding_goal_reached(1.0, Some(now), now, Some(1.0), None));
        assert!(!seeding_goal_reached(0.99, Some(now), now, Some(1.0), None));
        assert!(seeding_goal_reached(0.0, Some(now), now, Some(0.0), None));
        assert!(!seeding_goal_reached(0.0, Some(now - 59 * 60), now, None, Some(60)));
        assert!(seeding_goal_reached(0.0, Some(now - 60 * 60), now, None, Some(60)));
        // Seed time needs a completion time.
        assert!(!seeding_goal_reached(0.0, None, now, None, Some(0)));
        // Either limit is enough.
        assert!(seeding_goal_reached(2.0, Some(now), now, Some(2.0), Some(10_000)));
        // Clock skew (completed in the future) does not underflow.
        assert!(!seeding_goal_reached(0.0, Some(now + 100), now, None, Some(1)));
    }

    #[test]
    fn auth_compare() {
        assert!(token_matches("secret", "secret"));
        assert!(!token_matches("secret", "secreT"));
        assert!(!token_matches("secret", "secret2"));
        assert!(!token_matches("secret", ""));
        assert_eq!(bearer_token("Bearer abc"), Some("abc"));
        assert_eq!(bearer_token("bearer  abc "), Some("abc"));
        assert_eq!(bearer_token("Basic abc"), None);
        assert_eq!(bearer_token("abc"), None);
    }

    #[test]
    fn numbers() {
        assert_eq!(ratio(50, 100), 0.5);
        assert_eq!(ratio(50, 0), 0.0);
        assert_eq!(progress(0, 0, true), 1.0);
        assert_eq!(progress(25, 100, false), 0.25);
        assert_eq!(eta(0, 100, 10, false), Some(10));
        assert_eq!(eta(0, 101, 10, false), Some(11));
        assert_eq!(eta(0, 100, 0, false), None);
        assert_eq!(eta(100, 100, 10, true), None);
    }

    #[test]
    fn validation() {
        let h = "AABBCCDDEEFF00112233445566778899AABBCCDD";
        assert_eq!(parse_info_hash(h).unwrap(), h.to_lowercase());
        assert!(parse_info_hash("xyz").is_none());
        assert!(parse_info_hash(&"g".repeat(40)).is_none());
        assert!(valid_category("movies"));
        assert!(valid_category("tv-sonarr"));
        assert!(!valid_category(""));
        assert!(!valid_category(".."));
        assert!(!valid_category("."));
        assert!(!valid_category("a/b"));
        assert!(!valid_category("/abs"));
        assert_eq!(slash_path(["a", "b", "c.mkv"]), "a/b/c.mkv");
    }

    #[test]
    fn upload_counter() {
        let mut c = UploadCounter::default();
        assert_eq!(c.observe(Some(10)), 10);
        assert_eq!(c.observe(Some(30)), 30);
        assert_eq!(c.observe(None), 30);
        c.fold();
        assert_eq!(c.total(), 30);
        // New live session starts from zero.
        assert_eq!(c.observe(Some(5)), 35);
        // Counter reset without an explicit fold (e.g. engine restarted the torrent).
        assert_eq!(c.observe(Some(2)), 37);
    }
}
