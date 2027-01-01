// crates/blofish-server/src/cardigann/mod.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Built-in indexers that search sites directly using Cardigann definitions.

//! Built-in indexers: searches sites directly using Cardigann definitions (the YAML format
//! Prowlarr and Jackett use), instead of going through a Torznab proxy.

pub mod catalog;
pub mod categories;
pub mod definition;
pub mod extract;
pub mod filters;
pub mod flaresolverr;
pub mod template;

use crate::indexers::{Indexer, QualityJson, Query, QueryKind, Release};
use crate::parser;
use anyhow::{Context, anyhow, bail};
use categories::Categories;
use chrono::Datelike;
use definition::Definition;
use extract::Kind;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use template::{Val, Vars};

/// Sites see a normal browser; many refuse unknown clients.
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

const TRACKERS: &[&str] = &[
    "udp://tracker.opentrackr.org:1337/announce",
    "udp://open.demonii.com:1337/announce",
    "udp://open.stealth.si:80/announce",
    "udp://tracker.torrent.eu.org:451/announce",
    "udp://exodus.desync.com:6969/announce",
];

fn client() -> &'static reqwest::Client {
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| {
        reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .cookie_provider(flaresolverr::jar())
            .timeout(Duration::from_secs(45))
            // a download link may redirect to a magnet: stop there instead of failing
            .redirect(reqwest::redirect::Policy::custom(|a| {
                if a.url().scheme() == "magnet" {
                    a.stop()
                } else if a.previous().len() >= 10 {
                    a.error("too many redirects")
                } else {
                    a.follow()
                }
            }))
            .build()
            .expect("http client")
    })
}

/// A configured site: definition + the indexer's settings.
struct Site {
    def: Arc<Definition>,
    base: url::Url,
    vars: Vars,
    cats: Categories,
}

impl Site {
    fn new(ix: &Indexer, def: Arc<Definition>) -> anyhow::Result<Site> {
        let link = if ix.url.trim().is_empty() { def.links.first().cloned().unwrap_or_default() } else { ix.url.trim().to_string() };
        let link = if link.ends_with('/') { link } else { format!("{link}/") };
        let base = url::Url::parse(&link).with_context(|| format!("invalid site address {link:?}"))?;
        let mut vars = Vars::default();
        vars.set(".True", ".True");
        vars.set(".False", Val::Null);
        vars.set(".Today.Year", chrono::Utc::now().year().to_string());
        vars.set(".Config.sitelink", base.to_string());
        for s in &def.settings {
            if s.kind.starts_with("info") {
                continue;
            }
            let stored = ix.settings.get(&s.name);
            let v = match s.kind.as_str() {
                "checkbox" => {
                    let on = match stored {
                        Some(serde_json::Value::Bool(b)) => *b,
                        Some(serde_json::Value::String(v)) => v.eq_ignore_ascii_case("true"),
                        _ => s.default.as_ref().is_some_and(|d| definition::value_to_string(d).eq_ignore_ascii_case("true")),
                    };
                    if on { Val::Str(".True".into()) } else { Val::Null }
                }
                "multi-select" => {
                    let list: Vec<String> = match stored {
                        Some(serde_json::Value::Array(a)) => a.iter().map(extract::json_text).collect(),
                        _ => s.defaults.as_ref().map(|d| d.iter().map(definition::value_to_string).collect()).unwrap_or_default(),
                    };
                    Val::List(list)
                }
                _ => {
                    let v = match stored {
                        Some(serde_json::Value::String(v)) => v.clone(),
                        Some(serde_json::Value::Null) | None => s.default.as_ref().map(definition::value_to_string).unwrap_or_default(),
                        Some(other) => extract::json_text(other),
                    };
                    if v.is_empty() { Val::Null } else { Val::Str(v) }
                }
            };
            vars.set(format!(".Config.{}", s.name), v);
        }
        let cats = Categories::from_definition(&def);
        Ok(Site { def, base, vars, cats })
    }

    fn absolute(&self, link: &str) -> String {
        let l = link.trim();
        if l.starts_with("magnet:") {
            return l.to_string();
        }
        if l.is_empty() {
            return self.base.to_string();
        }
        self.base.join(l).map(|u| u.to_string()).unwrap_or_else(|_| l.to_string())
    }
}

async fn site_for(http: &reqwest::Client, ix: &Indexer) -> anyhow::Result<Site> {
    let id = ix.definition.as_deref().filter(|d| !d.is_empty()).ok_or_else(|| anyhow!("{} has no site definition", ix.name))?;
    let def = catalog::definition(http, id).await?;
    if !def.supported() {
        bail!("{} needs a login, which Playfish does not support yet", def.name);
    }
    Site::new(ix, def)
}

