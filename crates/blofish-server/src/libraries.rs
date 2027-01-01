// crates/blofish-server/src/libraries.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Libraries as named sets of root folders, with rules that route new titles.

//! Libraries: named collections of root folders of one kind, like Plex libraries. A title belongs
//! to the library its root folder is in. New titles are routed by each library's rules (TMDB
//! genres, original language, keywords, age rating); titles no rule claims go to the kind's
//! default library ("Movies", "TV"). Libraries without a root folder take nothing.

use crate::error::{AppError, AppResult, bad};
use crate::library::RootFolder;
use crate::state::AppState;
use crate::tmdb_details::{Details, Facts};
use serde::Deserialize;
use sqlx::SqlitePool;

pub use libfish_model::{KINDS, Library, Rule};

/// Icons a library can use (names in the web app's icon set).
pub const ICONS: &[&str] = &["movies", "tv", "music", "headphones", "book", "star", "kids", "cloud", "disc", "ticket", "tag", "pulse", "grid"];

/// The kind of quality profile a library of this kind uses.
pub fn profile_kind(kind: &str) -> &'static str {
    match kind {
        "music" => "audio",
        "book" => "ebook",
        "audiobook" => "audiobook",
        _ => "video",
    }
}

async fn check_profile(db: &SqlitePool, kind: &str, id: Option<i64>) -> AppResult<()> {
    let Some(id) = id else { return Ok(()) };
    let p = crate::library::profile(db, id).await.map_err(|_| bad("unknown quality profile"))?;
    if p.kind != profile_kind(kind) {
        let noun = |k: &str| {
            match k {
                "audio" => "music",
                k => k,
            }
            .to_string()
        };
        return Err(bad(format!("{} is a {} profile: this library needs a {} one", p.name, noun(&p.kind), noun(profile_kind(kind)))));
    }
    Ok(())
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct Row {
    id: i64,
    name: String,
    slug: String,
    kind: String,
    icon: String,
    position: i64,
    is_default: bool,
    anime: bool,
    quality_profile_id: Option<i64>,
    rules: String,
    built_in: bool,
}

/// Whether a title's TMDB facts let it into a library.
pub trait Matches {
    fn matches(&self, f: &Facts) -> bool;
}

impl Matches for Rule {
    fn matches(&self, f: &Facts) -> bool {
        let any = |want: &[String], have: &[String]| want.is_empty() || want.iter().any(|w| have.iter().any(|h| h.trim().eq_ignore_ascii_case(w.trim())));
        let one = |v: &Option<String>| v.iter().cloned().collect::<Vec<_>>();
        !self.is_empty()
            && any(&self.genres, &f.genres)
            && any(&self.languages, &one(&f.language))
            && any(&self.keywords, &f.keywords)
            && any(&self.certifications, &one(&f.certification))
    }
}

impl Matches for Library {
    fn matches(&self, f: &Facts) -> bool {
        self.rules.iter().any(|r| r.matches(f))
    }
}

fn from_row(r: Row, roots: &[RootFolder]) -> Library {
    Library {
        root_folders: roots.iter().filter(|f| f.library_id == Some(r.id)).cloned().collect(),
        rules: serde_json::from_str(&r.rules).unwrap_or_default(),
        id: r.id,
        name: r.name,
        slug: r.slug,
        kind: r.kind,
        icon: r.icon,
        position: r.position,
        is_default: r.is_default,
        anime: r.anime,
        quality_profile_id: r.quality_profile_id,
        built_in: r.built_in,
    }
}

/// Every library, in sidebar order, with its root folders.
pub async fn all(db: &SqlitePool) -> AppResult<Vec<Library>> {
    let rows: Vec<Row> = sqlx::query_as("SELECT * FROM libraries ORDER BY position, name").fetch_all(db).await?;
    let roots: Vec<RootFolder> = sqlx::query_as("SELECT id, path, media_type, library_id FROM root_folders ORDER BY path").fetch_all(db).await?;
    Ok(rows.into_iter().map(|r| from_row(r, &roots)).collect())
}

pub async fn get(db: &SqlitePool, id: i64) -> AppResult<Library> {
    all(db).await?.into_iter().find(|l| l.id == id).ok_or(AppError::NotFound)
}

/// The library a root folder belongs to.
pub async fn of_root(db: &SqlitePool, root_folder_id: i64) -> AppResult<Option<Library>> {
    Ok(all(db).await?.into_iter().find(|l| l.root_folders.iter().any(|r| r.id == root_folder_id)))
}

/// Where a title of this kind with these facts goes: the first library (in order) whose rules
/// match, else the kind's default library. Only libraries with a root folder count.
pub fn route<'a>(libs: &'a [Library], kind: &str, facts: Option<&Facts>) -> Option<&'a Library> {
    let usable: Vec<&Library> = libs.iter().filter(|l| l.kind == kind && !l.root_folders.is_empty()).collect();
    facts
        .and_then(|f| usable.iter().find(|l| !l.is_default && l.matches(f)).copied())
        .or_else(|| usable.iter().find(|l| l.is_default).copied())
        .or_else(|| usable.first().copied())
}

