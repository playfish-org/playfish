// crates/blofish-server/src/listenbrainz.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// ListenBrainz client for popular and new music shown in Discover.

//! What's popular and new in music, for Discover: ListenBrainz (MetaBrainz's listening stats,
//! the music counterpart of TMDB's trending lists). No key needed; everything carries
//! MusicBrainz ids, so albums found here can be requested as they are. Answers are kept a while:
//! the stats change daily at most.

use anyhow::Context;
use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const API: &str = "https://api.listenbrainz.org/1";
const USER_AGENT: &str = concat!("blofish/", env!("CARGO_PKG_VERSION"), " ( self-hosted media manager )");
const KEEP: Duration = Duration::from_secs(60 * 60);

/// An album on a Discover list.
#[derive(Debug, Clone, Serialize)]
pub struct TrendingAlbum {
    pub release_group_mbid: String,
    pub title: String,
    pub artist_name: String,
    /// The first credited artist (requests go to them).
    pub artist_mbid: String,
    pub cover_url: Option<String>,
    pub release_date: Option<String>,
    /// "Album", "EP", "Single" when ListenBrainz says (new releases only).
    pub album_type: Option<String>,
    pub tags: Vec<String>,
    pub listen_count: i64,
    /// Filled in by the caller: "available", "partial", "wanted", "requested" or null.
    pub status: Option<&'static str>,
}

#[derive(Deserialize)]
struct Envelope<T> {
    payload: T,
}

#[derive(Deserialize)]
struct Popular {
    #[serde(default)]
    release_groups: Vec<PopularGroup>,
}

#[derive(Deserialize)]
struct PopularGroup {
    #[serde(default)]
    artist_mbids: Vec<String>,
    artist_name: String,
    #[serde(default)]
    caa_id: Option<i64>,
    #[serde(default)]
    caa_release_mbid: Option<String>,
    #[serde(default)]
    listen_count: i64,
    #[serde(default)]
    release_group_mbid: Option<String>,
    release_group_name: String,
}

#[derive(Deserialize)]
struct Fresh {
    #[serde(default)]
    releases: Vec<FreshRelease>,
}

#[derive(Deserialize)]
struct FreshRelease {
    artist_credit_name: String,
    #[serde(default)]
    artist_mbids: Vec<String>,
    #[serde(default)]
    caa_id: Option<i64>,
    #[serde(default)]
    caa_release_mbid: Option<String>,
    #[serde(default)]
    listen_count: i64,
    #[serde(default)]
    release_date: Option<String>,
    #[serde(default)]
    release_group_mbid: Option<String>,
    #[serde(default)]
    release_group_primary_type: Option<String>,
    release_name: String,
    #[serde(default)]
    release_tags: Vec<String>,
}

fn cover(release: &Option<String>, caa_id: Option<i64>) -> Option<String> {
    match (release, caa_id) {
        (Some(r), Some(id)) => Some(format!("https://coverartarchive.org/release/{r}/{id}-250.jpg")),
        _ => None,
    }
}

static CACHE: Lazy<Mutex<HashMap<String, (Instant, Vec<TrendingAlbum>)>>> = Lazy::new(|| Mutex::new(HashMap::new()));

async fn get<T: serde::de::DeserializeOwned>(http: &reqwest::Client, path: &str) -> anyhow::Result<T> {
    let resp = http
        .get(format!("{API}{path}"))
        .header(reqwest::header::USER_AGENT, USER_AGENT)
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .context("ListenBrainz unreachable")?;
    if !resp.status().is_success() {
        anyhow::bail!("ListenBrainz returned {}", resp.status());
    }
    Ok(resp.json::<Envelope<T>>().await.context("ListenBrainz answered with something unexpected")?.payload)
}

async fn cached(key: String, load: impl std::future::Future<Output = anyhow::Result<Vec<TrendingAlbum>>>) -> anyhow::Result<Vec<TrendingAlbum>> {
    if let Some((at, list)) = CACHE.lock().unwrap().get(&key)
        && at.elapsed() < KEEP
    {
        return Ok(list.clone());
    }
    let list = load.await?;
    CACHE.lock().unwrap().insert(key, (Instant::now(), list.clone()));
    Ok(list)
}

/// The most played albums across ListenBrainz: `range` is week, month, year or all_time.
pub async fn popular(http: &reqwest::Client, range: &str) -> anyhow::Result<Vec<TrendingAlbum>> {
    let range = match range {
        "month" | "year" | "all_time" => range,
        _ => "week",
    };
    cached(format!("popular-{range}"), async move {
        let p: Popular = get(http, &format!("/stats/sitewide/release-groups?range={range}&count=150")).await?;
        let mut seen = HashSet::new();
        Ok(p.release_groups
            .into_iter()
            .filter_map(|g| {
                let rg = g.release_group_mbid.clone()?;
                let artist = g.artist_mbids.first()?.clone();
                seen.insert(rg.clone()).then(|| TrendingAlbum {
                    cover_url: cover(&g.caa_release_mbid, g.caa_id),
                    release_group_mbid: rg,
                    title: g.release_group_name,
                    artist_name: g.artist_name,
                    artist_mbid: artist,
                    release_date: None,
                    album_type: None,
                    tags: vec![],
                    listen_count: g.listen_count,
                    status: None,
                })
            })
            .collect())
    })
    .await
}