// ---------------------------------------------------------------- requests

static LAST_REQUEST: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);

/// Respect the definition's `requestDelay` between requests to the same site.
async fn pace(def: &Definition) {
    let Some(delay) = def.request_delay.filter(|d| *d > 0.0) else { return };
    let delay = Duration::from_secs_f64(delay.min(30.0));
    let wait = {
        let mut guard = LAST_REQUEST.lock().unwrap();
        let map = guard.get_or_insert_with(HashMap::new);
        let now = Instant::now();
        let next = map.get(&def.id).map(|t| *t + delay).filter(|t| *t > now).unwrap_or(now);
        map.insert(def.id.clone(), next);
        next - now
    };
    if !wait.is_zero() {
        tokio::time::sleep(wait).await;
    }
}

struct Response {
    status: reqwest::StatusCode,
    headers: reqwest::header::HeaderMap,
    bytes: Vec<u8>,
}

/// One request to a site, as the browser FlareSolverr used if it cleared this host before.
async fn send(site: &Site, method: &str, url: &str, form: Option<&[(String, String)]>, headers: &[(String, String)]) -> anyhow::Result<Response> {
    pace(&site.def).await;
    let mut req = if method.eq_ignore_ascii_case("post") { client().post(url) } else { client().get(url) };
    if let Some(f) = form {
        req = req.form(f);
    }
    if let Some(ua) = flaresolverr::user_agent_for(url) {
        req = req.header(reqwest::header::USER_AGENT, ua);
    }
    for (k, v) in headers {
        if k.eq_ignore_ascii_case("cookie") {
            // a definition's own cookies would replace the jar's (e.g. Cloudflare clearance): merge them
            use reqwest::cookie::CookieStore;
            let jar = url::Url::parse(url).ok().and_then(|u| flaresolverr::jar().cookies(&u));
            let merged = match jar.as_ref().and_then(|j| j.to_str().ok()) {
                Some(j) if !j.is_empty() => format!("{v}; {j}"),
                _ => v.clone(),
            };
            req = req.header(reqwest::header::COOKIE, merged);
            continue;
        }
        req = req.header(k.as_str(), v.as_str());
    }
    let resp = req.send().await.with_context(|| format!("{} unreachable", site.def.name))?;
    Ok(Response { status: resp.status(), headers: resp.headers().clone(), bytes: resp.bytes().await?.to_vec() })
}

fn decode(site: &Site, bytes: &[u8]) -> String {
    let enc = site.def.encoding.as_deref().and_then(|e| encoding_rs::Encoding::for_label(e.as_bytes())).unwrap_or(encoding_rs::UTF_8);
    enc.decode(bytes).0.into_owned()
}

/// Fetch a page, getting past Cloudflare/DDoS-Guard with FlareSolverr when it's set up.
async fn fetch(site: &Site, method: &str, url: &str, form: Option<&[(String, String)]>, headers: &[(String, String)]) -> anyhow::Result<String> {
    let get = !method.eq_ignore_ascii_case("post");
    // a host that refuses Blofish even with clearance cookies: let FlareSolverr fetch it
    if get && flaresolverr::configured().is_some() && flaresolverr::proxy_only(url) {
        pace(&site.def).await;
        let sol = flaresolverr::solve(url).await?;
        return Ok(flaresolverr::page_text(&sol));
    }
    let r = send(site, method, url, form, headers).await?;
    let text = decode(site, &r.bytes);
    if flaresolverr::is_challenge(r.status, &r.headers, &text) {
        if flaresolverr::configured().is_none() {
            bail!("{} is behind a bot check (Cloudflare or DDoS-Guard, {}); set up FlareSolverr in Settings → General", site.def.name, r.status);
        }
        // let the browser pass the check (for a POST, on the site's front page), then retry
        let target = if get { url.to_string() } else { site.base.to_string() };
        let sol = flaresolverr::solve(&target).await.with_context(|| format!("{}: bot check", site.def.name))?;
        let retry = send(site, method, url, form, headers).await?;
        let retry_text = decode(site, &retry.bytes);
        if retry.status.is_success() && !flaresolverr::is_challenge(retry.status, &retry.headers, &retry_text) {
            return Ok(retry_text);
        }
        if get && (200..300).contains(&sol.status) {
            flaresolverr::mark_proxy_only(url);
            return Ok(flaresolverr::page_text(&sol));
        }
        bail!("{} still refuses requests after FlareSolverr passed its bot check ({})", site.def.name, retry.status);
    }
    if !r.status.is_success() {
        bail!("{} returned {}", site.def.name, r.status);
    }
    Ok(text)
}

