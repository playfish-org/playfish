// crates/blofish-server/src/search.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Searches indexers for library items and grabs the chosen releases.

//! Searching indexers for library items and grabbing releases.

use crate::db;
use crate::decision::{self, Blocklist, Common, TvTarget};
use crate::error::{AppError, AppResult, bad};
use crate::history;
use crate::indexers::{self, Query, QueryKind, Release};
use crate::library::{self, EpisodeRow, MovieRow, SeriesRow};
use crate::music::{self, AlbumRow, ArtistRow};
use crate::searches::{Guard, NewSearch};
use crate::state::AppState;
use futures::future::join_all;
use std::collections::{BTreeMap, HashSet};
use torrent_api::{AddTorrent, TorrentSource};

#[derive(Debug, Clone, Copy)]
pub enum Source {
    Manual,
    Auto,
    Hunter,
}

impl Source {
    fn as_str(self) -> &'static str {
        match self {
            Source::Manual => "manual",
            Source::Auto => "auto",
            Source::Hunter => "hunter",
        }
    }
}

#[derive(Debug, Clone)]
pub enum GrabTarget {
    None,
    Movie(i64),
    Episodes { series_id: i64, episode_ids: Vec<i64> },
    Album { artist_id: i64, album_id: i64 },
    Book { author_id: i64, book_id: i64 },
}

pub async fn blocklist(state: &AppState) -> AppResult<Blocklist> {
    let entries: Vec<(String, Option<String>, Option<String>)> = sqlx::query_as("SELECT title, guid, info_hash FROM blocklist").fetch_all(&state.db).await?;
    Ok(Blocklist { entries })
}

async fn log_search(state: &AppState, source: Source) {
    let _ = sqlx::query("INSERT INTO search_log (source, created_at) VALUES (?, ?)").bind(source.as_str()).bind(db::now()).execute(&state.db).await;
}

/// Free-text-safe query string from a title.
pub fn query_title(title: &str) -> String {
    let s: String = title.chars().map(|c| if c.is_alphanumeric() || c == '\'' { c } else { ' ' }).collect();
    s.split_whitespace().collect::<Vec<_>>().join(" ").replace('\'', "")
}

/// Query every usable indexer concurrently. Failing indexers are skipped (and backed off).
pub async fn query_all(state: &AppState, q: &Query) -> AppResult<Vec<Release>> {
    let ixs = indexers::usable(&state.db).await?;
    if ixs.is_empty() {
        return Err(bad("no enabled indexers (Indexers → Add)"));
    }
    let results = join_all(ixs.iter().map(|ix| indexers::search(&state.db, &state.http, ix, q))).await;
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for r in results.into_iter().flatten() {
        for rel in r {
            if seen.insert(rel.guid.clone()) {
                out.push(rel);
            }
        }
    }
    Ok(out)
}

// ------------------------------------------------------------------ movies

pub async fn movie_releases(state: &AppState, movie_id: i64, source: Source) -> AppResult<(MovieRow, Vec<Release>)> {
    let m = library::movie_row(&state.db, movie_id).await?;
    let profile = library::profile(&state.db, m.quality_profile_id).await?;
    let q = Query {
        kind: QueryKind::Movie,
        q: Some(match m.year {
            Some(y) => format!("{} {y}", query_title(&m.title)),
            None => query_title(&m.title),
        }),
        imdb_id: m.imdb_id.clone(),
        tmdb_id: m.tmdb_id,
        ..Default::default()
    };
    log_search(state, source).await;
    let mut rels = query_all(state, &q).await?;
    let bl = blocklist(state).await?;
    let min_seeders = state.settings().await.min_seeders as i64;
    let c = Common { profile: &profile, blocklist: &bl, min_seeders };
    for r in &mut rels {
        let rej = decision::evaluate_movie(r, &m, &c);
        r.approved = Some(rej.is_empty());
        r.rejections = Some(rej);
    }
    decision::rank(&mut rels);
    sqlx::query("UPDATE movies SET last_search_at = ? WHERE id = ?").bind(db::now()).bind(m.id).execute(&state.db).await?;
    Ok((m, rels))
}

