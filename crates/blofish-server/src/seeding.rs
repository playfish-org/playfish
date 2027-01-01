// crates/blofish-server/src/seeding.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Removes imported torrents and their files once seeding limits are reached.

//! Stop seeding: once an imported download reaches a seeding limit (ratio, time seeded or amount
//! uploaded, from Settings), remove its torrent and delete the downloaded files. The library copy
//! stays. Only torrents Blofish grabbed and imported are touched: anything else (added by hand, still
//! downloading, import failed) is left alone, since deleting it could lose the only copy.

use crate::downloads::DownloadRow;
use crate::history;
use crate::settings::Settings;
use crate::state::AppState;
use std::collections::HashMap;
use torrent_api::TorrentInfo;

const GB: f64 = 1_000_000_000.0;

/// Which limit a torrent has reached, if any.
pub fn limit_reached(s: &Settings, ratio: f64, uploaded: u64, seeded_secs: i64) -> Option<String> {
    if let Some(r) = s.seed_ratio_limit
        && ratio >= r
    {
        return Some(format!("ratio {ratio:.2} reached the {r} limit"));
    }
    if let Some(h) = s.seed_time_limit_hours
        && seeded_secs >= i64::from(h) * 3600
    {
        return Some(format!("seeded for {} (limit {h} h)", hours(seeded_secs)));
    }
    if let Some(gb) = s.seed_upload_limit_gb
        && uploaded as f64 >= gb * GB
    {
        return Some(format!("uploaded {:.1} GB (limit {gb} GB)", uploaded as f64 / GB));
    }
    None
}

fn hours(secs: i64) -> String {
    let h = secs / 3600;
    if h >= 48 { format!("{} days", h / 24) } else { format!("{h} h") }
}

/// How far a torrent is towards the nearest seeding limit (0..1) and what that limit is,
/// e.g. (0.42, "ratio 0.84 of 2"). None without limits.
pub fn progress(s: &Settings, ratio: f64, uploaded: u64, seeded_secs: i64) -> Option<(f64, String)> {
    let mut best: Option<(f64, String)> = None;
    let mut consider = |p: f64, text: String| {
        if best.as_ref().is_none_or(|(b, _)| p > *b) {
            best = Some((p.clamp(0.0, 1.0), text));
        }
    };
    if let Some(r) = s.seed_ratio_limit.filter(|r| *r > 0.0) {
        consider(ratio / r, format!("ratio {ratio:.2} of {r}"));
    }
    if let Some(h) = s.seed_time_limit_hours.filter(|h| *h > 0) {
        let limit = i64::from(h) * 3600;
        consider(seeded_secs as f64 / limit as f64, format!("{} of {}", hours(seeded_secs.max(0)), hours(limit)));
    }
    if let Some(gb) = s.seed_upload_limit_gb.filter(|g| *g > 0.0) {
        consider(uploaded as f64 / (gb * GB), format!("{:.1} GB of {gb} GB uploaded", uploaded as f64 / GB));
    }
    best
}

pub fn has_limits(s: &Settings) -> bool {
    s.seed_ratio_limit.is_some() || s.seed_time_limit_hours.is_some() || s.seed_upload_limit_gb.is_some()
}