/// Append query inputs to a URL that may already carry a query string.
fn with_query(url: &str, inputs: &[(String, String)], raw: Option<&str>) -> String {
    let mut parts: Vec<String> = inputs
        .iter()
        .map(|(k, v)| {
            let enc = |s: &str| url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>();
            format!("{}={}", enc(k), enc(v))
        })
        .collect();
    if let Some(r) = raw.filter(|r| !r.is_empty()) {
        parts.push(r.to_string());
    }
    if parts.is_empty() {
        return url.to_string();
    }
    let sep = if url.contains('?') { if url.ends_with('?') || url.ends_with('&') { "" } else { "&" } } else { "?" };
    format!("{url}{sep}{}", parts.join("&"))
}

// ---------------------------------------------------------------- search

fn query_vars(site: &Site, q: &Query) -> anyhow::Result<(Vars, Vec<i64>)> {
    let def = &site.def;
    let mut vars = site.vars.clone();
    let (mode, wanted): (&str, Vec<i64>) = match q.kind {
        QueryKind::Movie => ("movie-search", vec![2000]),
        QueryKind::Tv => ("tv-search", vec![5000]),
        QueryKind::Music => ("music-search", vec![3000]),
        QueryKind::Book | QueryKind::Audiobook | QueryKind::Search => ("search", vec![]),
    };
    let supported = def.mode(mode);
    let has = |p: &str| supported.is_some_and(|s| s.iter().any(|x| x == p));
    // Torznab names, as Prowlarr sets them (definitions pass this on as `t=`)
    let query_type = match (supported.is_some(), q.kind) {
        (true, QueryKind::Movie) => "movie",
        (true, QueryKind::Tv) => "tvsearch",
        (true, QueryKind::Music) => "music",
        _ => "search",
    };
    vars.set(".Query.Type", query_type);
    if q.kind == QueryKind::Music {
        vars.set(".Query.Artist", q.artist.clone().filter(|_| has("artist")));
        vars.set(".Query.Album", q.album.clone().filter(|_| has("album")));
    }
    let mut keywords = q.q.clone().unwrap_or_default();
    if q.kind == QueryKind::Tv
        && let Some(s) = q.season
    {
        let ep = match q.episode {
            Some(e) => format!("S{s:02}E{e:02}"),
            None => format!("S{s:02}"),
        };
        keywords = format!("{keywords} {ep}").trim().to_string();
        vars.set(".Query.Season", s.to_string());
        vars.set(".Query.Ep", q.episode.map(|e| e.to_string()));
    }
    vars.set(".Query.Q", q.q.clone());
    vars.set(".Query.Keywords", keywords.clone());
    if let Some(imdb) = q.imdb_id.as_ref().filter(|_| has("imdbid")) {
        vars.set(".Query.IMDBID", imdb.clone());
        vars.set(".Query.IMDBIDShort", imdb.trim_start_matches("tt").to_string());
    }
    if let Some(t) = q.tmdb_id.filter(|_| has("tmdbid")) {
        vars.set(".Query.TMDBID", t.to_string());
    }
    if let Some(t) = q.tvdb_id.filter(|_| has("tvdbid")) {
        vars.set(".Query.TVDBID", t.to_string());
    }
    let filtered = filters::apply(&def.search.keywordsfilters, keywords, &vars)?;
    vars.set(".Keywords", filtered);
    Ok((vars, wanted))
}

pub async fn search(http: &reqwest::Client, ix: &Indexer, q: &Query) -> anyhow::Result<Vec<Release>> {
    let site = site_for(http, ix).await?;
    run_search(&site, ix, q).await
}

async fn run_search(site: &Site, ix: &Indexer, q: &Query) -> anyhow::Result<Vec<Release>> {
    let def = &site.def;
    let (mut vars, wanted) = query_vars(site, q)?;
    let wanted: Vec<i64> = if ix.categories.is_empty() {
        wanted
    } else {
        ix.categories.iter().copied().filter(|c| wanted.is_empty() || wanted.iter().any(|w| categories::in_family(*c, *w))).collect()
    };
    let mut site_cats = site.cats.to_site(&wanted);
    if site_cats.is_empty() && !wanted.is_empty() {
        site_cats = site.cats.to_site(&[]);
    }
    vars.set(".Categories", Val::List(site_cats.clone()));

    let mut out: Vec<Found> = Vec::new();
    let mut seen = HashSet::new();
    let mut errors = Vec::new();
    for path in &def.search.paths {
        if !path.categories.is_empty() && !site_cats.is_empty() && !path.categories.iter().any(|c| site_cats.contains(c)) {
            continue;
        }
        match search_path(site, ix, path, &vars).await {
            Ok(list) => {
                for r in list {
                    if seen.insert(r.guid.clone()) {
                        out.push(r);
                    }
                }
            }
            Err(e) => errors.push(e),
        }
    }
    if out.is_empty()
        && let Some(e) = errors.into_iter().next()
    {
        return Err(e);
    }
    // keep releases in the families that were asked for (or without a category)
    if !wanted.is_empty() {
        out.retain(|r| r.categories.is_empty() || r.categories.iter().any(|c| wanted.iter().any(|w| categories::in_family(*c, *w))));
    }
    // `andmatch` row filter: every keyword must appear in the title
    if def.search.rows.filters.iter().any(|f| f.name == "andmatch") {
        let kw = vars.get(".Query.Keywords").as_string().to_lowercase();
        let words: Vec<String> = kw.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect();
        out.retain(|r| {
            let t = r.title.to_lowercase();
            words.iter().all(|w| t.contains(w.as_str()))
        });
    }
    Ok(out.into_iter().map(|r| r.release).collect())
}