/// Automatic search: grab the best approved release, if any.
pub async fn search_movie(state: &AppState, movie_id: i64, source: Source) -> AppResult<(Option<Release>, String)> {
    if library::active_download_movie_ids(&state.db).await?.contains(&movie_id) {
        return Ok((None, "already downloading".into()));
    }
    let title = library::movie_row(&state.db, movie_id).await.map(|m| m.display()).unwrap_or_else(|_| format!("movie {movie_id}"));
    let tracked = state.searches.start(NewSearch {
        title,
        scope: None,
        media_type: "movie",
        movie_id: Some(movie_id),
        series_id: None,
        artist_id: None,
        source: source.as_str(),
    });
    let r = async {
        let (m, rels) = movie_releases(state, movie_id, source).await?;
        let total = rels.len();
        match rels.into_iter().find(|r| r.approved == Some(true)) {
            Some(best) => {
                grab(state, &best, GrabTarget::Movie(m.id)).await?;
                Ok((Some(best.clone()), format!("grabbed {}", best.title)))
            }
            None => Ok((None, format!("no acceptable release among {total} results"))),
        }
    }
    .await;
    finish(tracked, &r, |(grabbed, _)| grabbed.is_some());
    r
}

/// Record how a tracked search ended.
fn finish<T>(g: Guard, r: &AppResult<(T, String)>, grabbed: impl Fn(&(T, String)) -> bool) {
    match r {
        Ok(v) => g.finish(v.1.clone(), if grabbed(v) { "good" } else { "none" }),
        Err(e) => g.finish(e.to_string(), "error"),
    }
}

// ------------------------------------------------------------------ TV

fn tv_query(s: &SeriesRow, season: i64, episode: Option<i64>) -> Query {
    Query {
        kind: QueryKind::Tv,
        q: Some(query_title(&s.title)),
        tvdb_id: s.tvdb_id,
        imdb_id: s.imdb_id.clone(),
        season: Some(season),
        episode,
        ..Default::default()
    }
}

/// Anime series (in an anime library) are also searched the way fansub groups name them:
/// "Title 1071" for an episode, plain "Title" for a season, read by absolute number.
async fn is_anime(state: &AppState, s: &SeriesRow) -> bool {
    crate::libraries::of_root(&state.db, s.root_folder_id).await.ok().flatten().is_some_and(|l| l.anime)
}

fn anime_query(s: &SeriesRow, absolute: Option<i64>) -> Query {
    let title = query_title(&s.title);
    Query {
        kind: QueryKind::Search,
        q: Some(match absolute {
            Some(n) => format!("{title} {n:02}"),
            None => title,
        }),
        ..Default::default()
    }
}

/// Give releases named by absolute number ("[Group] Show - 1071") their season and episodes.
pub fn map_anime(rels: &mut [Release], eps: &[EpisodeRow]) {
    for r in rels.iter_mut().filter(|r| r.season.is_none()) {
        let p = crate::parser::parse(&r.title);
        if let Some((season, episodes)) = library::map_absolute(eps, &p.absolute) {
            r.season = Some(season);
            r.episodes = episodes;
        }
    }
}

async fn evaluated_tv(state: &AppState, s: &SeriesRow, q: &Query, target: &TvTarget<'_>, source: Source) -> AppResult<Vec<Release>> {
    let profile = library::profile(&state.db, s.quality_profile_id).await?;
    log_search(state, source).await;
    let mut rels = query_all(state, q).await?;
    if is_anime(state, s).await {
        let eps = library::episodes(&state.db, s.id).await?;
        let absolute = match (q.episode, q.season) {
            (Some(e), Some(se)) => eps.iter().find(|x| x.season == se && x.episode == e).and_then(|x| x.absolute_number),
            _ => None,
        };
        let seen: HashSet<String> = rels.iter().map(|r| r.guid.clone()).collect();
        if let Ok(more) = query_all(state, &anime_query(s, absolute)).await {
            rels.extend(more.into_iter().filter(|r| !seen.contains(&r.guid)));
        }
        map_anime(&mut rels, &eps);
    }
    let bl = blocklist(state).await?;
    let min_seeders = state.settings().await.min_seeders as i64;
    let c = Common { profile: &profile, blocklist: &bl, min_seeders };
    for r in &mut rels {
        let rej = decision::evaluate_tv(r, s, target, &c);
        r.approved = Some(rej.is_empty());
        r.rejections = Some(rej);
    }
    decision::rank(&mut rels);
    Ok(rels)
}

