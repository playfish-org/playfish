// crates/blofish-server/src/plex.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Plex client: connection test and library refresh after imports.

//! Plex: connection test and library refresh after imports.

use anyhow::{Context, anyhow, bail};
use serde::Deserialize;

#[derive(Deserialize)]
struct Root {
    #[serde(rename = "MediaContainer")]
    container: Container,
}
#[derive(Deserialize)]
struct Container {
    #[serde(rename = "Directory", default)]
    directories: Vec<Section>,
    #[serde(default)]
    version: Option<String>,
}
#[derive(Deserialize)]
struct Section {
    key: String,
    #[serde(rename = "type")]
    kind: String,
    title: String,
    #[serde(rename = "Location", default)]
    locations: Vec<Location>,
}
#[derive(Deserialize)]
struct Location {
    path: String,
}

async fn get(http: &reqwest::Client, base: &str, token: &str, path: &str, query: &[(&str, &str)]) -> anyhow::Result<reqwest::Response> {
    let resp = http
        .get(format!("{}{path}", base.trim_end_matches('/')))
        .query(query)
        .header("X-Plex-Token", token)
        .header("Accept", "application/json")
        .header("X-Plex-Client-Identifier", "blofish")
        .header("X-Plex-Product", "blofish")
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await
        .context("Plex unreachable")?;
    match resp.status().as_u16() {
        401 => return Err(anyhow!("Plex refused the token (401): check the X-Plex-Token")),
        s if !(200..300).contains(&s) => return Err(anyhow!("Plex returned {}", resp.status())),
        _ => {}
    }
    Ok(resp)
}

/// GET and decode Plex's JSON, with a clear error when something else answers (a reverse
/// proxy's page, the Plex web app, a login page).
async fn get_json<T: serde::de::DeserializeOwned>(http: &reqwest::Client, base: &str, token: &str, path: &str, query: &[(&str, &str)]) -> anyhow::Result<T> {
    let resp = get(http, base, token, path, query).await?;
    let ctype = resp.headers().get(reqwest::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let body = resp.text().await.context("Plex response")?;
    serde_json::from_str(&body).map_err(|_| {
        let what = if ctype.contains("html") || body.trim_start().starts_with('<') { "a web page" } else { "something that isn't Plex data" };
        anyhow!("{path} answered with {what} instead of Plex data: is the URL the Plex server itself (e.g. http://192.168.1.10:32400)?")
    })
}

/// Settings → Test. Uses API paths only: many reverse proxies send "/" to the Plex web app.
pub async fn test(http: &reqwest::Client, base: &str, token: &str) -> anyhow::Result<String> {
    let identity: Root = get_json(http, base, token, "/identity", &[]).await?;
    let sections: Root = get_json(http, base, token, "/library/sections", &[]).await?;
    let version = identity.container.version.map(|v| format!(" {}", v.split('-').next().unwrap_or(&v))).unwrap_or_default();
    Ok(format!("Connected to Plex{version} — libraries: {}", sections.container.directories.iter().map(|s| s.title.as_str()).collect::<Vec<_>>().join(", ")))
}

/// Refresh the Plex sections of `media_type` ("movie" | "tv" | "music"). If a section's location contains
/// `folder`, only that folder is scanned; otherwise every section of that type is refreshed.
pub async fn refresh(http: &reqwest::Client, base: &str, token: &str, media_type: &str, folder: &str) -> anyhow::Result<()> {
    if base.is_empty() {
        return Ok(());
    }
    let kind = match media_type {
        "tv" => "show",
        "music" => "artist",
        _ => "movie",
    };
    let root: Root = get_json(http, base, token, "/library/sections", &[]).await?;
    let sections: Vec<&Section> = root.container.directories.iter().filter(|s| s.kind == kind).collect();
    let exact: Vec<&&Section> = sections.iter().filter(|s| s.locations.iter().any(|l| folder.starts_with(&l.path))).collect();
    if !exact.is_empty() {
        for s in exact {
            get(http, base, token, &format!("/library/sections/{}/refresh", s.key), &[("path", folder)]).await?;
        }
    } else {
        for s in sections {
            get(http, base, token, &format!("/library/sections/{}/refresh", s.key), &[]).await?;
        }
    }
    Ok(())
}

/// Refresh every Plex library section (Services → Refresh libraries); how many there were.
pub async fn refresh_all(http: &reqwest::Client, base: &str, token: &str) -> anyhow::Result<usize> {
    if base.is_empty() {
        bail!("Plex isn't set up (Download settings → Media servers)");
    }
    let root: Root = get_json(http, base, token, "/library/sections", &[]).await?;
    for s in &root.container.directories {
        get(http, base, token, &format!("/library/sections/{}/refresh", s.key), &[]).await?;
    }
    Ok(root.container.directories.len())
}