/// A release plus the categories it was filed under (used for filtering only).
struct Found {
    guid: String,
    title: String,
    categories: Vec<i64>,
    release: Release,
}

impl std::ops::Deref for Found {
    type Target = Release;
    fn deref(&self) -> &Release {
        &self.release
    }
}

async fn search_path(site: &Site, ix: &Indexer, path: &definition::SearchPath, vars: &Vars) -> anyhow::Result<Vec<Found>> {
    let def = &site.def;
    let mut inputs: Vec<(String, String)> = Vec::new();
    let mut raw = None;
    let source: Vec<&(String, String)> =
        if path.inheritinputs { def.search.inputs.iter().chain(path.inputs.iter()).collect() } else { path.inputs.iter().collect() };
    for (k, v) in source {
        let value = template::render(v, vars)?;
        if k == "$raw" {
            raw = Some(value);
            continue;
        }
        inputs.retain(|(ek, _)| ek != k);
        if value.is_empty() && !def.search.allow_empty_inputs {
            continue;
        }
        inputs.push((k.clone(), value));
    }
    let target = template::render(&path.path, vars)?;
    let url = site.absolute(&target);
    let method = path.method.as_deref().unwrap_or("get");
    let headers: Vec<(String, String)> = def.search.headers.iter().map(|(k, v)| Ok((k.clone(), template::render(v, vars)?))).collect::<anyhow::Result<_>>()?;
    let body = if method.eq_ignore_ascii_case("post") {
        let url = with_query(&url, &[], raw.as_deref());
        fetch(site, "post", &url, Some(&inputs), &headers).await?
    } else {
        fetch(site, "get", &with_query(&url, &inputs, raw.as_deref()), None, &headers).await?
    };
    let kind = Kind::from_response(path.response.as_ref().and_then(|r| r.kind.as_deref()));
    if let Some(msg) = path.response.as_ref().and_then(|r| r.no_results_message.as_deref())
        && !msg.is_empty()
        && body.trim() == msg.trim()
    {
        return Ok(vec![]);
    }
    parse_response(site, ix, &body, kind, vars)
}

fn parse_response(site: &Site, ix: &Indexer, body: &str, kind: Kind, vars: &Vars) -> anyhow::Result<Vec<Found>> {
    let def = &site.def;
    let rows = &def.search.rows;
    let mut out = Vec::new();
    if kind == Kind::Json {
        let root: serde_json::Value = serde_json::from_str(body).with_context(|| format!("{} sent invalid JSON", def.name))?;
        if let Some(count) = &rows.count
            && let Some(sel) = &count.selector
        {
            let n = extract::json_path(&root, sel).map(|v| extract::json_text(&v)).unwrap_or_default();
            if n.trim() == "0" {
                return Ok(vec![]);
            }
        }
        for row in extract::json_rows(&root, rows, vars)? {
            let mut rv = vars.clone();
            let ok = fill_fields(def, &mut rv, |f, v| extract::json_value(&row, &f.into(), v));
            if ok && let Some(r) = to_release(site, ix, &rv) {
                out.push(r);
            }
        }
        return Ok(out);
    }
    let doc = extract::parse_markup(body, kind);
    for e in &def.search.error {
        let sel = extract::css(&e.selector, kind);
        let m = extract::matcher(&sel)?;
        let found = doc.select_matcher(&m);
        if !found.is_empty() {
            let msg = match &e.message {
                Some(m) => extract::markup_value(&doc, &found, &m.into(), vars, kind)?.unwrap_or_default(),
                None => found.text().trim().to_string(),
            };
            bail!("{}: {}", def.name, if msg.is_empty() { "the site reported an error".into() } else { msg });
        }
    }
    let found = extract::markup_rows(&doc, rows, vars, kind)?;
    tracing::debug!(site = %def.id, rows = found.len(), bytes = body.len(), "parsed page");
    for row in found {
        let mut rv = vars.clone();
        let ok = fill_fields(def, &mut rv, |f, v| extract::markup_value(&doc, &row, &f.into(), v, kind));
        if ok && let Some(r) = to_release(site, ix, &rv) {
            out.push(r);
        }
    }
    Ok(out)
}