/// Interactive search for a season or one episode.
pub async fn episode_releases(state: &AppState, series_id: i64, season: i64, episode: Option<i64>) -> AppResult<Vec<Release>> {
    let s = library::series_row(&state.db, series_id).await?;
    let eps: Vec<EpisodeRow> = library::episodes(&state.db, series_id).await?.into_iter().filter(|e| e.season == season).collect();
    match episode {
        Some(n) => {
            let wanted: Vec<EpisodeRow> = eps.into_iter().filter(|e| e.episode == n).collect();
            if wanted.is_empty() {
                return Err(AppError::NotFound);
            }
            evaluated_tv(state, &s, &tv_query(&s, season, Some(n)), &TvTarget::Episodes(&wanted), Source::Manual).await
        }
        None => evaluated_tv(state, &s, &tv_query(&s, season, None), &TvTarget::Season { season, wanted: &eps }, Source::Manual).await,
    }
}

/// Whether an episode still needs a (better) file.
pub fn episode_wanted(e: &EpisodeRow, profile: &library::QualityProfile) -> bool {
    match &e.file_path {
        None => true,
        Some(_) => profile.wants_upgrade(e.file_quality.as_deref().unwrap_or("unknown")),
    }
}

pub struct TvScope {
    pub season: Option<i64>,
    pub episode_id: Option<i64>,
}

/// Automatic TV search. Prefers season packs when a whole aired season is wanted.
pub async fn search_series(state: &AppState, series_id: i64, scope: TvScope, source: Source) -> AppResult<(Vec<Release>, String)> {
    let s = library::series_row(&state.db, series_id).await?;
    let profile = library::profile(&state.db, s.quality_profile_id).await?;
    let all = library::episodes(&state.db, series_id).await?;
    let downloading: HashSet<i64> = library::downloading_episode_ids(&state.db).await?.into_iter().collect();
    let explicit = scope.episode_id.is_some();
    let wanted: Vec<EpisodeRow> = all
        .iter()
        .filter(|e| match scope.episode_id {
            Some(id) => e.id == id,
            None => e.monitored && e.season > 0 && scope.season.is_none_or(|s| s == e.season),
        })
        .filter(|e| (explicit || e.aired()) && !downloading.contains(&e.id) && episode_wanted(e, &profile))
        .cloned()
        .collect();
    if wanted.is_empty() {
        return Ok((vec![], "nothing wanted".into()));
    }
    let what = match (scope.episode_id, scope.season, wanted.as_slice()) {
        (Some(_), _, [e]) => format!("S{:02}E{:02}", e.season, e.episode),
        (_, Some(season), _) => format!("Season {season}"),
        (_, _, [e]) => format!("S{:02}E{:02}", e.season, e.episode),
        _ => format!("{} missing episodes", wanted.len()),
    };
    let tracked = state.searches.start(NewSearch {
        title: s.title.clone(),
        scope: Some(what),
        media_type: "tv",
        movie_id: None,
        series_id: Some(series_id),
        artist_id: None,
        source: source.as_str(),
    });
    let r = search_wanted(state, &s, &all, wanted, explicit, scope, source).await;
    finish(tracked, &r, |(grabbed, _)| !grabbed.is_empty());
    r
}

