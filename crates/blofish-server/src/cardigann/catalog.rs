// crates/blofish-server/src/cardigann/catalog.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Cardigann definition catalog: download, cache and list indexer definitions.

//! The definition catalog: Prowlarr's Cardigann definitions, downloaded from its definition
//! server and cached under `<config>/definitions`. Your own definitions in
//! `<config>/definitions/custom/*.yml` are listed too and take precedence.

use super::definition::Definition;
use anyhow::{Context, anyhow};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime};
use tokio::sync::RwLock;

const SERVER: &str = "https://indexers.prowlarr.com/master/11";
const MAX_AGE: Duration = Duration::from_secs(24 * 3600);

/// One entry of the server's index, as served (settings kept as raw JSON).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexEntry {
    pub id: String,
    #[serde(default)]
    pub file: Option<String>,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub language: String,
    #[serde(default)]
    pub links: Vec<String>,
    #[serde(default)]
    pub settings: Vec<serde_json::Value>,
}

struct Catalog {
    dir: PathBuf,
    index: RwLock<Option<(SystemTime, Vec<IndexEntry>)>>,
    defs: RwLock<HashMap<String, (SystemTime, Arc<Definition>)>>,
}

static CATALOG: OnceLock<Catalog> = OnceLock::new();

pub fn init(config_dir: &std::path::Path) {
    let dir = config_dir.join("definitions");
    let _ = std::fs::create_dir_all(dir.join("custom"));
    let _ = CATALOG.set(Catalog { dir, index: RwLock::new(None), defs: RwLock::new(HashMap::new()) });
}

fn cat() -> anyhow::Result<&'static Catalog> {
    CATALOG.get().ok_or_else(|| anyhow!("definition catalog not initialised"))
}

fn age(t: SystemTime) -> Duration {
    SystemTime::now().duration_since(t).unwrap_or_default()
}

fn modified(p: &std::path::Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// All catalog entries, refreshing from the server at most once a day.
pub async fn entries(http: &reqwest::Client) -> anyhow::Result<Vec<IndexEntry>> {
    let c = cat()?;
    if let Some((t, list)) = c.index.read().await.as_ref()
        && age(*t) < MAX_AGE
    {
        return Ok(with_custom(c, list.clone()).await);
    }
    let cached = c.dir.join("index.json");
    let fresh_on_disk = modified(&cached).is_some_and(|t| age(t) < MAX_AGE);
    let list = if fresh_on_disk {
        read_index(&cached).await?
    } else {
        match download_index(http).await {
            Ok(list) => {
                let _ = tokio::fs::write(&cached, serde_json::to_vec(&list)?).await;
                list
            }
            Err(e) => {
                tracing::warn!("definition catalog: {e:#}; using the cached copy");
                read_index(&cached).await.context("no cached definition catalog")?
            }
        }
    };
    *c.index.write().await = Some((SystemTime::now(), list.clone()));
    Ok(with_custom(c, list).await)
}

/// Force a refresh of the index and of every cached definition (daily task).
pub async fn refresh(http: &reqwest::Client) -> anyhow::Result<usize> {
    let c = cat()?;
    let list = download_index(http).await?;
    tokio::fs::write(c.dir.join("index.json"), serde_json::to_vec(&list)?).await?;
    *c.index.write().await = Some((SystemTime::now(), list.clone()));
    // re-download definitions that are in use (cached), so fixes arrive
    let ids: Vec<String> = c.defs.read().await.keys().cloned().collect();
    for id in ids {
        if let Err(e) = download_definition(http, c, &id, &list).await {
            tracing::warn!("definition {id}: {e:#}");
        }
    }
    Ok(list.len())
}

async fn read_index(p: &std::path::Path) -> anyhow::Result<Vec<IndexEntry>> {
    Ok(serde_json::from_slice(&tokio::fs::read(p).await?)?)
}

async fn download_index(http: &reqwest::Client) -> anyhow::Result<Vec<IndexEntry>> {
    let resp = http.get(SERVER).timeout(Duration::from_secs(60)).send().await.context("definition server unreachable")?;
    if !resp.status().is_success() {
        anyhow::bail!("definition server returned {}", resp.status());
    }
    let mut list: Vec<IndexEntry> = resp.json().await.context("definition server sent an unexpected index")?;
    list.retain(|e| e.file.is_some());
    list.sort_by_key(|e| e.name.to_lowercase());
    Ok(list)
}

async fn with_custom(c: &Catalog, mut list: Vec<IndexEntry>) -> Vec<IndexEntry> {
    for (id, d) in custom_definitions(c).await {
        list.retain(|e| e.id != id);
        list.push(IndexEntry {
            id: d.id.clone(),
            file: None,
            name: d.name.clone(),
            description: d.description.clone(),
            kind: d.kind.clone(),
            language: d.language.clone(),
            links: d.links.clone(),
            settings: d.settings.iter().map(setting_json).collect(),
        });
    }
    list.sort_by_key(|e| e.name.to_lowercase());
    list
}

async fn custom_definitions(c: &Catalog) -> Vec<(String, Definition)> {
    let mut out = Vec::new();
    let Ok(mut rd) = tokio::fs::read_dir(c.dir.join("custom")).await else { return out };
    while let Ok(Some(e)) = rd.next_entry().await {
        let p = e.path();
        if !matches!(p.extension().and_then(|x| x.to_str()), Some("yml" | "yaml")) {
            continue;
        }
        match tokio::fs::read_to_string(&p).await.map_err(anyhow::Error::from).and_then(|s| Definition::parse(&s)) {
            Ok(d) => out.push((d.id.clone(), d)),
            Err(e) => tracing::warn!("custom definition {}: {e:#}", p.display()),
        }
    }
    out
}

fn setting_json(s: &super::definition::Setting) -> serde_json::Value {
    let options: serde_json::Map<String, serde_json::Value> = s.options.iter().map(|(k, v)| (k.clone(), serde_json::Value::String(v.clone()))).collect();
    serde_json::json!({
        "name": s.name,
        "type": s.kind,
        "label": s.label,
        "default": s.default.as_ref().map(|d| serde_json::to_value(d).unwrap_or_default()),
        "defaults": s.defaults.as_ref().map(|d| serde_json::to_value(d).unwrap_or_default()),
        "options": if options.is_empty() { serde_json::Value::Null } else { serde_json::Value::Object(options) },
    })
}

/// A definition by id: custom file, memory, fresh disk cache, server, then stale disk cache.
pub async fn definition(http: &reqwest::Client, id: &str) -> anyhow::Result<Arc<Definition>> {
    let c = cat()?;
    let custom = c.dir.join("custom").join(format!("{id}.yml"));
    if custom.exists() {
        return Ok(Arc::new(Definition::parse(&tokio::fs::read_to_string(&custom).await?).with_context(|| format!("custom definition {id}"))?));
    }
    if let Some((t, d)) = c.defs.read().await.get(id)
        && age(*t) < MAX_AGE
    {
        return Ok(d.clone());
    }
    let cached = cache_path(c, id)?;
    if let Some(t) = modified(&cached).filter(|t| age(*t) < MAX_AGE) {
        let d = Arc::new(Definition::parse(&tokio::fs::read_to_string(&cached).await?)?);
        c.defs.write().await.insert(id.to_string(), (t, d.clone()));
        return Ok(d);
    }
    let list = entries(http).await.unwrap_or_default();
    match download_definition(http, c, id, &list).await {
        Ok(d) => Ok(d),
        Err(e) if cached.exists() => {
            tracing::warn!("definition {id}: {e:#}; using the cached copy");
            let d = Arc::new(Definition::parse(&tokio::fs::read_to_string(&cached).await?)?);
            c.defs.write().await.insert(id.to_string(), (SystemTime::now(), d.clone()));
            Ok(d)
        }
        Err(e) => Err(e),
    }
}

fn cache_path(c: &Catalog, id: &str) -> anyhow::Result<PathBuf> {
    if id.is_empty() || !id.chars().all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.')) || id.contains("..") {
        anyhow::bail!("invalid definition id {id:?}");
    }
    Ok(c.dir.join(format!("{id}.yml")))
}

