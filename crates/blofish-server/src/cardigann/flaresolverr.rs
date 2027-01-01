// crates/blofish-server/src/cardigann/flaresolverr.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// FlareSolverr client for getting past Cloudflare and DDoS-Guard bot checks.

//! FlareSolverr (https://github.com/FlareSolverr/FlareSolverr): a small service that opens a page
//! in a real browser to get past Cloudflare / DDoS-Guard bot checks.
//!
//! When a site answers with a challenge, Blofish asks FlareSolverr for the page. The clearance
//! cookies and browser user agent it returns are kept per host and sent with later requests, so
//! FlareSolverr is only needed again when the clearance expires. If a site still refuses Blofish's
//! own requests (some check more than cookies), that host is fetched through FlareSolverr for a
//! while.

use anyhow::{Context, anyhow, bail};
use reqwest::cookie::Jar;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

const MAX_TIMEOUT_MS: u64 = 60_000;
/// How long to keep fetching a host through FlareSolverr after direct requests kept failing.
const PROXY_ONLY_FOR: Duration = Duration::from_secs(30 * 60);

static URL: RwLock<String> = RwLock::new(String::new());

struct HostState {
    user_agent: String,
    proxy_only_until: Option<Instant>,
}

static HOSTS: Mutex<Option<HashMap<String, HostState>>> = Mutex::new(None);

/// The cookie jar shared with the site client, so clearance cookies apply to its requests.
pub fn jar() -> Arc<Jar> {
    static J: OnceLock<Arc<Jar>> = OnceLock::new();
    J.get_or_init(|| Arc::new(Jar::default())).clone()
}

/// Set (or clear, with "") the FlareSolverr address. Called at start-up and when settings change.
pub fn configure(url: &str) {
    *URL.write().unwrap() = url.trim().trim_end_matches('/').to_string();
}

pub fn configured() -> Option<String> {
    let u = URL.read().unwrap().clone();
    (!u.is_empty()).then_some(u)
}

fn host_of(url: &str) -> String {
    url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default()
}

/// The browser user agent FlareSolverr used for this host (cookies only work with it).
pub fn user_agent_for(url: &str) -> Option<String> {
    HOSTS.lock().unwrap().as_ref()?.get(&host_of(url)).map(|h| h.user_agent.clone())
}

/// Direct requests to this host recently failed even with clearance: go through FlareSolverr.
pub fn proxy_only(url: &str) -> bool {
    HOSTS.lock().unwrap().as_ref().and_then(|m| m.get(&host_of(url))).and_then(|h| h.proxy_only_until).is_some_and(|t| t > Instant::now())
}

pub fn mark_proxy_only(url: &str) {
    if let Some(h) = HOSTS.lock().unwrap().get_or_insert_with(HashMap::new).get_mut(&host_of(url)) {
        h.proxy_only_until = Some(Instant::now() + PROXY_ONLY_FOR);
    }
}

/// Does this response look like a bot check rather than the real page?
pub fn is_challenge(status: reqwest::StatusCode, headers: &reqwest::header::HeaderMap, body: &str) -> bool {
    if !matches!(status.as_u16(), 403 | 429 | 503) {
        return false;
    }
    let server = headers.get(reqwest::header::SERVER).and_then(|s| s.to_str().ok()).unwrap_or("").to_ascii_lowercase();
    let head = &body[..body.len().min(20_000)];
    const MARKERS: &[&str] =
        &["cf-chl", "cf_chl_opt", "challenge-platform", "Just a moment...", "Attention Required! | Cloudflare", "DDoS-Guard", "ddos-guard/js-challenge"];
    MARKERS.iter().any(|m| head.contains(m)) || ((server.contains("cloudflare") || server.contains("ddos-guard")) && status != 429)
}

#[derive(Debug, Deserialize)]
struct Reply {
    status: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    solution: Option<Solution>,
}

#[derive(Debug, Deserialize)]
pub struct Solution {
    pub url: String,
    pub status: u16,
    #[serde(default)]
    pub response: String,
    #[serde(default)]
    cookies: Vec<Cookie>,
    #[serde(rename = "userAgent", default)]
    user_agent: String,
}

#[derive(Debug, Deserialize)]
struct Cookie {
    name: String,
    value: String,
    #[serde(default)]
    domain: String,
    #[serde(default)]
    path: String,
}

fn client() -> &'static reqwest::Client {
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| reqwest::Client::builder().timeout(Duration::from_millis(MAX_TIMEOUT_MS + 20_000)).build().expect("http client"))
}

