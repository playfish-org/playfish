// crates/blofish-server/src/audiobookshelf.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Audiobookshelf client: connection test and library rescans after imports.

//! Audiobookshelf: the server for books and audiobooks (as Plex is for video and music). Blofish
//! tests the connection and asks it to rescan the library holding a folder after an import.

use anyhow::{Context, anyhow, bail};
use serde::Deserialize;
use std::time::Duration;

#[derive(Deserialize)]
struct Libraries {
    #[serde(default)]
    libraries: Vec<Library>,
}

#[derive(Deserialize)]
struct Library {
    id: String,
    name: String,
    #[serde(default)]
    folders: Vec<Folder>,
}

#[derive(Deserialize)]
struct Folder {
    #[serde(rename = "fullPath")]
    full_path: String,
}

async fn libraries(http: &reqwest::Client, base: &str, token: &str) -> anyhow::Result<Vec<Library>> {
    let resp = http
        .get(format!("{}/api/libraries", base.trim_end_matches('/')))
        .bearer_auth(token)
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .context("Audiobookshelf unreachable")?;
    match resp.status().as_u16() {
        401 | 403 => bail!("Audiobookshelf refused the API token"),
        s if !(200..300).contains(&s) => bail!("Audiobookshelf returned {}", resp.status()),
        _ => {}
    }
    Ok(resp.json::<Libraries>().await.map_err(|_| anyhow!("that URL answered with something that isn't Audiobookshelf"))?.libraries)
}

/// Settings → Test.
pub async fn test(http: &reqwest::Client, base: &str, token: &str) -> anyhow::Result<String> {
    let libs = libraries(http, base, token).await?;
    Ok(format!("Connected to Audiobookshelf — libraries: {}", libs.iter().map(|l| l.name.as_str()).collect::<Vec<_>>().join(", ")))
}

/// Rescan the Audiobookshelf libraries whose folders hold `folder` (all of them when none
/// does: the paths may differ between the two containers).
#[allow(dead_code)] // called by book imports (next)
pub async fn rescan(http: &reqwest::Client, base: &str, token: &str, folder: &str) -> anyhow::Result<()> {
    if base.is_empty() {
        return Ok(());
    }
    let libs = libraries(http, base, token).await?;
    let mine: Vec<&Library> = libs.iter().filter(|l| l.folders.iter().any(|f| folder.starts_with(&f.full_path))).collect();
    let list: Vec<&Library> = if mine.is_empty() { libs.iter().collect() } else { mine };
    for l in list {
        http.post(format!("{}/api/libraries/{}/scan", base.trim_end_matches('/'), l.id)).bearer_auth(token).timeout(Duration::from_secs(15)).send().await?;
    }
    Ok(())
}
