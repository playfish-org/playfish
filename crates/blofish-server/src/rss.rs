// crates/blofish-server/src/rss.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// RSS sync that pulls recent indexer releases and grabs wanted ones.

//! RSS sync: pull each indexer's recent releases and grab anything a wanted item accepts.

use crate::decision::{self, Common, TvTarget};
use crate::indexers::{self, Query, Release};
use crate::library::{self, EpisodeRow, MovieRow, QualityProfile, SeriesRow};
use crate::music;
use crate::parser;
use crate::search::{self, GrabTarget, episode_wanted};
use crate::state::AppState;
use futures::future::join_all;
use std::collections::{HashMap, HashSet};

pub async fn sync(state: &AppState) -> anyhow::Result<String> {
    let ixs = indexers::usable(&state.db).await?;
    if ixs.is_empty() {
        return Ok("no indexers".into());
    }
    let q = Query::default();
    let results = join_all(ixs.iter().map(|ix| indexers::search(&state.db, &state.http, ix, &q))).await;
    let seen: HashSet<String> =
        sqlx::query_scalar::<_, Option<String>>("SELECT guid FROM downloads").fetch_all(&state.db).await?.into_iter().flatten().collect();
    let releases: Vec<Release> = results.into_iter().flatten().flatten().filter(|r| !seen.contains(&r.guid)).collect();
    let total = releases.len();

    let profiles: HashMap<i64, QualityProfile> = library::profiles(&state.db).await?.into_iter().map(|p| (p.id, p)).collect();
    let bl = search::blocklist(state).await?;
    let min_seeders = state.settings().await.min_seeders as i64;
    let downloading_movies = library::active_download_movie_ids(&state.db).await?;
    let downloading_eps: HashSet<i64> = library::downloading_episode_ids(&state.db).await?.into_iter().collect();

    // Wanted movies
    let movies: Vec<MovieRow> = sqlx::query_as("SELECT * FROM movies WHERE monitored = 1").fetch_all(&state.db).await?;
    let movies: Vec<MovieRow> = movies
        .into_iter()
        .filter(|m| !downloading_movies.contains(&m.id))
        .filter(|m| match (&m.file_path, profiles.get(&m.quality_profile_id)) {
            (None, _) => true,
            (Some(_), Some(p)) => p.wants_upgrade(m.file_quality.as_deref().unwrap_or("unknown")),
            _ => false,
        })
        .collect();
    let series: Vec<SeriesRow> = sqlx::query_as("SELECT * FROM series WHERE monitored = 1").fetch_all(&state.db).await?;

    let mut grabbed = 0;
    // Movies
    let mut best_movie: HashMap<i64, Vec<Release>> = HashMap::new();
    for r in releases.iter().filter(|r| r.season.is_none()) {
        let p = parser::parse(&r.title);
        for m in movies.iter().filter(|m| decision::titles_match(&p.clean_title, &m.title, m.year)) {
            let Some(profile) = profiles.get(&m.quality_profile_id) else { continue };
            let c = Common { profile, blocklist: &bl, min_seeders };
            if decision::evaluate_movie(r, m, &c).is_empty() {
                let mut r = r.clone();
                r.approved = Some(true);
                best_movie.entry(m.id).or_default().push(r);
            }
        }
    }
    for (movie_id, mut rels) in best_movie {
        decision::rank(&mut rels);
        if search::grab(state, &rels[0], GrabTarget::Movie(movie_id)).await.is_ok() {
            grabbed += 1;
        }
    }

    // Series
    for s in &series {
        let Some(profile) = profiles.get(&s.quality_profile_id) else { continue };
        let mine: Vec<Release> = releases.iter().filter(|r| decision::titles_match(&parser::parse(&r.title).clean_title, &s.title, s.year)).cloned().collect();
        if mine.is_empty() {
            continue;
        }
        let eps = library::episodes(&state.db, s.id).await?;
        // Anime named by absolute number ("[Group] Show - 1071") gets its season and episodes here.
        let mut mine = mine;
        if mine.iter().any(|r| r.season.is_none()) {
            search::map_anime(&mut mine, &eps);
        }
        let candidates: Vec<&Release> = mine.iter().filter(|r| r.season.is_some()).collect();
        if candidates.is_empty() {
            continue;
        }
        let c = Common { profile, blocklist: &bl, min_seeders };
        let seasons: HashSet<i64> = candidates.iter().filter_map(|r| r.season.map(|x| x as i64)).collect();
        for season in seasons {
            let in_season: Vec<&EpisodeRow> = eps.iter().filter(|e| e.season == season).collect();
            let wanted: Vec<EpisodeRow> = in_season
                .iter()
                .filter(|e| e.monitored && e.aired() && !downloading_eps.contains(&e.id) && episode_wanted(e, profile))
                .map(|e| (*e).clone())
                .collect();
            if wanted.is_empty() {
                continue;
            }
            let aired = in_season.iter().filter(|e| e.aired()).count();
            let pack_ok = wanted.len() >= 2 && wanted.len() * 2 >= aired;
            let mut approved: Vec<Release> = Vec::new();
            for r in candidates.iter().filter(|r| r.season == Some(season as i32)) {
                let target = if r.full_season {
                    if !pack_ok {
                        continue;
                    }
                    TvTarget::Season { season, wanted: &wanted }
                } else {
                    TvTarget::Episodes(&wanted)
                };
                if decision::evaluate_tv(r, s, &target, &c).is_empty() {
                    let mut r = (*r).clone();
                    r.approved = Some(true);
                    approved.push(r);
                }
            }
            decision::rank(&mut approved);
            let mut covered: HashSet<i64> = HashSet::new();
            for r in approved {
                let ids: Vec<i64> = if r.full_season {
                    wanted.iter().map(|e| e.id).collect()
                } else {
                    wanted.iter().filter(|e| r.episodes.contains(&(e.episode as i32))).map(|e| e.id).collect()
                };
                if ids.is_empty() || ids.iter().any(|i| covered.contains(i)) {
                    continue;
                }
                if search::grab(state, &r, GrabTarget::Episodes { series_id: s.id, episode_ids: ids.clone() }).await.is_ok() {
                    grabbed += 1;
                    covered.extend(ids);
                }
            }
        }
    }
    grabbed += sync_albums(state, &releases, &profiles, &bl, min_seeders).await?;
    grabbed += sync_books(state, &releases, &profiles, &bl, min_seeders).await?;
    Ok(format!("{total} new releases, grabbed {grabbed}"))
}

