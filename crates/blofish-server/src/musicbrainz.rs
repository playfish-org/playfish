// crates/blofish-server/src/musicbrainz.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Music metadata client: MusicBrainz, Cover Art Archive and Wikipedia via Wikidata.

//! Music metadata: MusicBrainz (artists, albums and their track lists), the Cover Art Archive
//! (album covers) and Wikipedia via Wikidata (artist photos and biographies).
//!
//! MusicBrainz allows one request a second per client and answers 503 when it's busy, so every
//! request goes through one gate and is retried with a growing pause.

use anyhow::{Context, anyhow, bail};
use once_cell::sync::Lazy;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::{Duration, Instant};

const MB: &str = "https://musicbrainz.org/ws/2";
/// MusicBrainz throttles clients that don't name themselves.
const USER_AGENT: &str = concat!("blofish/", env!("CARGO_PKG_VERSION"), " ( self-hosted media manager )");
const SPACING: Duration = Duration::from_millis(1100);
/// MusicBrainz search returns the first 500 results at most.
const SEARCH_DEPTH: usize = 500;
/// In the error when MusicBrainz couldn't be reached or stayed busy: worth trying again later.
pub const BUSY: &str = "MusicBrainz may be busy";

static GATE: tokio::sync::Mutex<Option<Instant>> = tokio::sync::Mutex::const_new(None);

#[derive(Clone)]
pub struct MusicBrainz {
    http: reqwest::Client,
}