/// TMDB facts for a title (one details request).
pub async fn facts_for(state: &AppState, kind: &str, tmdb_id: i64) -> anyhow::Result<Facts> {
    let region = state.settings().await.region;
    let tmdb = state.tmdb().await;
    let raw = if kind == "tv" { tmdb.tv_details(tmdb_id).await? } else { tmdb.movie_details(tmdb_id).await? };
    Ok(raw.facts(kind, &region))
}

/// Where a new title goes: an explicit library, or the routed one. Returns the root folder and
/// the library's default quality profile (if it has one).
pub async fn destination(state: &AppState, kind: &str, tmdb_id: i64, library_id: Option<i64>) -> AppResult<(i64, Option<i64>)> {
    let libs = all(&state.db).await?;
    let lib = match library_id {
        Some(id) => Some(libs.iter().find(|l| l.id == id && l.kind == kind).ok_or_else(|| bad("no such library for this kind of title"))?),
        None => {
            let facts = facts_for(state, kind, tmdb_id).await.ok();
            route(&libs, kind, facts.as_ref())
        }
    };
    let lib = lib.ok_or_else(|| {
        bad(format!(
            "add a {} root folder first (Settings → Libraries)",
            match kind {
                "tv" => "series",
                "music" => "music",
                _ => "movie",
            }
        ))
    })?;
    let root = lib.root_folders.first().ok_or_else(|| bad(format!("{} has no root folder yet (Settings → Libraries)", lib.name)))?;
    Ok((root.id, lib.quality_profile_id))
}

/// Remember a title's facts (for sorting existing titles into libraries).
pub async fn store_facts(db: &SqlitePool, kind: &str, id: i64, facts: &Facts) -> AppResult<()> {
    let table = if kind == "tv" { "series" } else { "movies" };
    sqlx::query(&format!("UPDATE {table} SET facts = ? WHERE id = ?")).bind(serde_json::to_string(facts).unwrap()).bind(id).execute(db).await?;
    Ok(())
}

/// Task: look up the facts of titles that don't have them yet (a few at a time, so a big library
/// is done in minutes without hammering TMDB).
pub async fn fill_facts(state: &AppState) -> anyhow::Result<String> {
    use futures::stream::{self, StreamExt};
    let mut done = 0;
    let mut failed = 0;
    for (kind, table) in [("movie", "movies"), ("tv", "series")] {
        let todo: Vec<(i64, i64)> =
            sqlx::query_as(&format!("SELECT id, tmdb_id FROM {table} WHERE facts IS NULL AND tmdb_id IS NOT NULL ORDER BY id LIMIT 5000"))
                .fetch_all(&state.db)
                .await?;
        let results: Vec<(i64, anyhow::Result<Facts>)> =
            stream::iter(todo).map(|(id, tmdb_id)| async move { (id, facts_for(state, kind, tmdb_id).await) }).buffer_unordered(8).collect().await;
        for (id, r) in results {
            match r {
                Ok(f) => {
                    store_facts(&state.db, kind, id, &f).await?;
                    done += 1;
                }
                Err(e) => {
                    failed += 1;
                    tracing::debug!("facts for {kind} #{id}: {e:#}");
                }
            }
        }
    }
    let left: i64 = sqlx::query_scalar("SELECT (SELECT COUNT(*) FROM movies WHERE facts IS NULL) + (SELECT COUNT(*) FROM series WHERE facts IS NULL)")
        .fetch_one(&state.db)
        .await?;
    Ok(match (done, failed, left) {
        (0, 0, 0) => "all titles looked up".into(),
        _ => format!("{done} looked up, {failed} failed, {left} to go"),
    })
}

// ------------------------------------------------------------------ changes

