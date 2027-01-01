// crates/playfish-torrent/src/fetch.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Downloads torrent files from URLs, following redirects including magnet links.

//! Downloading `TorrentSource::Url`: follows redirects by hand so a redirect to `magnet:` works.

use std::time::Duration;

use anyhow::{Context, bail};
use reqwest::{StatusCode, header::LOCATION, redirect::Policy};

pub const MAX_TORRENT_BYTES: usize = 10 * 1024 * 1024;
const MAX_REDIRECTS: usize = 10;

#[derive(Debug)]
pub enum Fetched {
    Magnet(String),
    Torrent(Vec<u8>),
}

pub fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(Policy::none())
        .timeout(Duration::from_secs(60))
        .connect_timeout(Duration::from_secs(15))
        .user_agent(concat!("playfish-torrent/", env!("CARGO_PKG_VERSION")))
        .build()
        .expect("reqwest client")
}

/// Errors from this function are the caller's fault or the indexer's, so they map to 400/502.
pub async fn fetch(client: &reqwest::Client, url: &str) -> anyhow::Result<Fetched> {
    let mut current = url::Url::parse(url).context("invalid URL")?;
    for _ in 0..=MAX_REDIRECTS {
        if current.scheme() == "magnet" {
            return Ok(Fetched::Magnet(current.to_string()));
        }
        if !matches!(current.scheme(), "http" | "https") {
            bail!("unsupported URL scheme {:?}", current.scheme());
        }
        let mut resp = client.get(current.clone()).send().await.map_err(|e| e.without_url()).with_context(|| format!("fetching {}", redact(&current)))?;
        let status = resp.status();
        if status.is_redirection() {
            let loc = resp.headers().get(LOCATION).and_then(|v| v.to_str().ok()).context("redirect without a Location header")?.trim().to_string();
            if loc.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("magnet:")) {
                return Ok(Fetched::Magnet(loc));
            }
            current = current.join(&loc).context("invalid redirect Location")?;
            continue;
        }
        if status != StatusCode::OK {
            bail!("{} answered HTTP {}", redact(&current), status.as_u16());
        }
        if let Some(len) = resp.content_length()
            && len as usize > MAX_TORRENT_BYTES
        {
            bail!("torrent file too large ({len} bytes)");
        }
        let mut body = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(|e| e.without_url()).context("reading response body")? {
            if body.len() + chunk.len() > MAX_TORRENT_BYTES {
                bail!("torrent file larger than {MAX_TORRENT_BYTES} bytes");
            }
            body.extend_from_slice(&chunk);
        }
        let trimmed = body.trim_ascii();
        if trimmed.len() >= 7 && trimmed[..7].eq_ignore_ascii_case(b"magnet:") {
            let s = std::str::from_utf8(trimmed).context("magnet body is not UTF-8")?;
            return Ok(Fetched::Magnet(s.to_string()));
        }
        if body.first() != Some(&b'd') {
            bail!("response is neither a .torrent file nor a magnet link");
        }
        return Ok(Fetched::Torrent(body));
    }
    bail!("too many redirects")
}

/// Indexer URLs carry API keys in the query; keep them out of logs and error messages.
fn redact(u: &url::Url) -> String {
    format!("{}://{}{}", u.scheme(), u.host_str().unwrap_or(""), u.path())
}