async fn search_wanted(
    state: &AppState,
    s: &SeriesRow,
    all: &[EpisodeRow],
    wanted: Vec<EpisodeRow>,
    explicit: bool,
    scope: TvScope,
    source: Source,
) -> AppResult<(Vec<Release>, String)> {
    const MAX_EPISODE_SEARCHES: usize = 12;
    let series_id = s.id;
    let mut by_season: BTreeMap<i64, Vec<EpisodeRow>> = BTreeMap::new();
    for e in wanted {
        by_season.entry(e.season).or_default().push(e);
    }
    let mut grabbed = Vec::new();
    let mut episode_searches = 0usize;
    let mut notes = Vec::new();
    for (season, eps) in by_season {
        let season_all_aired = all.iter().filter(|e| e.season == season).all(|e| e.aired());
        let mut remaining: Vec<EpisodeRow> = eps.clone();
        if !explicit && (eps.len() >= 2 || scope.season.is_some()) && season_all_aired {
            let rels = evaluated_tv(state, s, &tv_query(s, season, None), &TvTarget::Season { season, wanted: &eps }, source).await?;
            for r in rels.into_iter().filter(|r| r.approved == Some(true)) {
                let covers: Vec<i64> = if r.full_season {
                    remaining.iter().map(|e| e.id).collect()
                } else {
                    remaining.iter().filter(|e| r.episodes.contains(&(e.episode as i32))).map(|e| e.id).collect()
                };
                // Only take a release whose episodes are all still uncovered.
                let release_eps = if r.full_season { covers.len() } else { r.episodes.len() };
                if covers.is_empty() || covers.len() < release_eps {
                    continue;
                }
                grab(state, &r, GrabTarget::Episodes { series_id, episode_ids: covers.clone() }).await?;
                remaining.retain(|e| !covers.contains(&e.id));
                grabbed.push(r);
                if remaining.is_empty() {
                    break;
                }
            }
        }
        for e in remaining {
            if episode_searches >= MAX_EPISODE_SEARCHES {
                notes.push("episode search limit reached; the rest will be picked up later".to_string());
                break;
            }
            episode_searches += 1;
            let one = [e.clone()];
            let rels = evaluated_tv(state, s, &tv_query(s, season, Some(e.episode)), &TvTarget::Episodes(&one), source).await?;
            sqlx::query("UPDATE episodes SET last_search_at = ? WHERE id = ?").bind(db::now()).bind(e.id).execute(&state.db).await?;
            if let Some(best) = rels.into_iter().find(|r| r.approved == Some(true)) {
                grab(state, &best, GrabTarget::Episodes { series_id, episode_ids: vec![e.id] }).await?;
                grabbed.push(best);
            }
        }
    }
    let msg = if grabbed.is_empty() { "no acceptable releases found".to_string() } else { format!("grabbed {} release(s)", grabbed.len()) };
    notes.insert(0, msg);
    Ok((grabbed, notes.join("; ")))
}

// ------------------------------------------------------------------ music

fn album_query(artist: &ArtistRow, album: &AlbumRow) -> Query {
    Query {
        kind: QueryKind::Music,
        q: Some(format!("{} {}", query_title(&artist.name), query_title(&album.title))),
        artist: Some(artist.name.clone()),
        album: Some(album.title.clone()),
        ..Default::default()
    }
}

/// Search for an album and judge every release.
pub async fn album_releases(state: &AppState, album_id: i64, source: Source) -> AppResult<(ArtistRow, AlbumRow, Vec<Release>)> {
    let album = music::album_row(&state.db, album_id).await?;
    let artist = music::artist_row(&state.db, album.artist_id).await?;
    let profile = library::profile(&state.db, artist.quality_profile_id).await?;
    log_search(state, source).await;
    let mut rels = query_all(state, &album_query(&artist, &album)).await?;
    let files = music::album_files(&state.db, Some(artist.id)).await?.remove(&album.id).unwrap_or_default();
    let bl = blocklist(state).await?;
    let min_seeders = state.settings().await.min_seeders as i64;
    let c = Common { profile: &profile, blocklist: &bl, min_seeders };
    for r in &mut rels {
        r.quality = crate::music_release::detect_quality(&r.title).into();
        let rej = decision::evaluate_album(r, &artist, &album, &files, &c);
        r.approved = Some(rej.is_empty());
        r.rejections = Some(rej);
    }
    decision::rank(&mut rels);
    sqlx::query("UPDATE albums SET last_search_at = ? WHERE id = ?").bind(db::now()).bind(album.id).execute(&state.db).await?;
    Ok((artist, album, rels))
}