/// MusicBrainz's "Various Artists": compilations, which can't be requested as an artist.
const VARIOUS_ARTISTS: &str = "89ad4ac3-39f7-470e-963a-56509c546377";

#[derive(Deserialize)]
struct TopArtists {
    #[serde(default)]
    artists: Vec<TopArtist>,
}

#[derive(Deserialize)]
struct TopArtist {
    #[serde(default)]
    artist_mbid: Option<String>,
}

/// Albums and EPs out in the last `days` days by artists people listen to (this month's 1000
/// most played), the most played artists first. Thousands of albums come out each month and
/// ListenBrainz has no listens for them yet, so the artist is what tells them apart.
pub async fn new_releases(http: &reqwest::Client, days: u32) -> anyhow::Result<Vec<TrendingAlbum>> {
    let days = days.clamp(1, 90);
    cached(format!("new-{days}"), async move {
        let f: Fresh = get(http, &format!("/explore/fresh-releases/?days={days}&sort=release_date&past=true&future=false")).await?;
        let top: TopArtists = get(http, "/stats/sitewide/artists?range=month&count=1000").await?;
        let rank: HashMap<String, usize> = top.artists.into_iter().filter_map(|a| a.artist_mbid).enumerate().map(|(i, m)| (m, i)).collect();
        let mut seen = HashSet::new();
        let all: Vec<(Option<usize>, TrendingAlbum)> = f
            .releases
            .into_iter()
            .filter(|r| matches!(r.release_group_primary_type.as_deref(), Some("Album") | Some("EP")))
            .filter(|r| !r.artist_mbids.iter().any(|m| m == VARIOUS_ARTISTS))
            .filter_map(|r| {
                let rg = r.release_group_mbid.clone()?;
                let artist = r.artist_mbids.first()?.clone();
                let best = r.artist_mbids.iter().filter_map(|m| rank.get(m).copied()).min();
                seen.insert(rg.clone()).then(|| {
                    (
                        best,
                        TrendingAlbum {
                            cover_url: cover(&r.caa_release_mbid, r.caa_id),
                            release_group_mbid: rg,
                            title: r.release_name,
                            artist_name: r.artist_credit_name,
                            artist_mbid: artist,
                            release_date: r.release_date,
                            album_type: r.release_group_primary_type,
                            tags: r.release_tags.into_iter().take(3).collect(),
                            listen_count: r.listen_count,
                            status: None,
                        },
                    )
                })
            })
            .collect();
        Ok(pick_new(all))
    })
    .await
}

/// Known artists' releases first (most played artist first, then newest); only when there are
/// hardly any of those, the newest others with a cover.
fn pick_new(mut all: Vec<(Option<usize>, TrendingAlbum)>) -> Vec<TrendingAlbum> {
    all.sort_by(|a, b| match (a.0, b.0) {
        (Some(x), Some(y)) => x.cmp(&y).then(b.1.release_date.cmp(&a.1.release_date)),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => b.1.release_date.cmp(&a.1.release_date),
    });
    let known = all.iter().filter(|(r, _)| r.is_some()).count();
    all.into_iter().filter(|(r, a)| r.is_some() || (known < 24 && a.cover_url.is_some())).map(|(_, a)| a).take(150).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_popular() {
        let json = r#"{"payload":{"release_groups":[
            {"artist_mbids":["a1"],"artist_name":"BTS","caa_id":4,"caa_release_mbid":"r1","listen_count":9,"release_group_mbid":"g1","release_group_name":"ARIRANG"},
            {"artist_mbids":["a1"],"artist_name":"BTS","caa_id":5,"caa_release_mbid":"r2","listen_count":8,"release_group_mbid":"g1","release_group_name":"ARIRANG"},
            {"artist_mbids":[],"artist_name":"X","caa_id":null,"caa_release_mbid":null,"listen_count":7,"release_group_mbid":null,"release_group_name":"Y"}]}}"#;
        let p: Envelope<Popular> = serde_json::from_str(json).unwrap();
        assert_eq!(p.payload.release_groups.len(), 3);
        assert_eq!(cover(&Some("r1".into()), Some(4)).as_deref(), Some("https://coverartarchive.org/release/r1/4-250.jpg"));
        assert_eq!(cover(&None, Some(4)), None);
    }

    #[test]
    fn known_artists_first() {
        let a = |title: &str, date: &str, cover: bool| TrendingAlbum {
            release_group_mbid: title.into(),
            title: title.into(),
            artist_name: String::new(),
            artist_mbid: String::new(),
            cover_url: cover.then(|| "c".into()),
            release_date: Some(date.into()),
            album_type: None,
            tags: vec![],
            listen_count: 0,
            status: None,
        };
        let titles = |v: Vec<TrendingAlbum>| v.into_iter().map(|a| a.title).collect::<Vec<_>>();
        let list = vec![
            (None, a("obscure", "2026-12-20", true)),
            (Some(5), a("b", "2026-12-01", true)),
            (Some(1), a("a-old", "2026-11-01", false)),
            (Some(1), a("a-new", "2026-12-10", true)),
        ];
        // Few known releases: the newest others with a cover follow them.
        assert_eq!(titles(pick_new(list)), vec!["a-new", "a-old", "b", "obscure"]);
        let many: Vec<_> = (0..30).map(|i| (Some(i), a(&format!("k{i}"), "2026-12-01", true))).chain([(None, a("obscure", "2026-12-20", true))]).collect();
        assert!(!titles(pick_new(many)).contains(&"obscure".to_string()));
    }
}