/// Wanted books and audiobooks: every new release is tried against each.
async fn sync_books(
    state: &AppState,
    releases: &[Release],
    profiles: &HashMap<i64, QualityProfile>,
    bl: &decision::Blocklist,
    min_seeders: i64,
) -> anyhow::Result<usize> {
    let busy: HashSet<i64> = crate::books::downloading_book_ids(&state.db).await?.into_iter().collect();
    let wanted: Vec<_> = crate::books::wanted_books(&state.db, false)
        .await?
        .into_iter()
        .chain(crate::books::wanted_books(&state.db, true).await?)
        .filter(|(b, _)| !busy.contains(&b.id))
        .collect();
    let mut grabbed = 0;
    for (book, author) in &wanted {
        let Some(profile) = profiles.get(&author.quality_profile_id) else { continue };
        let c = Common { profile, blocklist: bl, min_seeders };
        let audiobook = author.kind == "audiobook";
        let mut approved: Vec<Release> = releases
            .iter()
            .filter(|r| r.season.is_none())
            .filter_map(|r| {
                let mut r = r.clone();
                r.quality = crate::book_release::detect_quality(&r.title, audiobook).into();
                decision::evaluate_book(&r, author, book, &c).is_empty().then(|| {
                    r.approved = Some(true);
                    r
                })
            })
            .collect();
        if approved.is_empty() {
            continue;
        }
        decision::rank(&mut approved);
        if search::grab(state, &approved[0], GrabTarget::Book { author_id: author.id, book_id: book.id }).await.is_ok() {
            grabbed += 1;
        }
    }
    Ok(grabbed)
}

/// Wanted albums: a release is tried against the albums of the artist its name starts with.
async fn sync_albums(
    state: &AppState,
    releases: &[Release],
    profiles: &HashMap<i64, QualityProfile>,
    bl: &decision::Blocklist,
    min_seeders: i64,
) -> anyhow::Result<usize> {
    let wanted = music::wanted_albums(&state.db, false).await?.into_iter().chain(music::wanted_albums(&state.db, true).await?);
    let busy: HashSet<i64> = music::downloading_album_ids(&state.db).await?.into_iter().collect();
    let mut by_album: HashMap<i64, (music::AlbumRow, music::ArtistRow, music::AlbumFiles)> = HashMap::new();
    for (a, artist, f) in wanted.filter(|(a, _, _)| !busy.contains(&a.id)) {
        by_album.insert(a.id, (a, artist, f));
    }
    if by_album.is_empty() {
        return Ok(0);
    }
    let mut grabbed = 0;
    for (album, artist, files) in by_album.values() {
        let Some(profile) = profiles.get(&artist.quality_profile_id) else { continue };
        let c = Common { profile, blocklist: bl, min_seeders };
        let mut approved: Vec<Release> = releases
            .iter()
            .filter(|r| r.season.is_none())
            .filter_map(|r| {
                let mut r = r.clone();
                r.quality = crate::music_release::detect_quality(&r.title).into();
                decision::evaluate_album(&r, artist, album, files, &c).is_empty().then(|| {
                    r.approved = Some(true);
                    r
                })
            })
            .collect();
        if approved.is_empty() {
            continue;
        }
        decision::rank(&mut approved);
        if search::grab(state, &approved[0], GrabTarget::Album { artist_id: artist.id, album_id: album.id }).await.is_ok() {
            grabbed += 1;
        }
    }
    Ok(grabbed)
}