/// Automatic album search: grab the best approved release, if any.
pub async fn search_album(state: &AppState, album_id: i64, source: Source) -> AppResult<(Option<Release>, String)> {
    if music::downloading_album_ids(&state.db).await?.contains(&album_id) {
        return Ok((None, "already downloading".into()));
    }
    let album = music::album_row(&state.db, album_id).await?;
    let artist = music::artist_row(&state.db, album.artist_id).await?;
    let tracked = state.searches.start(NewSearch {
        title: artist.name.clone(),
        scope: Some(album.display()),
        media_type: "music",
        movie_id: None,
        series_id: None,
        artist_id: Some(artist.id),
        source: source.as_str(),
    });
    let r = async {
        let (artist, album, rels) = album_releases(state, album_id, source).await?;
        let total = rels.len();
        match rels.into_iter().find(|r| r.approved == Some(true)) {
            Some(best) => {
                grab(state, &best, GrabTarget::Album { artist_id: artist.id, album_id: album.id }).await?;
                Ok((Some(best.clone()), format!("grabbed {}", best.title)))
            }
            None => Ok((None, format!("no acceptable release among {total} results"))),
        }
    }
    .await;
    finish(tracked, &r, |(grabbed, _)| grabbed.is_some());
    r
}

/// Search for an artist's wanted albums (monitored, out, missing or below the cutoff), newest
/// first, a few at a time.
pub async fn search_artist(state: &AppState, artist_id: i64, source: Source) -> AppResult<(usize, String)> {
    const MAX_ALBUM_SEARCHES: usize = 10;
    let artist = music::artist_row(&state.db, artist_id).await?;
    let profile = library::profile(&state.db, artist.quality_profile_id).await?;
    let files = music::album_files(&state.db, Some(artist_id)).await?;
    let busy = music::downloading_album_ids(&state.db).await?;
    let wanted: Vec<music::AlbumRow> = music::albums(&state.db, artist_id)
        .await?
        .into_iter()
        .rev()
        .filter(|a| a.monitored && a.released() && !busy.contains(&a.id))
        .filter(|a| music::album_wanted(&files.get(&a.id).cloned().unwrap_or_default(), &profile))
        .collect();
    if wanted.is_empty() {
        return Ok((0, "nothing wanted".into()));
    }
    let mut grabbed = 0;
    let mut notes = Vec::new();
    for a in wanted.iter().take(MAX_ALBUM_SEARCHES) {
        match search_album(state, a.id, source).await {
            Ok((Some(_), _)) => grabbed += 1,
            Ok((None, _)) => {}
            Err(e) => notes.push(format!("{}: {e}", a.title)),
        }
    }
    let mut msg = format!("searched {} album(s), grabbed {grabbed}", wanted.len().min(MAX_ALBUM_SEARCHES));
    if wanted.len() > MAX_ALBUM_SEARCHES {
        msg.push_str("; the rest will be picked up later");
    }
    if !notes.is_empty() {
        msg.push_str(&format!("; {}", notes.join("; ")));
    }
    Ok((grabbed, msg))
}

// ------------------------------------------------------------------ books

