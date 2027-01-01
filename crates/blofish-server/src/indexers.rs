// crates/blofish-server/src/indexers.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Torznab indexer client: capabilities, search, RSS and failure back-off.

//! Torznab indexers: capability discovery, search, RSS, and back-off on failure.

use crate::db;
use crate::parser;
use crate::quality::Quality;
use anyhow::{Context, anyhow};
use quick_xml::Reader;
use quick_xml::events::Event;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::collections::HashMap;
use std::sync::Mutex;

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct IndexerRow {
    pub id: i64,
    pub name: String,
    pub url: String,
    pub api_key: String,
    pub categories: String,
    pub enabled: bool,
    pub priority: i64,
    pub last_error: Option<String>,
    pub failures: i64,
    pub disabled_until: Option<String>,
    pub kind: String,
    pub definition: Option<String>,
    pub settings: String,
    pub added_at: Option<String>,
    pub last_ok_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Indexer {
    #[serde(default)]
    pub id: i64,
    pub name: String,
    /// "torznab" (a feed URL) or "definition" (a built-in site, see `cardigann`)
    #[serde(default = "torznab")]
    pub kind: String,
    #[serde(default)]
    pub definition: Option<String>,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub api_key: String,
    /// values for the definition's settings, by name
    #[serde(default)]
    pub settings: serde_json::Map<String, serde_json::Value>,
    #[serde(default)]
    pub categories: Vec<i64>,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default = "default_priority")]
    pub priority: i64,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub disabled_until: Option<String>,
    /// read-only: when it was added, and when it last answered successfully
    #[serde(default)]
    pub added_at: Option<String>,
    #[serde(default)]
    pub last_ok_at: Option<String>,
}
fn yes() -> bool {
    true
}
fn torznab() -> String {
    "torznab".into()
}
fn default_priority() -> i64 {
    25
}

impl From<IndexerRow> for Indexer {
    fn from(r: IndexerRow) -> Self {
        Indexer {
            id: r.id,
            name: r.name,
            kind: r.kind,
            definition: r.definition,
            url: r.url,
            api_key: r.api_key,
            settings: serde_json::from_str(&r.settings).unwrap_or_default(),
            categories: serde_json::from_str(&r.categories).unwrap_or_default(),
            enabled: r.enabled,
            priority: r.priority,
            last_error: r.last_error,
            disabled_until: r.disabled_until,
            added_at: r.added_at,
            last_ok_at: r.last_ok_at,
        }
    }
}

/// A release as the API returns it (see docs/API.md `Release`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Release {
    pub guid: String,
    pub title: String,
    pub indexer_id: i64,
    pub indexer: String,
    pub download_url: String,
    pub info_url: Option<String>,
    pub size: i64,
    pub seeders: i64,
    pub leechers: i64,
    pub published: Option<String>,
    pub quality: QualityJson,
    pub parsed_title: String,
    pub year: Option<i32>,
    pub season: Option<i32>,
    pub episodes: Vec<i32>,
    pub full_season: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rejections: Option<Vec<String>>,
    #[serde(default, skip)]
    pub info_hash: Option<String>,
    #[serde(default, skip)]
    pub priority: i64,
}

/// Owned quality for (de)serialising releases the client sends back on grab.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QualityJson {
    pub id: String,
    pub name: String,
    pub resolution: u32,
    pub source: String,
    pub rank: u32,
}

impl From<Quality> for QualityJson {
    fn from(q: Quality) -> Self {
        QualityJson { id: q.id.into(), name: q.name.into(), resolution: q.resolution, source: q.source.into(), rank: q.rank }
    }
}

impl Release {
    pub fn parsed(&self) -> parser::ParsedRelease {
        parser::parse(&self.title)
    }
}