#[derive(Debug, Deserialize)]
pub struct NewLibrary {
    pub name: String,
    pub kind: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub anime: bool,
    #[serde(default)]
    pub quality_profile_id: Option<i64>,
    #[serde(default)]
    pub rules: Vec<Rule>,
    #[serde(default)]
    pub position: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct LibraryUpdate {
    pub name: Option<String>,
    pub icon: Option<String>,
    pub anime: Option<bool>,
    /// `Some(None)` clears it: send `null`.
    #[serde(default, deserialize_with = "double_option")]
    pub quality_profile_id: Option<Option<i64>>,
    pub rules: Option<Vec<Rule>>,
    pub position: Option<i64>,
    pub is_default: Option<bool>,
}

fn double_option<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<i64>>, D::Error> {
    Ok(Some(Option::deserialize(d)?))
}

pub fn slugify(name: &str) -> String {
    let s: String = name.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { '-' }).collect();
    s.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-")
}

fn check_name(name: &str) -> AppResult<String> {
    let name = name.trim();
    if name.is_empty() || name.len() > 60 {
        return Err(bad("a library needs a name (up to 60 characters)"));
    }
    if slugify(name).is_empty() {
        return Err(bad("a library name needs a letter or digit"));
    }
    Ok(name.to_string())
}

fn check_icon(icon: &str) -> AppResult<()> {
    if ICONS.contains(&icon) { Ok(()) } else { Err(bad(format!("unknown icon {icon}"))) }
}

fn clean_rules(rules: Vec<Rule>) -> Vec<Rule> {
    let tidy = |v: Vec<String>| v.into_iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect::<Vec<_>>();
    rules
        .into_iter()
        .map(|r| Rule {
            genres: tidy(r.genres),
            languages: tidy(r.languages).into_iter().map(|l| l.to_lowercase()).collect(),
            keywords: tidy(r.keywords),
            certifications: tidy(r.certifications),
        })
        .filter(|r| !r.is_empty())
        .collect()
}

async fn unique_slug(db: &SqlitePool, name: &str, except: Option<i64>) -> AppResult<String> {
    let base = slugify(name);
    let mut slug = base.clone();
    let mut n = 2;
    while sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM libraries WHERE slug = ? AND id != ?").bind(&slug).bind(except.unwrap_or(-1)).fetch_one(db).await?
        > 0
    {
        slug = format!("{base}-{n}");
        n += 1;
    }
    Ok(slug)
}

pub async fn create(db: &SqlitePool, n: NewLibrary) -> AppResult<Library> {
    let name = check_name(&n.name)?;
    if !KINDS.contains(&n.kind.as_str()) {
        return Err(bad(format!("kind must be one of {}", KINDS.join(", "))));
    }
    let icon = n.icon.unwrap_or_else(|| match n.kind.as_str() {
        "tv" => "tv".into(),
        "music" => "music".into(),
        "audiobook" => "headphones".into(),
        "book" => "book".into(),
        _ => "movies".into(),
    });
    check_icon(&icon)?;
    check_profile(db, &n.kind, n.quality_profile_id).await?;
    let slug = unique_slug(db, &name, None).await?;
    // The first library of a kind is its default.
    let has_default: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM libraries WHERE kind = ? AND is_default = 1").bind(&n.kind).fetch_one(db).await?;
    let id = sqlx::query(
        "INSERT INTO libraries (name, slug, kind, icon, position, is_default, anime, quality_profile_id, rules, built_in) VALUES (?,?,?,?,?,?,?,?,?,0)",
    )
    .bind(&name)
    .bind(&slug)
    .bind(&n.kind)
    .bind(&icon)
    .bind(n.position.unwrap_or(50))
    .bind(has_default == 0)
    .bind(n.anime && n.kind == "tv")
    .bind(n.quality_profile_id)
    .bind(serde_json::to_string(&clean_rules(n.rules)).unwrap())
    .execute(db)
    .await
    .map_err(|e| if e.to_string().contains("UNIQUE") { bad(format!("there is already a library called {name}")) } else { e.into() })?
    .last_insert_rowid();
    get(db, id).await
}