/// Search for a book or audiobook and judge every release.
pub async fn book_releases(state: &AppState, book_id: i64, source: Source) -> AppResult<(crate::books::AuthorRow, crate::books::BookRow, Vec<Release>)> {
    let book = crate::books::book_row(&state.db, book_id).await?;
    let author = crate::books::author_row(&state.db, book.author_id).await?;
    let profile = library::profile(&state.db, author.quality_profile_id).await?;
    let audiobook = author.kind == "audiobook";
    let main = book.title.split(':').next().unwrap_or(&book.title).trim().to_string();
    let q = Query {
        kind: if audiobook { QueryKind::Audiobook } else { QueryKind::Book },
        q: Some(format!("{} {}", query_title(&author.name), query_title(&main))),
        artist: Some(author.name.clone()),
        album: Some(main),
        ..Default::default()
    };
    log_search(state, source).await;
    let mut rels = query_all(state, &q).await?;
    let bl = blocklist(state).await?;
    let min_seeders = state.settings().await.min_seeders as i64;
    let c = Common { profile: &profile, blocklist: &bl, min_seeders };
    for r in &mut rels {
        r.quality = crate::book_release::detect_quality(&r.title, audiobook).into();
        let rej = decision::evaluate_book(r, &author, &book, &c);
        r.approved = Some(rej.is_empty());
        r.rejections = Some(rej);
    }
    decision::rank(&mut rels);
    sqlx::query("UPDATE books SET last_search_at = ? WHERE id = ?").bind(db::now()).bind(book.id).execute(&state.db).await?;
    Ok((author, book, rels))
}

/// Automatic book search: grab the best approved release, if any.
pub async fn search_book(state: &AppState, book_id: i64, source: Source) -> AppResult<(Option<Release>, String)> {
    if crate::books::downloading_book_ids(&state.db).await?.contains(&book_id) {
        return Ok((None, "already downloading".into()));
    }
    let book = crate::books::book_row(&state.db, book_id).await?;
    let author = crate::books::author_row(&state.db, book.author_id).await?;
    let tracked = state.searches.start(NewSearch {
        title: author.name.clone(),
        scope: Some(book.title.clone()),
        media_type: if author.kind == "audiobook" { "audiobook" } else { "book" },
        movie_id: None,
        series_id: None,
        artist_id: None,
        source: source.as_str(),
    });
    let r = async {
        let (author, book, rels) = book_releases(state, book_id, source).await?;
        let total = rels.len();
        match rels.into_iter().find(|r| r.approved == Some(true)) {
            Some(best) => {
                grab(state, &best, GrabTarget::Book { author_id: author.id, book_id: book.id }).await?;
                Ok((Some(best.clone()), format!("grabbed {}", best.title)))
            }
            None => Ok((None, format!("no acceptable release among {total} results"))),
        }
    }
    .await;
    finish(tracked, &r, |(grabbed, _)| grabbed.is_some());
    r
}

// ------------------------------------------------------------------ grab