#[derive(Debug, Clone, Default)]
pub struct Query {
    pub kind: QueryKind,
    pub q: Option<String>,
    pub imdb_id: Option<String>,
    pub tmdb_id: Option<i64>,
    pub tvdb_id: Option<i64>,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    /// Music searches: indexers that take them get these; others search `q`.
    pub artist: Option<String>,
    pub album: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum QueryKind {
    #[default]
    Search,
    Movie,
    Tv,
    Music,
    /// Ebooks and audiobooks: a text search in every category, since most trackers file
    /// them under general or no categories (the results are told apart by format and size).
    Book,
    Audiobook,
}

impl QueryKind {
    /// The Newznab category family a typed search asks for.
    pub fn category(self) -> Option<i64> {
        match self {
            QueryKind::Movie => Some(2000),
            QueryKind::Tv => Some(5000),
            QueryKind::Music => Some(3000),
            QueryKind::Book | QueryKind::Audiobook | QueryKind::Search => None,
        }
    }
}

#[derive(Debug, Clone, Default)]
struct Caps {
    movie: Option<Vec<String>>,
    tv: Option<Vec<String>>,
    music: Option<Vec<String>>,
}

static CAPS: Mutex<Option<HashMap<i64, Caps>>> = Mutex::new(None);

pub async fn list(db: &SqlitePool) -> anyhow::Result<Vec<Indexer>> {
    let rows: Vec<IndexerRow> = sqlx::query_as("SELECT * FROM indexers ORDER BY priority, name").fetch_all(db).await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

pub async fn usable(db: &SqlitePool) -> anyhow::Result<Vec<Indexer>> {
    let now = db::now();
    Ok(list(db).await?.into_iter().filter(|i| i.enabled && i.disabled_until.as_deref().is_none_or(|d| d < now.as_str())).collect())
}

pub fn forget_caps(id: i64) {
    if let Some(m) = CAPS.lock().unwrap().as_mut() {
        m.remove(&id);
    }
}

fn endpoint(ix: &Indexer) -> String {
    let u = ix.url.trim();
    if u.contains("/api") || u.ends_with('/') { u.to_string() } else { format!("{u}/api") }
}

async fn fetch(http: &reqwest::Client, ix: &Indexer, params: &[(String, String)]) -> anyhow::Result<String> {
    let mut all: Vec<(String, String)> = params.to_vec();
    if !ix.api_key.is_empty() {
        all.push(("apikey".into(), ix.api_key.clone()));
    }
    let resp =
        http.get(endpoint(ix)).query(&all).timeout(std::time::Duration::from_secs(45)).send().await.with_context(|| format!("{} unreachable", ix.name))?;
    let status = resp.status();
    let body = resp.text().await?;
    if !status.is_success() {
        return Err(anyhow!("{} returned {status}", ix.name));
    }
    if let Some(err) = torznab_error(&body) {
        return Err(anyhow!("{}: {err}", ix.name));
    }
    Ok(body)
}

fn torznab_error(xml: &str) -> Option<String> {
    let head = &xml[..xml.len().min(500)];
    if !head.contains("<error") {
        return None;
    }
    let mut r = Reader::from_str(xml);
    loop {
        match r.read_event() {
            Ok(Event::Empty(e)) | Ok(Event::Start(e)) if e.name().as_ref() == b"error" => {
                let desc = e.attributes().flatten().find(|a| a.key.as_ref() == b"description").map(|a| String::from_utf8_lossy(&a.value).into_owned());
                return Some(desc.unwrap_or_else(|| "indexer error".into()));
            }
            Ok(Event::Eof) | Err(_) => return None,
            _ => {}
        }
    }
}

async fn caps(http: &reqwest::Client, ix: &Indexer) -> Caps {
    if let Some(c) = CAPS.lock().unwrap().as_ref().and_then(|m| m.get(&ix.id).cloned()) {
        return c;
    }
    let caps = match fetch(http, ix, &[("t".into(), "caps".into())]).await {
        Ok(xml) => parse_caps(&xml),
        Err(_) => Caps::default(),
    };
    CAPS.lock().unwrap().get_or_insert_with(HashMap::new).insert(ix.id, caps.clone());
    caps
}

fn parse_caps(xml: &str) -> Caps {
    let mut caps = Caps::default();
    let mut r = Reader::from_str(xml);
    loop {
        match r.read_event() {
            Ok(Event::Empty(e)) | Ok(Event::Start(e)) => {
                let name = e.name().as_ref().to_vec();
                if name == b"movie-search" || name == b"tv-search" || name == b"audio-search" || name == b"music-search" {
                    let mut available = false;
                    let mut params = vec!["q".to_string()];
                    for a in e.attributes().flatten() {
                        let v = String::from_utf8_lossy(&a.value).to_string();
                        match a.key.as_ref() {
                            b"available" => available = v == "yes",
                            b"supportedParams" => params = v.split(',').map(|s| s.trim().to_lowercase()).collect(),
                            _ => {}
                        }
                    }
                    if available {
                        match name.as_slice() {
                            b"movie-search" => caps.movie = Some(params),
                            b"tv-search" => caps.tv = Some(params),
                            _ => caps.music = Some(params),
                        }
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    caps
}

/// Search one indexer. Updates its failure state in the DB.
pub async fn search(db: &SqlitePool, http: &reqwest::Client, ix: &Indexer, q: &Query) -> anyhow::Result<Vec<Release>> {
    let result = search_inner(http, ix, q).await;
    record_result(db, ix, result.as_ref().err()).await;
    result
}

impl Indexer {
    pub fn is_definition(&self) -> bool {
        self.kind == "definition"
    }
}

async fn search_inner(http: &reqwest::Client, ix: &Indexer, q: &Query) -> anyhow::Result<Vec<Release>> {
    if ix.is_definition() {
        return crate::cardigann::search(http, ix, q).await;
    }
    let caps = if q.kind == QueryKind::Search { Caps::default() } else { caps(http, ix).await };
    let mut p: Vec<(String, String)> = Vec::new();
    let supported = match q.kind {
        QueryKind::Movie => caps.movie.clone(),
        QueryKind::Tv => caps.tv.clone(),
        QueryKind::Music => caps.music.clone(),
        QueryKind::Book | QueryKind::Audiobook | QueryKind::Search => None,
    };
    let t = match (q.kind, &supported) {
        (QueryKind::Movie, Some(_)) => "movie",
        (QueryKind::Tv, Some(_)) => "tvsearch",
        (QueryKind::Music, Some(_)) => "music",
        _ => "search",
    };
    p.push(("t".into(), t.into()));
    let has = |name: &str| supported.as_ref().is_some_and(|s| s.iter().any(|x| x == name));
    let mut q_text = q.q.clone();
    if t == "search" && q.kind == QueryKind::Tv {
        // Generic search fallback: put SxxEyy into the text.
        if let (Some(text), Some(s)) = (&q_text, q.season) {
            q_text = Some(match q.episode {
                Some(e) => format!("{text} S{s:02}E{e:02}"),
                None => format!("{text} S{s:02}"),
            });
        }
    }
    // Music: the artist and album fields where the indexer takes both, else the text.
    if t == "music" && has("artist") && has("album") && q.artist.is_some() && q.album.is_some() {
        q_text = None;
        p.push(("artist".into(), q.artist.clone().unwrap_or_default()));
        p.push(("album".into(), q.album.clone().unwrap_or_default()));
    }
    if let Some(text) = q_text {
        p.push(("q".into(), text));
    }
    if t == "movie" {
        if let (true, Some(id)) = (has("imdbid"), &q.imdb_id) {
            p.push(("imdbid".into(), id.clone()));
        }
        if let (true, Some(id)) = (has("tmdbid"), q.tmdb_id) {
            p.push(("tmdbid".into(), id.to_string()));
        }
    }
    if t == "tvsearch" {
        if let (true, Some(id)) = (has("tvdbid"), q.tvdb_id) {
            p.push(("tvdbid".into(), id.to_string()));
        }
        if let Some(s) = q.season {
            p.push(("season".into(), s.to_string()));
        }
        if let Some(e) = q.episode {
            p.push(("ep".into(), e.to_string()));
        }
    }
    let cats = match (ix.categories.is_empty(), q.kind.category()) {
        (true, family) => family.into_iter().collect(),
        // Only send categories of the right family for typed searches.
        (false, Some(f)) => ix.categories.iter().copied().filter(|c| (f..f + 1000).contains(c) || *c >= 100000).collect(),
        // Books: every category, whatever the indexer is set to.
        (false, None) if matches!(q.kind, QueryKind::Book | QueryKind::Audiobook) => vec![],
        (false, None) => ix.categories.clone(),
    };
    if !cats.is_empty() {
        p.push(("cat".into(), cats.iter().map(|c| c.to_string()).collect::<Vec<_>>().join(",")));
    }
    p.push(("extended".into(), "1".into()));
    let xml = fetch(http, ix, &p).await?;
    parse_results(&xml, ix)
}

pub async fn record_result(db: &SqlitePool, ix: &Indexer, err: Option<&anyhow::Error>) {
    let res = match err {
        None => {
            sqlx::query("UPDATE indexers SET failures = 0, last_error = NULL, disabled_until = NULL, last_ok_at = ? WHERE id = ?")
                .bind(db::now())
                .bind(ix.id)
                .execute(db)
                .await
        }
        Some(e) => {
            let failures: i64 = sqlx::query_scalar("SELECT failures FROM indexers WHERE id = ?").bind(ix.id).fetch_one(db).await.unwrap_or(0) + 1;
            // 5, 10, 20, ... minutes, capped at 6 hours. The first failure is not penalised.
            let until = (failures > 1).then(|| {
                let mins = (5i64 << (failures - 2).min(7)).min(360);
                db::from_now(chrono::Duration::minutes(mins))
            });
            tracing::warn!(indexer = %ix.name, "search failed: {e:#}");
            sqlx::query("UPDATE indexers SET failures = ?, last_error = ?, disabled_until = ? WHERE id = ?")
                .bind(failures)
                .bind(format!("{e:#}"))
                .bind(until)
                .bind(ix.id)
                .execute(db)
                .await
        }
    };
    if let Err(e) = res {
        tracing::error!("record indexer status: {e}");
    }
}

pub fn parse_results(xml: &str, ix: &Indexer) -> anyhow::Result<Vec<Release>> {
    #[derive(Default)]
    struct Item {
        title: String,
        guid: String,
        link: String,
        comments: Option<String>,
        pub_date: Option<String>,
        size: i64,
        enclosure: Option<String>,
        attrs: HashMap<String, String>,
    }
    let mut out = Vec::new();
    let mut r = Reader::from_str(xml);
    r.config_mut().trim_text(true);
    let mut item: Option<Item> = None;
    let mut field: Option<String> = None;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                if name == "item" {
                    item = Some(Item::default());
                } else if item.is_some() {
                    handle_empty(&name, &e, item.as_mut().unwrap());
                    field = Some(name);
                }
            }
            Ok(Event::Empty(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                if let Some(it) = item.as_mut() {
                    handle_empty(&name, &e, it);
                }
            }
            Ok(Event::Text(t)) => {
                if let (Some(it), Some(f)) = (item.as_mut(), field.as_deref()) {
                    let text = t.unescape().map(|c| c.into_owned()).unwrap_or_default();
                    set_field(it, f, text);
                }
            }
            Ok(Event::CData(t)) => {
                if let (Some(it), Some(f)) = (item.as_mut(), field.as_deref()) {
                    let text = String::from_utf8_lossy(&t.into_inner()).into_owned();
                    set_field(it, f, text);
                }
            }
            Ok(Event::End(e)) => {
                if e.name().as_ref() == b"item"
                    && let Some(it) = item.take()
                {
                    let size = it.attrs.get("size").and_then(|s| s.parse().ok()).filter(|s: &i64| *s > 0).unwrap_or(it.size);
                    let seeders: i64 = it.attrs.get("seeders").and_then(|s| s.parse().ok()).unwrap_or(0);
                    let peers: i64 = it.attrs.get("peers").and_then(|s| s.parse().ok()).unwrap_or(seeders);
                    let download_url = it.attrs.get("magneturl").cloned().filter(|s| !s.is_empty()).or(it.enclosure.clone()).unwrap_or(it.link.clone());
                    if it.title.is_empty() || download_url.is_empty() {
                        continue;
                    }
                    let parsed = parser::parse(&it.title);
                    let published = it
                        .pub_date
                        .as_deref()
                        .and_then(|d| chrono::DateTime::parse_from_rfc2822(d).ok())
                        .map(|d| d.with_timezone(&chrono::Utc).to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
                    out.push(Release {
                        guid: if it.guid.is_empty() { download_url.clone() } else { it.guid },
                        info_hash: it.attrs.get("infohash").map(|h| h.to_lowercase()),
                        title: it.title,
                        indexer_id: ix.id,
                        indexer: ix.name.clone(),
                        download_url,
                        info_url: it.comments,
                        size,
                        seeders,
                        leechers: (peers - seeders).max(0),
                        published,
                        quality: parsed.quality.into(),
                        parsed_title: parsed.title,
                        year: parsed.year,
                        season: parsed.season,
                        episodes: parsed.episodes,
                        full_season: parsed.full_season,
                        approved: None,
                        rejections: None,
                        priority: ix.priority,
                    });
                }
                field = None;
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(anyhow!("{}: invalid XML: {e}", ix.name)),
            _ => {}
        }
    }
    return Ok(out);

    fn handle_empty(name: &str, e: &quick_xml::events::BytesStart, it: &mut Item) {
        let attr = |k: &[u8]| {
            e.attributes()
                .flatten()
                .find(|a| a.key.as_ref() == k)
                .map(|a| a.unescape_value().map(|v| v.into_owned()).unwrap_or_else(|_| String::from_utf8_lossy(&a.value).into_owned()))
        };
        if name == "enclosure" {
            it.enclosure = attr(b"url");
            if let Some(len) = attr(b"length").and_then(|l| l.parse().ok()) {
                it.size = len;
            }
        } else if (name.ends_with(":attr") || name == "attr")
            && let (Some(k), Some(v)) = (attr(b"name"), attr(b"value"))
        {
            it.attrs.insert(k.to_lowercase(), v);
        }
    }
    fn set_field(it: &mut Item, f: &str, text: String) {
        match f {
            "title" => it.title = text,
            "guid" => it.guid = text,
            "link" => it.link = text,
            "comments" => it.comments = Some(text),
            "pubDate" => it.pub_date = Some(text),
            "size" => it.size = text.parse().unwrap_or(0),
            _ => {}
        }
    }
}

/// Test an indexer config by fetching its caps and an RSS page.
pub async fn test(http: &reqwest::Client, ix: &Indexer) -> anyhow::Result<String> {
    if ix.is_definition() {
        return crate::cardigann::test(http, ix).await;
    }
    let xml = fetch(http, ix, &[("t".into(), "caps".into())]).await?;
    let caps = parse_caps(&xml);
    let rss = search_inner(http, ix, &Query::default()).await?;
    let yes = |c: &Option<Vec<String>>| if c.is_some() { "yes" } else { "no" };
    Ok(format!("OK — {} recent releases; movie search: {}, tv search: {}, music search: {}", rss.len(), yes(&caps.movie), yes(&caps.tv), yes(&caps.music)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ix() -> Indexer {
        Indexer {
            id: 1,
            name: "T".into(),
            kind: "torznab".into(),
            definition: None,
            url: "http://x".into(),
            api_key: String::new(),
            settings: Default::default(),
            categories: vec![],
            enabled: true,
            priority: 25,
            last_error: None,
            disabled_until: None,
            added_at: None,
            last_ok_at: None,
        }
    }

    #[test]
    fn parses_torznab() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:torznab="http://torznab.com/schemas/2015/feed">
<channel><title>x</title>
<item>
  <title>The.Matrix.1999.1080p.BluRay.x264-GRP</title>
  <guid>https://tracker/t/1</guid>
  <link>https://tracker/dl/1.torrent</link>
  <comments>https://tracker/t/1</comments>
  <pubDate>Mon, 02 Jan 2023 10:00:00 +0000</pubDate>
  <size>8000000000</size>
  <enclosure url="https://tracker/dl/1.torrent" length="8000000000" type="application/x-bittorrent"/>
  <torznab:attr name="seeders" value="42"/>
  <torznab:attr name="peers" value="50"/>
  <torznab:attr name="infohash" value="ABCDEF"/>
</item>
<item>
  <title><![CDATA[Show.S01E02.720p.HDTV]]></title>
  <link>magnet:?xt=urn:btih:abc</link>
  <torznab:attr name="magneturl" value="magnet:?xt=urn:btih:abc&amp;dn=x"/>
</item>
</channel></rss>"#;
        let r = parse_results(xml, &ix()).unwrap();
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].seeders, 42);
        assert_eq!(r[0].leechers, 8);
        assert_eq!(r[0].size, 8_000_000_000);
        assert_eq!(r[0].quality.id, "bluray-1080p");
        assert_eq!(r[0].info_hash.as_deref(), Some("abcdef"));
        assert_eq!(r[0].published.as_deref(), Some("2023-01-02T10:00:00Z"));
        assert_eq!(r[1].download_url, "magnet:?xt=urn:btih:abc&dn=x");
        assert_eq!(r[1].season, Some(1));
    }

    #[test]
    fn parses_caps() {
        let xml = r#"<caps><searching><search available="yes" supportedParams="q"/>
            <tv-search available="yes" supportedParams="q,season,ep,tvdbid"/>
            <movie-search available="no" supportedParams="q"/>
            <audio-search available="yes" supportedParams="q,artist,album"/></searching></caps>"#;
        let c = parse_caps(xml);
        assert!(c.movie.is_none());
        assert_eq!(c.music.unwrap(), vec!["q", "artist", "album"]);
        assert!(c.tv.unwrap().contains(&"tvdbid".to_string()));
    }

    #[test]
    fn detects_error() {
        assert_eq!(torznab_error(r#"<error code="100" description="Invalid API Key"/>"#).as_deref(), Some("Invalid API Key"));
    }
}