/// Fields Prowlarr treats as optional even when a definition doesn't say so.
const ALWAYS_OPTIONAL: &[&str] =
    &["imdb", "imdbid", "tmdbid", "rageid", "tvdbid", "tvmazeid", "traktid", "doubanid", "poster", "banner", "description", "genre"];

/// Evaluate the fields in definition order into `.Result.*`. Returns false to skip the row.
fn fill_fields(def: &Definition, vars: &mut Vars, mut get: impl FnMut(&definition::Field, &Vars) -> anyhow::Result<Option<String>>) -> bool {
    for (name, field) in &def.search.fields {
        let key = format!(".Result.{name}");
        let implicit = ALWAYS_OPTIONAL.contains(&name.as_str());
        let optional_field;
        let field = if implicit && !field.optional {
            optional_field = definition::Field { optional: true, ..field.clone() };
            &optional_field
        } else {
            field
        };
        let value = match get(field, vars) {
            Ok(Some(v)) if !(field.optional && v.trim().is_empty()) => Some(v),
            Ok(_) => None,
            Err(e) => {
                if !field.optional {
                    tracing::debug!(site = %def.id, field = %name, "row skipped: {e:#}");
                    return false;
                }
                None
            }
        };
        match value {
            Some(v) => vars.set(key, v),
            None if field.optional || field.default.is_some() => {
                let d = field.default.as_deref().map(|d| template::render(d, vars)).transpose().ok().flatten();
                vars.set(key, d.filter(|d| !d.is_empty()));
            }
            None => {
                tracing::debug!(site = %def.id, field = %name, "row skipped: field not found");
                return false;
            }
        }
    }
    true
}

fn btih(magnet: &str) -> Option<String> {
    let lower = magnet.to_lowercase();
    let i = lower.find("xt=urn:btih:")? + 12;
    let hash: String = lower[i..].chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
    (!hash.is_empty()).then_some(hash)
}

pub fn magnet(hash: &str, title: &str) -> String {
    let dn: String = url::form_urlencoded::byte_serialize(title.as_bytes()).collect();
    let mut m = format!("magnet:?xt=urn:btih:{}&dn={dn}", hash.trim().to_lowercase());
    for t in TRACKERS {
        m.push_str("&tr=");
        m.extend(url::form_urlencoded::byte_serialize(t.as_bytes()));
    }
    m
}