/// Have FlareSolverr load `url` (GET), remember its cookies and user agent for the host, and
/// return what the browser saw.
pub async fn solve(url: &str) -> anyhow::Result<Solution> {
    let base = configured().ok_or_else(|| anyhow!("FlareSolverr is not set up"))?;
    let resp = client()
        .post(format!("{base}/v1"))
        .json(&serde_json::json!({ "cmd": "request.get", "url": url, "maxTimeout": MAX_TIMEOUT_MS }))
        .send()
        .await
        .with_context(|| format!("FlareSolverr at {base} is unreachable"))?;
    let reply: Reply = resp.json().await.context("FlareSolverr sent an unexpected reply")?;
    if reply.status != "ok" {
        bail!("FlareSolverr could not open the page: {}", reply.message);
    }
    let sol = reply.solution.ok_or_else(|| anyhow!("FlareSolverr returned no page"))?;
    let page = url::Url::parse(&sol.url).or_else(|_| url::Url::parse(url))?;
    let jar = jar();
    for c in &sol.cookies {
        let domain = if c.domain.is_empty() { page.host_str().unwrap_or_default().to_string() } else { c.domain.clone() };
        let path = if c.path.is_empty() { "/" } else { c.path.as_str() };
        jar.add_cookie_str(&format!("{}={}; Domain={domain}; Path={path}", c.name, c.value), &page);
    }
    if !sol.user_agent.is_empty() {
        let mut hosts = HOSTS.lock().unwrap();
        let map = hosts.get_or_insert_with(HashMap::new);
        let entry = map.entry(host_of(url)).or_insert(HostState { user_agent: String::new(), proxy_only_until: None });
        entry.user_agent = sol.user_agent.clone();
    }
    Ok(sol)
}

/// FlareSolverr shows JSON inside a `<pre>` because a browser rendered it; unwrap that.
pub fn page_text(sol: &Solution) -> String {
    let body = sol.response.trim();
    if body.starts_with('<')
        && let Some(start) = body.find("<pre")
        && let Some(gt) = body[start..].find('>')
        && let Some(end) = body[start..].find("</pre>")
    {
        let inner = super::filters::html_decode(&body[start + gt + 1..start + end]);
        let t = inner.trim_start();
        if t.starts_with('{') || t.starts_with('[') {
            return inner;
        }
    }
    sol.response.clone()
}

/// Settings → Test: is FlareSolverr reachable, and which version is it?
pub async fn test(url: &str) -> anyhow::Result<String> {
    let base = url.trim().trim_end_matches('/');
    if base.is_empty() {
        bail!("FlareSolverr URL is not set");
    }
    #[derive(Deserialize)]
    struct Ready {
        #[serde(default)]
        msg: String,
        #[serde(default)]
        version: String,
    }
    let r: Ready = client()
        .get(base)
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .with_context(|| format!("{base} is unreachable"))?
        .json()
        .await
        .context("that address did not answer like FlareSolverr")?;
    if r.msg.is_empty() {
        bail!("that address did not answer like FlareSolverr");
    }
    Ok(format!("{} (version {})", r.msg.trim_end_matches('!'), r.version))
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::StatusCode;
    use reqwest::header::{HeaderMap, HeaderValue, SERVER};

    #[test]
    fn detects_challenges() {
        let mut cf = HeaderMap::new();
        cf.insert(SERVER, HeaderValue::from_static("cloudflare"));
        assert!(is_challenge(StatusCode::FORBIDDEN, &cf, "<title>Just a moment...</title>"));
        assert!(is_challenge(StatusCode::SERVICE_UNAVAILABLE, &HeaderMap::new(), "<div id=cf-chl-widget>"));
        assert!(!is_challenge(StatusCode::OK, &cf, "Just a moment..."));
        assert!(!is_challenge(StatusCode::NOT_FOUND, &cf, "nope"));
        assert!(!is_challenge(StatusCode::FORBIDDEN, &HeaderMap::new(), "forbidden"));
    }

    #[test]
    fn unwraps_json_shown_in_a_browser() {
        let sol = Solution {
            url: "https://x/".into(),
            status: 200,
            response: r#"<html><head></head><body><pre style="x">{"a":"b &amp; c"}</pre></body></html>"#.into(),
            cookies: vec![],
            user_agent: String::new(),
        };
        assert_eq!(page_text(&sol), r#"{"a":"b & c"}"#);
    }
}