/// One pass of the seeding task.
pub async fn run(state: &AppState) -> anyhow::Result<String> {
    let s = state.settings().await;
    if !has_limits(&s) {
        return Ok("no seeding limits set".into());
    }
    let rows: Vec<DownloadRow> = sqlx::query_as("SELECT * FROM downloads ORDER BY id").fetch_all(&state.db).await?;
    let mut by_hash: HashMap<&str, Vec<&DownloadRow>> = HashMap::new();
    for r in &rows {
        by_hash.entry(r.info_hash.as_str()).or_default().push(r);
    }
    let roots: Vec<String> = sqlx::query_scalar("SELECT path FROM root_folders").fetch_all(&state.db).await?;
    let client = state.torrent().await;
    let now = chrono::Utc::now().timestamp();
    let (mut removed, mut seeding) = (0, 0);
    for t in client.list(None).await? {
        let Some(dls) = by_hash.get(t.info_hash.as_str()) else { continue }; // not Blofish's
        if !removable(&t, dls, &roots) {
            continue;
        }
        let since = t.completed_at.unwrap_or(t.added_at);
        let Some(reason) = limit_reached(&s, t.ratio, t.uploaded, now - since) else {
            seeding += 1;
            continue;
        };
        if let Err(e) = client.remove(&t.info_hash, true).await {
            tracing::warn!(torrent = %t.name, "removing seeded torrent failed: {e}");
            continue;
        }
        removed += 1;
        tracing::info!(torrent = %t.name, "seeding done ({reason}); torrent and files removed");
        let dl = dls[0];
        history::add(
            &state.db,
            history::Entry {
                event: "seeded",
                media_type: Some(&dl.media_type),
                movie_id: dl.movie_id,
                series_id: dl.series_id,
                episode_id: None,
                title: crate::downloads::media_title(state, dl).await,
                message: format!("{}: {reason}; torrent removed and downloaded files deleted", t.name),
            },
        )
        .await;
    }
    Ok(format!("removed {removed}, {seeding} still seeding"))
}

/// Finished, imported (and nothing for it still in progress), and its files aren't in the library.
fn removable(t: &TorrentInfo, dls: &[&DownloadRow], roots: &[String]) -> bool {
    t.is_finished()
        && dls.iter().any(|d| d.status == "imported")
        && !dls.iter().any(|d| matches!(d.status.as_str(), "queued" | "downloading" | "importing"))
        && !roots.iter().any(|r| inside(&t.content_path, r) || inside(r, &t.content_path))
}

fn inside(path: &str, dir: &str) -> bool {
    let dir = dir.trim_end_matches('/');
    path == dir || path.starts_with(&format!("{dir}/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_picks_the_nearest_limit() {
        let s = Settings { seed_ratio_limit: Some(2.0), seed_time_limit_hours: Some(168), seed_upload_limit_gb: None, ..Settings::default() };
        let (p, t) = progress(&s, 0.5, 0, 6 * 24 * 3600).unwrap();
        assert!((p - 6.0 / 7.0).abs() < 1e-9);
        assert_eq!(t, "6 days of 7 days");
        let (p, t) = progress(&s, 1.9, 0, 3600).unwrap();
        assert!((p - 0.95).abs() < 1e-9);
        assert_eq!(t, "ratio 1.90 of 2");
        let none = Settings { seed_ratio_limit: None, seed_time_limit_hours: None, seed_upload_limit_gb: None, ..Settings::default() };
        assert!(progress(&none, 5.0, 0, 0).is_none());
    }

    #[test]
    fn limits() {
        let mut s = Settings { seed_ratio_limit: None, seed_time_limit_hours: None, seed_upload_limit_gb: None, ..Settings::default() };
        assert!(!has_limits(&s));
        assert_eq!(limit_reached(&s, 50.0, u64::MAX, i64::MAX), None, "no limits: seed forever");
        s.seed_ratio_limit = Some(2.0);
        s.seed_time_limit_hours = Some(24 * 14);
        s.seed_upload_limit_gb = Some(50.0);
        assert_eq!(limit_reached(&s, 1.5, 10_000_000_000, 3600), None);
        assert!(limit_reached(&s, 2.0, 0, 0).unwrap().contains("ratio"));
        assert!(limit_reached(&s, 0.1, 0, 14 * 86400).unwrap().contains("14 days"));
        assert!(limit_reached(&s, 0.1, 50_000_000_000, 0).unwrap().contains("50.0 GB"));
    }

    #[test]
    fn never_inside_the_library() {
        assert!(inside("/data/Video/Movies/X/x.mkv", "/data/Video/Movies/"));
        assert!(inside("/data/Video", "/data"));
        assert!(!inside("/data/torrents/movies/X", "/data/Video/Movies"));
        assert!(!inside("/data/Video/Movies2/X", "/data/Video/Movies"));
    }
}