pub async fn update(db: &SqlitePool, id: i64, u: LibraryUpdate) -> AppResult<Library> {
    let lib = get(db, id).await?;
    let name = match &u.name {
        Some(n) => check_name(n)?,
        None => lib.name.clone(),
    };
    let slug = if name != lib.name { unique_slug(db, &name, Some(id)).await? } else { lib.slug.clone() };
    let icon = u.icon.unwrap_or(lib.icon);
    check_icon(&icon)?;
    let rules = u.rules.map(clean_rules).unwrap_or(lib.rules);
    let profile = u.quality_profile_id.unwrap_or(lib.quality_profile_id);
    check_profile(db, &lib.kind, profile).await?;
    // One default per kind: making this one the default takes it from the other.
    let is_default = match u.is_default {
        Some(false) if lib.is_default => return Err(bad("make another library the default instead")),
        Some(d) => d,
        None => lib.is_default,
    };
    if is_default && !lib.is_default {
        sqlx::query("UPDATE libraries SET is_default = 0 WHERE kind = ?").bind(&lib.kind).execute(db).await?;
    }
    sqlx::query("UPDATE libraries SET name = ?, slug = ?, icon = ?, anime = ?, quality_profile_id = ?, rules = ?, position = ?, is_default = ? WHERE id = ?")
        .bind(&name)
        .bind(&slug)
        .bind(&icon)
        .bind(u.anime.unwrap_or(lib.anime) && lib.kind == "tv")
        .bind(profile)
        .bind(serde_json::to_string(&rules).unwrap())
        .bind(u.position.unwrap_or(lib.position))
        .bind(is_default)
        .bind(id)
        .execute(db)
        .await
        .map_err(|e| if e.to_string().contains("UNIQUE") { bad(format!("there is already a library called {name}")) } else { e.into() })?;
    get(db, id).await
}

pub async fn delete(db: &SqlitePool, id: i64) -> AppResult<()> {
    let lib = get(db, id).await?;
    if !lib.root_folders.is_empty() {
        return Err(bad(format!("remove {}'s root folders first", lib.name)));
    }
    if lib.is_default {
        return Err(bad("make another library the default first"));
    }
    sqlx::query("DELETE FROM libraries WHERE id = ?").bind(id).execute(db).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lib(id: i64, kind: &str, default: bool, rules: Vec<Rule>, roots: bool) -> Library {
        Library {
            id,
            name: format!("L{id}"),
            slug: format!("l{id}"),
            kind: kind.into(),
            icon: "movies".into(),
            position: id,
            is_default: default,
            anime: false,
            quality_profile_id: None,
            rules,
            built_in: false,
            root_folders: if roots {
                vec![RootFolder { id, path: format!("/r{id}"), media_type: kind.into(), library_id: Some(id), free_space: None }]
            } else {
                vec![]
            },
        }
    }

    fn facts(genres: &[&str], lang: &str, keywords: &[&str], cert: Option<&str>) -> Facts {
        Facts {
            genres: genres.iter().map(|s| s.to_string()).collect(),
            language: Some(lang.into()),
            keywords: keywords.iter().map(|s| s.to_string()).collect(),
            certification: cert.map(String::from),
        }
    }

    #[test]
    fn rules() {
        let anime = Rule { genres: vec!["Animation".into()], languages: vec!["ja".into()], ..Default::default() };
        assert!(anime.matches(&facts(&["Adventure", "Animation"], "ja", &[], None)));
        assert!(!anime.matches(&facts(&["Animation"], "en", &[], None)), "every list must match");
        assert!(!Rule::default().matches(&facts(&["Animation"], "ja", &[], None)), "an empty rule matches nothing");
        let standup = Rule { keywords: vec!["Stand-up Comedy".into()], ..Default::default() };
        assert!(standup.matches(&facts(&["Comedy"], "en", &["stand-up comedy"], Some("R"))), "case-insensitive");
    }

    #[test]
    fn routing() {
        let anime = Rule { genres: vec!["Animation".into()], languages: vec!["ja".into()], ..Default::default() };
        let docs = Rule { genres: vec!["Documentary".into()], ..Default::default() };
        let libs = vec![
            lib(1, "movie", false, vec![anime.clone()], true),
            lib(2, "movie", false, vec![docs], false),
            lib(3, "movie", true, vec![], true),
            lib(4, "tv", true, vec![], true),
        ];
        let mononoke = facts(&["Animation"], "ja", &[], None);
        assert_eq!(route(&libs, "movie", Some(&mononoke)).map(|l| l.id), Some(1));
        // Documentaries has no root folder yet: the default takes it.
        assert_eq!(route(&libs, "movie", Some(&facts(&["Documentary"], "en", &[], None))).map(|l| l.id), Some(3));
        assert_eq!(route(&libs, "movie", None).map(|l| l.id), Some(3));
        assert_eq!(route(&libs, "tv", Some(&mononoke)).map(|l| l.id), Some(4), "rules only within the kind");
        assert_eq!(route(&libs, "music", None).map(|l| l.id), None);
    }

    #[test]
    fn slugs() {
        assert_eq!(slugify("Concerts & Stand-up"), "concerts-stand-up");
        assert_eq!(slugify("  Kids TV "), "kids-tv");
    }
}