fn to_release(site: &Site, ix: &Indexer, v: &Vars) -> Option<Found> {
    let get = |k: &str| Some(v.get(&format!(".Result.{k}")).as_string()).filter(|s| !s.trim().is_empty());
    let title = filters::html_decode(get("title")?.trim()).split_whitespace().collect::<Vec<_>>().join(" ");
    let details = get("details").map(|d| site.absolute(&d));
    let magnet_field = get("magnet").filter(|m| m.trim().starts_with("magnet:"));
    let infohash = get("infohash").map(|h| h.trim().to_lowercase()).filter(|h| h.len() == 40 || h.len() == 32);
    let download = get("download").map(|d| site.absolute(&d));
    let download_url = download.clone().or_else(|| magnet_field.clone()).or_else(|| infohash.as_ref().map(|h| magnet(h, &title)))?;
    let info_hash = infohash.or_else(|| magnet_field.as_deref().and_then(btih)).or_else(|| btih(&download_url));
    let size = get("size").and_then(|s| filters::parse_size(&s)).unwrap_or(0);
    let seeders = get("seeders").and_then(|s| filters::parse_int(&s)).unwrap_or(0);
    let leechers = get("leechers").and_then(|s| filters::parse_int(&s)).unwrap_or(0);
    let published = get("date").and_then(|d| filters::from_unknown(&d)).map(|d| d.to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
    let mut cats = Vec::new();
    for key in ["category", "categorydesc"] {
        if let Some(c) = get(key) {
            for part in c.split(',') {
                cats.extend(site.cats.torznab_for(part));
            }
        }
    }
    let parsed = parser::parse(&title);
    let guid = details.clone().filter(|d| d != &site.base.to_string()).unwrap_or_else(|| download_url.clone());
    Some(Found {
        guid: guid.clone(),
        title: title.clone(),
        categories: cats,
        release: Release {
            guid,
            title,
            indexer_id: ix.id,
            indexer: ix.name.clone(),
            download_url,
            info_url: details,
            size,
            seeders,
            leechers,
            published,
            quality: QualityJson::from(parsed.quality),
            parsed_title: parsed.title,
            year: parsed.year,
            season: parsed.season,
            episodes: parsed.episodes,
            full_season: parsed.full_season,
            approved: None,
            rejections: None,
            info_hash,
            priority: ix.priority,
        },
    })
}

// ---------------------------------------------------------------- test & download

/// Check a configuration: fetch the site's latest releases.
pub async fn test(http: &reqwest::Client, ix: &Indexer) -> anyhow::Result<String> {
    let site = site_for(http, ix).await?;
    let latest = run_search(&site, ix, &Query::default()).await?;
    if latest.is_empty() {
        bail!("{} answered, but no releases could be read from it (the site may have changed or be blocking requests)", site.def.name);
    }
    let modes = |m: &str| if site.def.mode(m).is_some() { "yes" } else { "no (falls back to text search)" };
    Ok(format!("OK — {} recent releases; movie search: {}, tv search: {}", latest.len(), modes("movie-search"), modes("tv-search")))
}

/// Turn a release's download link into something the torrent client can fetch. Sites whose
/// search results link to a details page have a `download:` block that finds the real link there.
pub async fn resolve_download(http: &reqwest::Client, ix: &Indexer, link: &str) -> anyhow::Result<String> {
    if link.starts_with("magnet:") {
        return Ok(link.to_string());
    }
    let site = site_for(http, ix).await?;
    let Some(dl) = &site.def.download else { return Ok(link.to_string()) };
    if dl.selectors.is_empty() && dl.infohash.is_none() {
        return Ok(link.to_string());
    }
    let body = fetch(&site, "get", link, None, &[]).await?;
    let doc = extract::parse_markup(&body, Kind::Html);
    let root = doc.select("html");
    let vars = &site.vars;
    for s in &dl.selectors {
        if let Ok(Some(v)) = extract::markup_value(&doc, &root, &s.into(), vars, Kind::Html)
            && !v.trim().is_empty()
        {
            return Ok(site.absolute(&v));
        }
    }
    if let Some(ih) = &dl.infohash {
        let hash = extract::markup_value(&doc, &root, &(&ih.hash).into(), vars, Kind::Html)?;
        let title = extract::markup_value(&doc, &root, &(&ih.title).into(), vars, Kind::Html)?;
        if let Some(h) = hash.filter(|h| !h.trim().is_empty()) {
            return Ok(magnet(&h, title.as_deref().unwrap_or("download")));
        }
    }
    bail!("{}: no download link found on {link}", site.def.name)
}

/// What to hand the torrent client for a grab.
pub enum Grab {
    Magnet(String),
    File(Vec<u8>),
}

/// Resolve a release link and fetch the .torrent the way a browser would (sites often refuse
/// other clients), so the torrent daemon only ever gets a magnet or the file itself.
pub async fn grab(http: &reqwest::Client, ix: &Indexer, link: &str) -> anyhow::Result<Grab> {
    let link = resolve_download(http, ix, link).await?;
    if link.starts_with("magnet:") {
        return Ok(Grab::Magnet(link));
    }
    let site = site_for(http, ix).await?;
    let referer = [("Referer".to_string(), site.base.to_string())];
    let mut resp = send(&site, "get", &link, None, &referer).await?;
    if flaresolverr::is_challenge(resp.status, &resp.headers, &String::from_utf8_lossy(&resp.bytes)) && flaresolverr::configured().is_some() {
        // clear the bot check for this host, then download with the clearance cookies
        flaresolverr::solve(&link).await.with_context(|| format!("{}: bot check", site.def.name))?;
        resp = send(&site, "get", &link, None, &referer).await?;
    }
    if resp.status.is_redirection()
        && let Some(loc) = resp.headers.get(reqwest::header::LOCATION).and_then(|l| l.to_str().ok())
        && loc.starts_with("magnet:")
    {
        return Ok(Grab::Magnet(loc.to_string()));
    }
    if !resp.status.is_success() {
        bail!("{} returned {} for the download", site.def.name, resp.status);
    }
    let bytes = resp.bytes;
    if bytes.first() != Some(&b'd') {
        let text = String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]).into_owned();
        if let Some(m) = text.find("magnet:?").map(|i| text[i..].split(['"', '\'', '<', ' ']).next().unwrap_or("").to_string()) {
            return Ok(Grab::Magnet(filters::html_decode(&m)));
        }
        bail!("{} did not return a torrent file for {link}", site.def.name);
    }
    Ok(Grab::File(bytes.to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEF: &str = r#"
id: testsite
name: Test Site
type: public
encoding: UTF-8
links: ["https://example.test/"]
settings:
  - name: sort
    type: select
    default: seeders
    options: { seeders: Seeders, time: Time }
  - name: info_flaresolverr
    type: info_flaresolverr
caps:
  categorymappings:
    - { id: 1, cat: Movies, desc: "Movies" }
    - { id: 2, cat: TV, desc: "TV" }
    - { id: 3, cat: Audio, desc: "Music" }
  modes:
    search: [q]
    tv-search: [q, season, ep]
    movie-search: [q]
search:
  paths:
    - path: "{{ if .Keywords }}search/{{ .Keywords }}/{{ .Config.sort }}/{{ else }}latest/{{ end }}"
  keywordsfilters:
    - name: re_replace
      args: ["\\s+", "-"]
  rows:
    selector: table.list > tbody > tr:has(a.t)
  fields:
    category:
      selector: td.cat
    title:
      selector: a.t
    details:
      selector: a.t
      attribute: href
    download:
      selector: a[href^="magnet:"]
      attribute: href
    size:
      selector: td.size
    date:
      selector: td.date
      filters:
        - name: append
          args: " +00:00"
        - name: dateparse
          args: "yyyy-MM-dd HH:mm zzz"
    seeders:
      selector: td.s
    leechers:
      selector: td.l
    downloadvolumefactor:
      text: 0
"#;

    const PAGE: &str = r#"<html><body><table class="list"><tbody>
      <tr><td class="cat">1</td><td><a class="t" href="/t/1">The.Matrix.1999.1080p.BluRay.x264-GRP</a>
          <a href="magnet:?xt=urn:btih:ABCDEF0123456789ABCDEF0123456789ABCDEF01&dn=x">m</a></td>
          <td class="size">8.5 GB</td><td class="date">2024-03-05 14:30</td><td class="s">1,204</td><td class="l">33</td></tr>
      <tr><td class="cat">3</td><td><a class="t" href="/t/2">Some.Album.2020.FLAC</a>
          <a href="magnet:?xt=urn:btih:1111111111111111111111111111111111111111">m</a></td>
          <td class="size">500 MB</td><td class="date">2024-03-05 10:00</td><td class="s">5</td><td class="l">1</td></tr>
      <tr><td class="cat">1</td><td><a class="t" href="/t/3">Broken row without magnet</a></td>
          <td class="size">1 GB</td><td class="date">2024-03-05 10:00</td><td class="s">5</td><td class="l">1</td></tr>
    </tbody></table></body></html>"#;

    fn ix() -> Indexer {
        Indexer {
            id: 7,
            name: "Test".into(),
            kind: "definition".into(),
            definition: Some("testsite".into()),
            url: String::new(),
            api_key: String::new(),
            settings: serde_json::Map::new(),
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
    fn parses_a_definition_end_to_end() {
        let def = Arc::new(Definition::parse(DEF).unwrap());
        assert!(def.supported());
        let site = Site::new(&ix(), def).unwrap();
        let q = Query { kind: QueryKind::Movie, q: Some("The Matrix 1999".into()), ..Default::default() };
        let (vars, wanted) = query_vars(&site, &q).unwrap();
        assert_eq!(vars.get(".Keywords").as_string(), "The-Matrix-1999");
        assert_eq!(template::render(&site.def.search.paths[0].path, &vars).unwrap(), "search/The-Matrix-1999/seeders/");
        assert_eq!(site.cats.to_site(&wanted), vec!["1".to_string()]);

        let found = parse_response(&site, &ix(), PAGE, Kind::Html, &vars).unwrap();
        assert_eq!(found.len(), 2, "the row without a download link is skipped");
        let m = &found[0];
        assert_eq!(m.title, "The.Matrix.1999.1080p.BluRay.x264-GRP");
        assert_eq!(m.categories, vec![2000]);
        assert_eq!(m.release.info_url.as_deref(), Some("https://example.test/t/1"));
        assert!(m.release.download_url.starts_with("magnet:?xt=urn:btih:ABCDEF"));
        assert_eq!(m.release.info_hash.as_deref(), Some("abcdef0123456789abcdef0123456789abcdef01"));
        assert_eq!(m.release.size, 9_126_805_504);
        assert_eq!(m.release.seeders, 1204);
        assert_eq!(m.release.published.as_deref(), Some("2024-03-05T14:30:00Z"));
        assert_eq!(found[1].categories, vec![3000]);

        let tv = Query { kind: QueryKind::Tv, q: Some("Severance".into()), season: Some(2), episode: Some(3), ..Default::default() };
        let (vars, _) = query_vars(&site, &tv).unwrap();
        assert_eq!(vars.get(".Keywords").as_string(), "Severance-S02E03");
        assert_eq!(vars.get(".Query.Type").as_string(), "tvsearch");
    }

    #[test]
    fn query_strings() {
        assert_eq!(with_query("https://x/s", &[("q".into(), "a b".into())], None), "https://x/s?q=a+b");
        assert_eq!(with_query("https://x/s?x=1", &[("q".into(), "a".into())], Some("c=1&c=2")), "https://x/s?x=1&q=a&c=1&c=2");
        assert!(magnet("ABC", "A B").starts_with("magnet:?xt=urn:btih:abc&dn=A+B&tr="));
    }
}

/// Opt-in checks against real definitions and live sites:
/// `BLOFISH_DEFS=<dir of .yml> cargo test parse_all_definitions -- --ignored --nocapture`
/// `BLOFISH_LIVE=1337x,yts cargo test live_search -- --ignored --nocapture`
#[cfg(test)]
mod live {
    use super::*;

    #[test]
    #[ignore]
    fn parse_all_definitions() {
        let dir = crate::env("DEFS").expect("BLOFISH_DEFS");
        let (mut ok, mut public, mut failed) = (0, 0, Vec::new());
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            let text = std::fs::read_to_string(&p).unwrap();
            match Definition::parse(&text) {
                Ok(d) => {
                    ok += 1;
                    if d.supported() {
                        public += 1;
                        // every template in the search block must parse
                        let mut v = Vars::default();
                        v.set(".Keywords", "test");
                        for path in &d.search.paths {
                            if let Err(e) = template::render(&path.path, &v) {
                                failed.push(format!("{}: path template: {e}", d.id));
                            }
                        }
                        for (k, val) in &d.search.inputs {
                            if let Err(e) = template::render(val, &v) {
                                failed.push(format!("{}: input {k}: {e}", d.id));
                            }
                        }
                    }
                }
                Err(e) => failed.push(format!("{}: {e:#}", p.display())),
            }
        }
        println!("parsed {ok}, usable public {public}, problems {}", failed.len());
        for f in &failed {
            println!("  {f}");
        }
    }

    #[tokio::test]
    #[ignore]
    async fn live_search() {
        if crate::env("LIVE_DEBUG").is_ok() {
            let _ = tracing_subscriber::fmt().with_env_filter("blofish_server::cardigann=debug").with_test_writer().try_init();
        }
        if let Ok(fs) = crate::env("FLARESOLVERR") {
            flaresolverr::configure(&fs);
        }
        let dir = std::env::temp_dir().join("blofish-live-defs");
        catalog::init(&dir);
        let http = reqwest::Client::builder().user_agent("blofish-test").build().unwrap();
        let ids = crate::env("LIVE").unwrap_or_else(|_| "1337x".into());
        for spec in ids.split(',') {
            // "id" or "id@https://mirror/"
            let (id, url) = spec.split_once('@').unwrap_or((spec, ""));
            let ix = Indexer {
                id: 1,
                name: id.into(),
                kind: "definition".into(),
                definition: Some(id.into()),
                url: url.into(),
                api_key: String::new(),
                settings: serde_json::Map::new(),
                categories: vec![],
                enabled: true,
                priority: 25,
                last_error: None,
                disabled_until: None,
                added_at: None,
                last_ok_at: None,
            };
            let latest =
                tokio::time::timeout(Duration::from_secs(90), search(&http, &ix, &Query::default())).await.unwrap_or_else(|_| Err(anyhow!("timed out")));
            if crate::env("LIVE_QUICK").is_ok() {
                let line = match &latest {
                    Ok(v) if v.is_empty() => "EMPTY".to_string(),
                    Ok(v) => format!("OK {} e.g. {:?} size={} seeders={} date={:?}", v.len(), v[0].title, v[0].size, v[0].seeders, v[0].published),
                    Err(e) => format!("ERROR {e:#}"),
                };
                println!("SWEEP {id}: {line}");
                continue;
            }
            let movie = search(&http, &ix, &Query { kind: QueryKind::Movie, q: Some("Inception 2010".into()), ..Default::default() }).await;
            let tv =
                search(&http, &ix, &Query { kind: QueryKind::Tv, q: Some("The Office".into()), season: Some(2), episode: Some(1), ..Default::default() }).await;
            let show = |r: &anyhow::Result<Vec<Release>>| match r {
                Ok(v) => format!(
                    "{} results{}",
                    v.len(),
                    v.first().map(|f| format!(" — e.g. {:?} {}B {}s {:?}", f.title, f.size, f.seeders, f.published)).unwrap_or_default()
                ),
                Err(e) => format!("ERROR {e:#}"),
            };
            println!("{id}\n  latest: {}\n  movie:  {}\n  tv:     {}", show(&latest), show(&movie), show(&tv));
        }
    }
}
