// crates/blofish-server/src/hunter.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Slowly searches for missing items and quality upgrades within an hourly budget.

//! The hunter (Newtarr-style): slowly search for missing items and quality upgrades,
//! a few at a time, within an hourly budget so indexers are not hammered.

use crate::db;
use crate::library::{self, EpisodeRow, MovieRow, QualityProfile};
use crate::search::{self, Source, TvScope, episode_wanted};
use crate::state::AppState;
use rand::seq::SliceRandom;
use std::collections::{HashMap, HashSet};

/// Don't search the same item again within this many hours.
const RESEARCH_HOURS: i64 = 12;

pub async fn searches_last_hour(state: &AppState) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM search_log WHERE source = 'hunter' AND created_at > ?")
        .bind(db::ago(chrono::Duration::hours(1)))
        .fetch_one(&state.db)
        .await
        .unwrap_or(0)
}

pub async fn last_run(state: &AppState) -> Option<String> {
    sqlx::query_scalar("SELECT MAX(created_at) FROM search_log WHERE source = 'hunter'").fetch_one(&state.db).await.ok().flatten()
}

enum Item {
    Movie(MovieRow),
    Episode(EpisodeRow),
    Album(crate::music::AlbumRow, String),
    Book(crate::books::BookRow, String),
}

pub async fn run(state: &AppState) -> anyhow::Result<String> {
    let s = state.settings().await;
    let mut budget = (s.hunter_max_searches_per_hour as i64 - searches_last_hour(state).await).max(0);
    if budget == 0 {
        return Ok("hourly search budget used up".into());
    }
    let cutoff = db::ago(chrono::Duration::hours(RESEARCH_HOURS));
    let profiles: HashMap<i64, QualityProfile> = library::profiles(&state.db).await?.into_iter().map(|p| (p.id, p)).collect();
    let dl_movies: HashSet<i64> = library::active_download_movie_ids(&state.db).await?.into_iter().collect();
    let dl_eps: HashSet<i64> = library::downloading_episode_ids(&state.db).await?.into_iter().collect();

    let movies: Vec<MovieRow> = sqlx::query_as("SELECT * FROM movies WHERE monitored = 1 AND (last_search_at IS NULL OR last_search_at < ?)")
        .bind(&cutoff)
        .fetch_all(&state.db)
        .await?;
    let episodes: Vec<(EpisodeRow, i64)> = {
        let rows: Vec<EpisodeRow> = sqlx::query_as(
            "SELECT e.* FROM episodes e JOIN series s ON s.id = e.series_id
             WHERE s.monitored = 1 AND e.monitored = 1 AND e.season > 0 AND (e.last_search_at IS NULL OR e.last_search_at < ?)",
        )
        .bind(&cutoff)
        .fetch_all(&state.db)
        .await?;
        let series_profiles: HashMap<i64, i64> =
            sqlx::query_as::<_, (i64, i64)>("SELECT id, quality_profile_id FROM series").fetch_all(&state.db).await?.into_iter().collect();
        rows.into_iter().filter(|e| e.aired()).filter_map(|e| series_profiles.get(&e.series_id).map(|p| (e.clone(), *p))).collect()
    };

    let mut missing: Vec<Item> = Vec::new();
    let mut upgrades: Vec<Item> = Vec::new();
    for m in movies.into_iter().filter(|m| !dl_movies.contains(&m.id)) {
        match (&m.file_path, profiles.get(&m.quality_profile_id)) {
            (None, _) => missing.push(Item::Movie(m)),
            (Some(_), Some(p)) if p.wants_upgrade(m.file_quality.as_deref().unwrap_or("unknown")) => upgrades.push(Item::Movie(m)),
            _ => {}
        }
    }
    for (e, pid) in episodes.into_iter().filter(|(e, _)| !dl_eps.contains(&e.id)) {
        let Some(p) = profiles.get(&pid) else { continue };
        if e.file_path.is_none() {
            missing.push(Item::Episode(e));
        } else if episode_wanted(&e, p) {
            upgrades.push(Item::Episode(e));
        }
    }
    // Albums: monitored and out, missing tracks or below the cutoff, not searched lately.
    let busy_albums: HashSet<i64> = crate::music::downloading_album_ids(&state.db).await?.into_iter().collect();
    let fresh = |a: &crate::music::AlbumRow| !busy_albums.contains(&a.id) && a.last_search_at.as_deref().is_none_or(|t| t < cutoff.as_str());
    for (a, artist, _) in crate::music::wanted_albums(&state.db, false).await?.into_iter().filter(|(a, _, _)| fresh(a)) {
        missing.push(Item::Album(a, artist.name));
    }
    for (a, artist, _) in crate::music::wanted_albums(&state.db, true).await?.into_iter().filter(|(a, _, _)| fresh(a)) {
        upgrades.push(Item::Album(a, artist.name));
    }
    // Books and audiobooks, the same way.
    let busy_books: HashSet<i64> = crate::books::downloading_book_ids(&state.db).await?.into_iter().collect();
    let fresh_book = |b: &crate::books::BookRow| !busy_books.contains(&b.id) && b.last_search_at.as_deref().is_none_or(|t| t < cutoff.as_str());
    for (b, a) in crate::books::wanted_books(&state.db, false).await?.into_iter().filter(|(b, _)| fresh_book(b)) {
        missing.push(Item::Book(b, a.name));
    }
    for (b, a) in crate::books::wanted_books(&state.db, true).await?.into_iter().filter(|(b, _)| fresh_book(b)) {
        upgrades.push(Item::Book(b, a.name));
    }
    {
        let mut rng = rand::thread_rng();
        missing.shuffle(&mut rng);
        upgrades.shuffle(&mut rng);
    }
    let picks: Vec<Item> =
        missing.into_iter().take(s.hunter_missing_per_run as usize).chain(upgrades.into_iter().take(s.hunter_upgrades_per_run as usize)).collect();
    if picks.is_empty() {
        return Ok("nothing to hunt".into());
    }
    let mut log = Vec::new();
    let mut searched_seasons: HashSet<(i64, i64)> = HashSet::new();
    for item in picks {
        if budget <= 0 {
            log.push("budget reached".to_string());
            break;
        }
        match item {
            Item::Movie(m) => {
                budget -= 1;
                match search::search_movie(state, m.id, Source::Hunter).await {
                    Ok((_, msg)) => log.push(format!("{}: {msg}", m.display())),
                    Err(e) => log.push(format!("{}: {e}", m.display())),
                }
            }
            Item::Book(b, author) => {
                budget -= 1;
                let label = format!("{author} - {}", b.title);
                match search::search_book(state, b.id, Source::Hunter).await {
                    Ok((_, msg)) => log.push(format!("{label}: {msg}")),
                    Err(e) => log.push(format!("{label}: {e}")),
                }
            }
            Item::Album(a, artist) => {
                budget -= 1;
                let label = format!("{artist} - {}", a.display());
                match search::search_album(state, a.id, Source::Hunter).await {
                    Ok((_, msg)) => log.push(format!("{label}: {msg}")),
                    Err(e) => log.push(format!("{label}: {e}")),
                }
            }
            Item::Episode(e) => {
                if !searched_seasons.insert((e.series_id, e.season)) {
                    continue;
                }
                // Many missing in a fully aired season → one season search (packs) instead of single episodes.
                let season_eps: Vec<EpisodeRow> = library::episodes(&state.db, e.series_id).await?.into_iter().filter(|x| x.season == e.season).collect();
                let missing_in_season = season_eps.iter().filter(|x| x.monitored && x.aired() && x.file_path.is_none()).count();
                let whole = season_eps.iter().all(|x| x.aired()) && missing_in_season >= 3 && e.file_path.is_none();
                let scope = if whole { TvScope { season: Some(e.season), episode_id: None } } else { TvScope { season: None, episode_id: Some(e.id) } };
                budget -= 1;
                let name =
                    sqlx::query_scalar::<_, String>("SELECT title FROM series WHERE id = ?").bind(e.series_id).fetch_one(&state.db).await.unwrap_or_default();
                let label = if whole { format!("{name} Season {}", e.season) } else { format!("{name} {}", e.code()) };
                match search::search_series(state, e.series_id, scope, Source::Hunter).await {
                    Ok((_, msg)) => log.push(format!("{label}: {msg}")),
                    Err(err) => log.push(format!("{label}: {err}")),
                }
                sqlx::query("UPDATE episodes SET last_search_at = ? WHERE id = ?").bind(db::now()).bind(e.id).execute(&state.db).await?;
            }
        }
    }
    Ok(log.join(" | "))
}