pub async fn grab(state: &AppState, r: &Release, target: GrabTarget) -> AppResult<i64> {
    let _guard = state.import_lock.lock().await;
    let mut music_target: (Option<i64>, Vec<i64>) = (None, vec![]);
    let mut book_target: (Option<i64>, Option<i64>) = (None, None);
    let (media_type, category, movie_id, series_id, episode_ids, label) = match &target {
        GrabTarget::Movie(id) => {
            if library::active_download_movie_ids(&state.db).await?.contains(id) {
                return Err(AppError::Conflict("movie is already downloading".into()));
            }
            let m = library::movie_row(&state.db, *id).await?;
            ("movie", "movies", Some(*id), None, vec![], m.display())
        }
        GrabTarget::Episodes { series_id, episode_ids } => {
            let busy = library::downloading_episode_ids(&state.db).await?;
            if episode_ids.iter().any(|e| busy.contains(e)) {
                return Err(AppError::Conflict("episode is already downloading".into()));
            }
            let s = library::series_row(&state.db, *series_id).await?;
            ("tv", "tv", None, Some(*series_id), episode_ids.clone(), s.title)
        }
        GrabTarget::Album { artist_id, album_id } => {
            if music::downloading_album_ids(&state.db).await?.contains(album_id) {
                return Err(AppError::Conflict("album is already downloading".into()));
            }
            let a = music::album_row(&state.db, *album_id).await?;
            let artist = music::artist_row(&state.db, *artist_id).await?;
            if a.artist_id != artist.id {
                return Err(bad("that album isn't by that artist"));
            }
            music_target = (Some(artist.id), vec![a.id]);
            ("music", "music", None, None, vec![], format!("{} - {}", artist.name, a.display()))
        }
        GrabTarget::Book { author_id, book_id } => {
            if crate::books::downloading_book_ids(&state.db).await?.contains(book_id) {
                return Err(AppError::Conflict("book is already downloading".into()));
            }
            let b = crate::books::book_row(&state.db, *book_id).await?;
            let a = crate::books::author_row(&state.db, *author_id).await?;
            if b.author_id != a.id {
                return Err(bad("that book isn't by that author"));
            }
            book_target = (Some(a.id), Some(b.id));
            let (mt, cat) = if a.kind == "audiobook" { ("audiobook", "audiobooks") } else { ("book", "books") };
            (mt, cat, None, None, vec![], format!("{} - {}", a.name, b.title))
        }
        GrabTarget::None => ("movie", "manual", None, None, vec![], r.title.clone()),
    };
    let indexer = crate::indexers::list(&state.db).await?.into_iter().find(|i| i.id == r.indexer_id);
    let source = match indexer.filter(|i| i.is_definition()) {
        // built-in sites: Blofish resolves the link and fetches the .torrent itself
        Some(ix) => match crate::cardigann::grab(&state.http, &ix, &r.download_url).await.map_err(|e| AppError::Upstream(format!("{e:#}")))? {
            crate::cardigann::Grab::Magnet(uri) => TorrentSource::Magnet { uri },
            crate::cardigann::Grab::File(bytes) => {
                use base64::Engine;
                TorrentSource::File { base64: base64::engine::general_purpose::STANDARD.encode(bytes) }
            }
        },
        None if r.download_url.starts_with("magnet:") => TorrentSource::Magnet { uri: r.download_url.clone() },
        None => TorrentSource::Url { url: r.download_url.clone() },
    };
    let info = state
        .torrent()
        .await
        .add(&AddTorrent { source, category: Some(category.into()), save_path: save_path(&state.settings().await.download_folder, category), paused: false })
        .await?;
    let media_type = if matches!(target, GrabTarget::None) { if r.season.is_some() { "tv" } else { "movie" } } else { media_type };
    let status = if matches!(target, GrabTarget::None) { "removed" } else { "downloading" };
    let now = db::now();
    let id = sqlx::query(
        "INSERT INTO downloads (info_hash, title, guid, indexer, media_type, movie_id, series_id, episode_ids, quality, size, status, added_at, updated_at, artist_id, album_ids, author_id, book_id)
         VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
    )
    .bind(&info.info_hash)
    .bind(&r.title)
    .bind(&r.guid)
    .bind(&r.indexer)
    .bind(media_type)
    .bind(movie_id)
    .bind(series_id)
    .bind(serde_json::to_string(&episode_ids).unwrap())
    .bind(&r.quality.id)
    .bind(if r.size > 0 { r.size } else { info.total_size as i64 })
    .bind(status)
    .bind(&now)
    .bind(&now)
    .bind(music_target.0)
    .bind(serde_json::to_string(&music_target.1).unwrap())
    .bind(book_target.0)
    .bind(book_target.1)
    .execute(&state.db)
    .await?
    .last_insert_rowid();
    history::add_music(
        &state.db,
        history::Entry {
            event: "grabbed",
            media_type: Some(media_type),
            movie_id,
            series_id,
            episode_id: episode_ids.first().copied().filter(|_| episode_ids.len() == 1),
            title: label,
            message: format!("{} from {} ({})", r.title, r.indexer, r.quality.name),
        },
        music_target.0,
        music_target.1.first().copied(),
    )
    .await;
    tracing::info!(release = %r.title, indexer = %r.indexer, "grabbed");
    Ok(id)
}

/// The category's folder inside the configured download folder; None = the torrent client's default.
fn save_path(folder: &str, category: &str) -> Option<String> {
    let f = folder.trim().trim_end_matches('/');
    (!f.is_empty()).then(|| format!("{f}/{category}"))
}