// ------------------------------------------------------------------ MusicBrainz types

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct LifeSpan {
    #[serde(default)]
    pub begin: Option<String>,
    #[serde(default)]
    pub end: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ArtistHit {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub disambiguation: String,
    #[serde(rename = "type", default)]
    pub artist_type: Option<String>,
    #[serde(default)]
    pub country: Option<String>,
    #[serde(default)]
    pub score: i64,
    #[serde(rename = "life-span", default)]
    pub life_span: Option<LifeSpan>,
}

#[derive(Debug, Clone, Deserialize)]
struct ArtistSearch {
    #[serde(default)]
    artists: Vec<ArtistHit>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Genre {
    pub name: String,
    #[serde(default)]
    pub count: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Relation {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub url: Option<RelationUrl>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RelationUrl {
    pub resource: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ArtistDetails {
    pub id: String,
    pub name: String,
    #[serde(rename = "sort-name", default)]
    pub sort_name: String,
    #[serde(default)]
    pub disambiguation: String,
    #[serde(rename = "type", default)]
    pub artist_type: Option<String>,
    #[serde(default)]
    pub country: Option<String>,
    #[serde(default)]
    pub genres: Vec<Genre>,
    #[serde(default)]
    pub relations: Vec<Relation>,
}

impl ArtistDetails {
    /// Genre names, most voted first (at most eight).
    pub fn genre_names(&self) -> Vec<String> {
        let mut g = self.genres.clone();
        g.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
        g.into_iter().take(8).map(|g| g.name).collect()
    }

    fn wikidata_id(&self) -> Option<String> {
        self.relations
            .iter()
            .filter(|r| r.kind == "wikidata")
            .filter_map(|r| r.url.as_ref())
            .find_map(|u| u.resource.rsplit('/').next().filter(|q| q.starts_with('Q')).map(String::from))
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct ReleaseGroup {
    pub id: String,
    pub title: String,
    #[serde(rename = "primary-type", default)]
    pub primary_type: Option<String>,
    #[serde(rename = "secondary-types", default)]
    pub secondary_types: Vec<String>,
    #[serde(rename = "first-release-date", default)]
    pub first_release_date: Option<String>,
    #[serde(default)]
    pub disambiguation: String,
}

#[derive(Debug, Clone, Deserialize)]
struct ReleaseGroupSearch {
    #[serde(default)]
    count: i64,
    #[serde(rename = "release-groups", default)]
    release_groups: Vec<ReleaseGroup>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Release {
    pub id: String,
    /// Present when asked for (inc=release-groups).
    #[serde(rename = "release-group", default)]
    pub release_group: Option<GroupRef>,
    #[serde(default)]
    pub date: Option<String>,
    #[serde(default)]
    pub country: Option<String>,
    #[serde(default)]
    pub media: Vec<Medium>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Medium {
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub tracks: Vec<MbTrack>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MbTrack {
    pub position: i64,
    pub title: String,
    #[serde(default)]
    pub length: Option<i64>,
    #[serde(default)]
    pub recording: Option<Recording>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Recording {
    pub id: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GroupRef {
    pub id: String,
}

#[derive(Debug, Clone, Deserialize)]
struct ReleaseBrowse {
    #[serde(default)]
    releases: Vec<Release>,
    #[serde(rename = "release-count", default)]
    release_count: usize,
}

/// A track of the release an album uses.
#[derive(Debug, Clone, PartialEq)]
pub struct TrackInfo {
    pub disc: i64,
    pub number: i64,
    pub title: String,
    pub mbid: Option<String>,
    pub duration_ms: Option<i64>,
}

/// From Wikipedia: a short biography and a photo.
#[derive(Debug, Clone, Default)]
pub struct Bio {
    pub overview: String,
    pub image_url: Option<String>,
    pub backdrop_url: Option<String>,
}

// ------------------------------------------------------------------ client

impl MusicBrainz {
    pub fn new(http: reqwest::Client) -> Self {
        MusicBrainz { http }
    }

    async fn get<T: serde::de::DeserializeOwned>(&self, path: &str, query: &[(&str, String)]) -> anyhow::Result<T> {
        let url = format!("{MB}{path}");
        let mut last_error = String::new();
        for attempt in 0..10u32 {
            {
                let mut last = GATE.lock().await;
                if let Some(t) = *last {
                    let since = t.elapsed();
                    if since < SPACING {
                        tokio::time::sleep(SPACING - since).await;
                    }
                }
                *last = Some(Instant::now());
            }
            let resp = self
                .http
                .get(&url)
                .query(query)
                .query(&[("fmt", "json")])
                .header(reqwest::header::USER_AGENT, USER_AGENT)
                .timeout(Duration::from_secs(30))
                .send()
                .await;
            let resp = match resp {
                Ok(r) => r,
                Err(e) => {
                    last_error = format!("MusicBrainz unreachable: {e}");
                    tokio::time::sleep(backoff(attempt, None)).await;
                    continue;
                }
            };
            match resp.status().as_u16() {
                200 => return resp.json::<T>().await.context("MusicBrainz answered with something unexpected"),
                404 => bail!("MusicBrainz doesn't know that ({path})"),
                400 => bail!("MusicBrainz refused the request: {}", resp.text().await.unwrap_or_default()),
                // Busy or rate limited: wait and try again.
                s => {
                    last_error = format!("MusicBrainz returned {s}");
                    let retry_after = resp.headers().get(reqwest::header::RETRY_AFTER).and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok());
                    tokio::time::sleep(backoff(attempt, retry_after)).await;
                }
            }
        }
        tracing::warn!("MusicBrainz {path}: {last_error}, gave up after 10 tries");
        Err(anyhow!("{last_error} (gave up after several tries; {BUSY}, try again later)"))
    }

    /// Artists whose name matches, best first.
    pub async fn search_artists(&self, q: &str) -> anyhow::Result<Vec<ArtistHit>> {
        let q = lucene_escape(q.trim());
        if q.is_empty() {
            return Ok(vec![]);
        }
        let r: ArtistSearch = self.get("/artist", &[("query", format!("artist:({q}) OR alias:({q})")), ("limit", "25".into())]).await?;
        Ok(r.artists)
    }

    pub async fn artist(&self, mbid: &str) -> anyhow::Result<ArtistDetails> {
        check_mbid(mbid)?;
        self.get(&format!("/artist/{mbid}"), &[("inc", "url-rels+genres".into())]).await
    }

    /// The artist's albums and EPs that have an official release (live albums, compilations
    /// and the like included, marked by their secondary types). Bootlegs are left out.
    pub async fn release_groups(&self, artist_mbid: &str) -> anyhow::Result<Vec<ReleaseGroup>> {
        check_mbid(artist_mbid)?;
        let all = format!("arid:{artist_mbid} AND (primarytype:album OR primarytype:ep) AND status:official");
        let (mut out, count) = self.search_groups(&all).await?;
        // Search goes 500 deep at most. An artist with more (Elvis: hundreds of compilations)
        // gets its studio albums and EPs from a search of their own, so none are left out.
        if count > SEARCH_DEPTH {
            let studio = format!("{all} AND NOT secondarytype:*");
            for g in self.search_groups(&studio).await?.0 {
                if !out.iter().any(|x| x.id == g.id) {
                    out.push(g);
                }
            }
        }
        Ok(out)
    }

    /// Release groups matching a search, as many as search allows; and how many there are.
    async fn search_groups(&self, query: &str) -> anyhow::Result<(Vec<ReleaseGroup>, usize)> {
        let mut out: Vec<ReleaseGroup> = Vec::new();
        let mut total = 0;
        // The next page starts after what came back, duplicates included: search pages overlap
        // when results tie, and counting only new ones would ask for the same page forever.
        let mut offset = 0;
        while offset < SEARCH_DEPTH {
            let limit = 100.min(SEARCH_DEPTH - offset);
            let page: ReleaseGroupSearch =
                self.get("/release-group", &[("query", query.to_string()), ("limit", limit.to_string()), ("offset", offset.to_string())]).await?;
            total = total.max(page.count.max(0) as usize);
            let n = page.release_groups.len();
            offset += n;
            for rg in page.release_groups {
                if !out.iter().any(|x| x.id == rg.id) {
                    out.push(rg);
                }
            }
            if n == 0 || offset >= total {
                break;
            }
        }
        Ok((out, total))
    }

    /// The track list of an album: from the release `pick_release` chooses among its official ones.
    /// None when MusicBrainz has no official release with tracks for it.
    pub async fn tracks(&self, release_group_mbid: &str) -> anyhow::Result<Option<(String, Vec<TrackInfo>)>> {
        check_mbid(release_group_mbid)?;
        let r: ReleaseBrowse = self
            .get(
                "/release",
                &[("release-group", release_group_mbid.into()), ("status", "official".into()), ("inc", "media+recordings".into()), ("limit", "100".into())],
            )
            .await?;
        Ok(pick_release(&r.releases).map(|rel| (rel.id.clone(), track_list(rel))))
    }

    /// Track lists for several of an artist's albums at once, from its official releases (with
    /// their tracks, a page at a time). Only when that takes fewer requests than asking album by
    /// album: None means "ask per album". `max_pages` caps the requests (the scan's budget).
    pub async fn tracks_by_artist(
        &self,
        artist_mbid: &str,
        wanted: &[String],
        max_pages: usize,
    ) -> anyhow::Result<Option<HashMap<String, (String, Vec<TrackInfo>)>>> {
        check_mbid(artist_mbid)?;
        let page = |offset: usize| async move {
            let query = [
                ("artist", artist_mbid.to_string()),
                ("status", "official".to_string()),
                ("inc", "recordings+release-groups+media".to_string()),
                ("limit", "100".to_string()),
                ("offset", offset.to_string()),
            ];
            self.get::<ReleaseBrowse>("/release", &query).await
        };
        let first = page(0).await?;
        let per_page = first.releases.len().max(1);
        let pages = first.release_count.div_ceil(per_page).max(1);
        if pages >= wanted.len() || pages > max_pages {
            return Ok(None);
        }
        let mut releases = first.releases;
        while releases.len() < first.release_count {
            let more = page(releases.len()).await?;
            if more.releases.is_empty() {
                break;
            }
            releases.extend(more.releases);
        }
        Ok(Some(group_track_lists(&releases, wanted)))
    }

    /// A short biography and photo from the English Wikipedia, through the artist's Wikidata link.
    /// Best effort: anything missing just leaves the fields empty.
    pub async fn bio(&self, artist: &ArtistDetails) -> Bio {
        let Some(qid) = artist.wikidata_id() else { return Bio::default() };
        match self.bio_inner(&qid).await {
            Ok(b) => b,
            Err(e) => {
                tracing::debug!(artist = %artist.name, "no Wikipedia biography: {e:#}");
                Bio::default()
            }
        }
    }

    async fn bio_inner(&self, qid: &str) -> anyhow::Result<Bio> {
        #[derive(Deserialize)]
        struct Entities {
            entities: std::collections::HashMap<String, Entity>,
        }
        #[derive(Deserialize)]
        struct Entity {
            #[serde(default)]
            sitelinks: std::collections::HashMap<String, Sitelink>,
        }
        #[derive(Deserialize)]
        struct Sitelink {
            title: String,
        }
        #[derive(Deserialize)]
        struct Summary {
            #[serde(default)]
            extract: String,
            #[serde(default)]
            thumbnail: Option<Image>,
            #[serde(rename = "type", default)]
            kind: String,
        }
        #[derive(Deserialize)]
        struct Image {
            source: String,
        }
        let e: Entities = self
            .http
            .get("https://www.wikidata.org/w/api.php")
            .query(&[("action", "wbgetentities"), ("ids", qid), ("props", "sitelinks"), ("sitefilter", "enwiki"), ("format", "json")])
            .header(reqwest::header::USER_AGENT, USER_AGENT)
            .timeout(Duration::from_secs(20))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let title = e.entities.get(qid).and_then(|x| x.sitelinks.get("enwiki")).map(|s| s.title.clone()).ok_or_else(|| anyhow!("no English Wikipedia page"))?;
        let page = percent_encoding::utf8_percent_encode(&title.replace(' ', "_"), percent_encoding::NON_ALPHANUMERIC).to_string();
        let s: Summary = self
            .http
            .get(format!("https://en.wikipedia.org/api/rest_v1/page/summary/{page}"))
            .header(reqwest::header::USER_AGENT, USER_AGENT)
            .timeout(Duration::from_secs(20))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if s.kind == "disambiguation" {
            bail!("Wikipedia page is a disambiguation page");
        }
        let thumb = s.thumbnail.map(|i| i.source);
        Ok(Bio { overview: s.extract, image_url: thumb.as_deref().map(|t| thumb_width(t, 500)), backdrop_url: thumb.as_deref().map(|t| thumb_width(t, 1280)) })
    }
}

/// How long to wait before trying again: what MusicBrainz asks for (it sheds load in short
/// bursts, usually asking for a second), growing a little each time, at most 8 seconds.
fn backoff(attempt: u32, retry_after: Option<u64>) -> Duration {
    let base = retry_after.unwrap_or(1).max(1) as f64;
    Duration::from_secs_f64((base + 0.75 * attempt as f64).min(8.0))
}

/// The album cover from the Cover Art Archive (it redirects to the image, or answers 404).
pub fn cover_url(release_group_mbid: &str) -> String {
    format!("https://coverartarchive.org/release-group/{release_group_mbid}/front-500")
}

fn check_mbid(id: &str) -> anyhow::Result<()> {
    static UUID: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$").unwrap());
    if UUID.is_match(id) { Ok(()) } else { bail!("{id:?} is not a MusicBrainz id") }
}

/// Wikimedia thumbnail URLs carry their width ("…/330px-Name.jpg"); ask for another one.
/// (Wikipedia adds utm_ tracking parameters to them; those are dropped.)
fn thumb_width(url: &str, width: u32) -> String {
    static PX: Lazy<Regex> = Lazy::new(|| Regex::new(r"/\d+px-").unwrap());
    let url = url.split('?').next().unwrap_or(url);
    PX.replace(url, format!("/{width}px-").as_str()).into_owned()
}

fn lucene_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if "+-&|!(){}[]^\"~*?:\\/".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Video discs (a DVD in a deluxe box) aren't part of the album's audio.
fn is_audio_medium(m: &Medium) -> bool {
    let f = m.format.as_deref().unwrap_or("").to_lowercase();
    !(f.contains("dvd") && !f.contains("audio") || f.contains("blu-ray") || f.contains("vhs") || f.contains("video") || f.contains("laserdisc"))
}

fn audio_track_count(r: &Release) -> usize {
    r.media.iter().filter(|m| is_audio_medium(m)).map(|m| m.tracks.len()).sum()
}

/// Which release's track list stands for the album: the most common track count among its
/// official releases (so a bonus-track edition doesn't win), then digital or CD over vinyl and
/// tape (which number sides oddly), then a worldwide/US/UK release, then the earliest.
pub fn pick_release(releases: &[Release]) -> Option<&Release> {
    let with_tracks: Vec<&Release> = releases.iter().filter(|r| audio_track_count(r) > 0).collect();
    let mut counts: std::collections::BTreeMap<usize, usize> = Default::default();
    for r in &with_tracks {
        *counts.entry(audio_track_count(r)).or_default() += 1;
    }
    // Most common count; on a tie the smaller one (the standard edition).
    let (&count, _) = counts.iter().max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))?;
    let format_score = |r: &Release| {
        let formats: Vec<String> = r.media.iter().filter(|m| is_audio_medium(m)).map(|m| m.format.clone().unwrap_or_default().to_lowercase()).collect();
        if formats.iter().all(|f| f.contains("digital")) {
            3
        } else if formats.iter().all(|f| f.contains("cd")) {
            2
        } else if formats.iter().any(|f| f.contains("vinyl") || f.contains("cassette")) {
            0
        } else {
            1
        }
    };
    let country_score = |r: &Release| match r.country.as_deref() {
        Some("XW") => 2,
        Some("US") | Some("GB") | Some("XE") => 1,
        _ => 0,
    };
    with_tracks.into_iter().filter(|r| audio_track_count(r) == count).max_by(|a, b| {
        format_score(a)
            .cmp(&format_score(b))
            .then(country_score(a).cmp(&country_score(b)))
            // earlier date wins: compare reversed, missing dates last
            .then_with(|| match (&a.date, &b.date) {
                (Some(x), Some(y)) if !x.is_empty() && !y.is_empty() => y.cmp(x),
                (Some(x), _) if !x.is_empty() => std::cmp::Ordering::Greater,
                (_, Some(y)) if !y.is_empty() => std::cmp::Ordering::Less,
                _ => std::cmp::Ordering::Equal,
            })
            .then_with(|| b.id.cmp(&a.id))
    })
}

/// For each wanted release group: the release `pick_release` chooses among its releases, and
/// its tracks. Groups without an official release with tracks are left out.
pub fn group_track_lists(releases: &[Release], wanted: &[String]) -> HashMap<String, (String, Vec<TrackInfo>)> {
    let mut by_group: HashMap<String, Vec<Release>> = HashMap::new();
    for r in releases {
        if let Some(g) = &r.release_group
            && wanted.contains(&g.id)
        {
            by_group.entry(g.id.clone()).or_default().push(r.clone());
        }
    }
    by_group.into_iter().filter_map(|(g, rels)| pick_release(&rels).map(|r| (g, (r.id.clone(), track_list(r))))).collect()
}

/// Tracks of the release's audio discs, numbered disc by disc.
pub fn track_list(r: &Release) -> Vec<TrackInfo> {
    r.media
        .iter()
        .filter(|m| is_audio_medium(m))
        .enumerate()
        .flat_map(|(i, m)| {
            m.tracks.iter().map(move |t| TrackInfo {
                disc: i as i64 + 1,
                number: t.position,
                title: t.title.clone(),
                mbid: t.recording.as_ref().map(|r| r.id.clone()),
                duration_ms: t.length,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel(id: &str, date: &str, country: &str, media: &[(&str, usize)]) -> Release {
        Release {
            id: id.into(),
            release_group: None,
            date: Some(date.into()),
            country: Some(country.into()),
            media: media
                .iter()
                .map(|(f, n)| Medium {
                    format: Some(f.to_string()),
                    tracks: (1..=*n as i64).map(|p| MbTrack { position: p, title: format!("T{p}"), length: Some(1000), recording: None }).collect(),
                })
                .collect(),
        }
    }

    #[test]
    fn picks_the_standard_edition() {
        let rels = vec![
            rel("jp", "1997-05-21", "JP", &[("CD", 13)]),
            rel("us", "1997-07-01", "US", &[("CD", 12)]),
            rel("gb", "1997-06-16", "GB", &[("CD", 12)]),
            rel("dig", "2016-04-01", "XW", &[("Digital Media", 12)]),
            rel("vinyl", "1997-06-16", "GB", &[("12\" Vinyl", 6), ("12\" Vinyl", 6)]),
            rel("deluxe", "2009-03-24", "US", &[("CD", 12), ("CD", 15), ("DVD-Video", 6)]),
        ];
        assert_eq!(pick_release(&rels).unwrap().id, "dig");
        let without_digital: Vec<Release> = rels.into_iter().filter(|r| r.id != "dig").collect();
        // Earliest CD among the 12-track ones, preferring US/UK.
        assert_eq!(pick_release(&without_digital).unwrap().id, "gb");
        assert!(pick_release(&[]).is_none());
    }

    #[test]
    fn video_discs_are_not_tracks() {
        let r = rel("deluxe", "2009", "US", &[("CD", 2), ("DVD-Video", 3), ("CD", 1)]);
        let t = track_list(&r);
        assert_eq!(t.iter().map(|t| (t.disc, t.number)).collect::<Vec<_>>(), vec![(1, 1), (1, 2), (2, 1)]);
    }

    #[test]
    fn groups_releases_by_album() {
        let mut a = rel("a1", "1997", "GB", &[("CD", 12)]);
        a.release_group = Some(GroupRef { id: "okc".into() });
        let mut b = rel("a2", "2016", "XW", &[("Digital Media", 12)]);
        b.release_group = Some(GroupRef { id: "okc".into() });
        let mut c = rel("k1", "2000", "GB", &[("CD", 10)]);
        c.release_group = Some(GroupRef { id: "kida".into() });
        let got = group_track_lists(&[a, b, c], &["okc".into()]);
        assert_eq!(got.len(), 1, "only the wanted album");
        assert_eq!(got["okc"].0, "a2");
        assert_eq!(got["okc"].1.len(), 12);
        assert!(backoff(0, Some(1)) < backoff(5, Some(1)) && backoff(50, None) <= Duration::from_secs(8));
    }

    #[test]
    fn helpers() {
        assert_eq!(
            thumb_width("https://upload.wikimedia.org/x/thumb/a/a1/B.jpg/330px-B.jpg?utm_source=en.wikipedia.org", 500),
            "https://upload.wikimedia.org/x/thumb/a/a1/B.jpg/500px-B.jpg"
        );
        assert_eq!(lucene_escape("AC/DC: Live!"), "AC\\/DC\\: Live\\!");
        assert!(check_mbid("a74b1b7f-71a5-4011-9441-d0b5e4122711").is_ok());
        assert!(check_mbid("../x").is_err());
    }
}