async fn download_definition(http: &reqwest::Client, c: &Catalog, id: &str, list: &[IndexEntry]) -> anyhow::Result<Arc<Definition>> {
    let path = cache_path(c, id)?;
    let file = list.iter().find(|e| e.id == id).and_then(|e| e.file.clone()).unwrap_or_else(|| id.to_string());
    let resp = http.get(format!("{SERVER}/{file}")).timeout(Duration::from_secs(60)).send().await.context("definition server unreachable")?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        anyhow::bail!("{id} is no longer in the definition catalog (the site may have been removed)");
    }
    if !resp.status().is_success() {
        anyhow::bail!("definition server returned {}", resp.status());
    }
    let yaml = resp.text().await?;
    let d = Arc::new(Definition::parse(&yaml).with_context(|| format!("definition {id}"))?);
    tokio::fs::write(&path, &yaml).await?;
    c.defs.write().await.insert(id.to_string(), (SystemTime::now(), d.clone()));
    Ok(d)
}

// ---------------------------------------------------------------- API shape

#[derive(Debug, Clone, Serialize)]
pub struct CatalogEntry {
    pub id: String,
    pub name: String,
    pub description: String,
    pub language: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub links: Vec<String>,
    pub settings: Vec<SettingView>,
    pub supported: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SettingView {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub label: Option<String>,
    pub default: serde_json::Value,
    pub options: Option<Vec<OptionView>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct OptionView {
    pub value: String,
    pub label: String,
}

impl From<IndexEntry> for CatalogEntry {
    fn from(e: IndexEntry) -> Self {
        let settings = e
            .settings
            .iter()
            .filter_map(|s| {
                let name = s.get("name")?.as_str()?.to_string();
                let kind = s.get("type").and_then(|t| t.as_str()).unwrap_or("text").to_string();
                let options = s.get("options").and_then(|o| o.as_object()).map(|m| {
                    m.iter().map(|(k, v)| OptionView { value: k.clone(), label: v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()) }).collect()
                });
                let default = match kind.as_str() {
                    "multi-select" => s.get("defaults").cloned().filter(|d| !d.is_null()).unwrap_or_else(|| serde_json::json!([])),
                    "checkbox" => serde_json::Value::Bool(s.get("default").is_some_and(truthy)),
                    _ => match s.get("default") {
                        Some(serde_json::Value::String(v)) => serde_json::Value::String(v.clone()),
                        Some(serde_json::Value::Null) | None => serde_json::Value::Null,
                        Some(other) => serde_json::Value::String(other.to_string()),
                    },
                };
                Some(SettingView { name, kind, label: s.get("label").and_then(|l| l.as_str()).map(str::to_string), default, options })
            })
            .collect();
        CatalogEntry {
            supported: e.kind == "public",
            id: e.id,
            name: e.name,
            description: e.description,
            language: e.language,
            kind: e.kind,
            links: e.links,
            settings,
        }
    }
}

fn truthy(v: &serde_json::Value) -> bool {
    match v {
        serde_json::Value::Bool(b) => *b,
        serde_json::Value::String(s) => s.eq_ignore_ascii_case("true"),
        serde_json::Value::Number(n) => n.as_i64().is_some_and(|n| n != 0),
        _ => false,
    }
}
