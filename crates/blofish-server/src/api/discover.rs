// crates/blofish-server/src/api/discover.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// API routes for browsing TMDB with library and request status.

//! Discover (TMDB browsing with library/request status). Available to every user.

use crate::auth::CurrentUser;
use crate::error::{AppError, AppResult};
use crate::requests::{self, Request, RequestRow};
use crate::state::AppState;
use crate::tmdb::{self, SearchItem};
use crate::tmdb_details::Details;
use axum::extract::{Path, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/discover/trending", get(trending))
        .route("/discover/search", get(search))
        .route("/discover/movie/{id}", get(movie))
        .route("/discover/tv/{id}", get(tv))
}

#[derive(Serialize)]
struct DiscoverItem {
    media_type: String,
    tmdb_id: i64,
    title: String,
    year: Option<i64>,
    overview: String,
    poster_url: Option<String>,
    backdrop_url: Option<String>,
    vote_average: Option<f64>,
    library_id: Option<i64>,
    available: bool,
    /// In the library and monitored: Blofish is already looking for it.
    monitored: bool,
    request: Option<Request>,
    /// Its age rating for Settings.region, when the call asked for them (`?ratings=1`): null when
    /// TMDB has none. (Players with age limits leave out what someone may not see.)
    #[serde(skip_serializing_if = "Option::is_none")]
    certification: Option<Option<String>>,
}

#[derive(Serialize)]
struct Season {
    season: i64,
    name: String,
    episode_count: i64,
    air_date: Option<String>,
    /// Every aired episode of this season is in the library (false until one has aired).
    available: bool,
    /// A pending or approved request covers this season.
    requested: bool,
}

/// Per season: (available, requested). See `Season`.
async fn season_status(s: &AppState, tmdb_id: i64) -> AppResult<HashMap<i64, (bool, bool)>> {
    let mut out: HashMap<i64, (bool, bool)> = HashMap::new();
    if let Some(sid) = sqlx::query_scalar::<_, i64>("SELECT id FROM series WHERE tmdb_id = ?").bind(tmdb_id).fetch_optional(&s.db).await? {
        let mut aired: HashMap<i64, (usize, usize)> = HashMap::new();
        for e in crate::library::episodes(&s.db, sid).await? {
            if e.aired() || e.file_path.is_some() {
                let c = aired.entry(e.season).or_default();
                c.0 += 1;
                c.1 += usize::from(e.file_path.is_some());
            }
        }
        for (season, (n, files)) in aired {
            out.entry(season).or_default().0 = n > 0 && files >= n;
        }
    }
    let open: Vec<Option<String>> =
        sqlx::query_scalar("SELECT seasons FROM requests WHERE media_type = 'tv' AND tmdb_id = ? AND status IN ('pending','approved')")
            .bind(tmdb_id)
            .fetch_all(&s.db)
            .await?;
    for seasons in open {
        match seasons.as_deref().and_then(|j| serde_json::from_str::<Vec<i64>>(j).ok()) {
            Some(list) => list.into_iter().for_each(|n| out.entry(n).or_default().1 = true),
            // A request for "all seasons" covers every regular season, including future ones.
            None => out.entry(-1).or_default().1 = true,
        }
    }
    Ok(out)
}

#[derive(Serialize)]
struct DiscoverDetail {
    #[serde(flatten)]
    item: DiscoverItem,
    genres: Vec<String>,
    runtime: Option<i64>,
    seasons: Vec<Season>,
    #[serde(flatten)]
    extended: crate::tmdb_details::ExtendedFields,
    recommendations: Vec<DiscoverItem>,
    similar: Vec<DiscoverItem>,
    /// The library it's in, or would go to when requested (by the libraries' rules).
    library: Option<LibraryRef>,
}

#[derive(Serialize)]
struct LibraryRef {
    id: i64,
    name: String,
    /// Already in it (false: where a request would put it).
    current: bool,
}

/// Library + request lookups for a batch of items.
struct Status {
    /// tmdb id → (library id, has files, monitored)
    movies: HashMap<i64, (i64, bool, bool)>,
    series: HashMap<i64, (i64, bool, bool)>,
    requests: HashMap<(String, i64), RequestRow>,
}

async fn status(state: &AppState) -> AppResult<Status> {
    let movies: Vec<(i64, i64, bool, bool)> =
        sqlx::query_as("SELECT tmdb_id, id, file_path IS NOT NULL, monitored FROM movies WHERE tmdb_id IS NOT NULL").fetch_all(&state.db).await?;
    let series: Vec<(i64, i64, bool, bool)> = sqlx::query_as(
        "SELECT s.tmdb_id, s.id, (SELECT COUNT(*) FROM episodes e WHERE e.series_id = s.id AND e.season > 0 AND e.file_path IS NOT NULL) > 0, s.monitored FROM series s",
    )
    .fetch_all(&state.db)
    .await?;
    let reqs: Vec<RequestRow> = sqlx::query_as("SELECT * FROM requests ORDER BY id").fetch_all(&state.db).await?;
    Ok(Status {
        movies: movies.into_iter().map(|(t, id, f, m)| (t, (id, f, m))).collect(),
        series: series.into_iter().map(|(t, id, f, m)| (t, (id, f, m))).collect(),
        // later rows overwrite earlier ones → latest request per item
        requests: reqs.into_iter().map(|r| ((r.media_type.clone(), r.tmdb_id), r)).collect(),
    })
}

async fn item(state: &AppState, st: &Status, s: SearchItem) -> AppResult<DiscoverItem> {
    let media_type = s.media_type.clone().unwrap_or_else(|| "movie".into());
    let lib = if media_type == "movie" { st.movies.get(&s.id) } else { st.series.get(&s.id) };
    let request = match st.requests.get(&(media_type.clone(), s.id)) {
        Some(r) => Some(requests::to_api(state, r.clone()).await?),
        None => None,
    };
    Ok(DiscoverItem {
        tmdb_id: s.id,
        title: s.title.clone().unwrap_or_default(),
        year: tmdb::year_of(&s.release_date),
        overview: s.overview.clone().unwrap_or_default(),
        poster_url: tmdb::poster(&s.poster_path),
        backdrop_url: tmdb::backdrop(&s.backdrop_path),
        vote_average: s.vote_average,
        library_id: lib.map(|l| l.0),
        available: lib.is_some_and(|l| l.1),
        monitored: lib.is_some_and(|l| l.2),
        request,
        media_type,
        certification: None,
    })
}

/// Age ratings found on TMDB: (media type, TMDB id) → (rating, when looked up).
type Ratings = HashMap<(String, i64), (Option<String>, std::time::Instant)>;
static RATINGS: std::sync::Mutex<Option<Ratings>> = std::sync::Mutex::new(None);
/// How long a rating is kept before it's looked up again.
const RATING_KEPT: std::time::Duration = std::time::Duration::from_secs(7 * 24 * 3600);

/// Fills in each item's age rating: from the ones kept, the rest looked up on TMDB (a few at a
/// time). One that can't be looked up stays unknown (null), like a title with no rating.
async fn add_ratings(s: &AppState, items: &mut [DiscoverItem]) {
    use futures::stream::{self, StreamExt};
    let kept = |t: &str, id: i64| -> Option<Option<String>> {
        let r = RATINGS.lock().unwrap();
        r.as_ref()?.get(&(t.to_string(), id)).filter(|(_, at)| at.elapsed() < RATING_KEPT).map(|(c, _)| c.clone())
    };
    let missing: Vec<(String, i64)> = items.iter().filter(|i| kept(&i.media_type, i.tmdb_id).is_none()).map(|i| (i.media_type.clone(), i.tmdb_id)).collect();
    if !missing.is_empty() {
        let tmdb = s.tmdb().await;
        let region = s.settings().await.region;
        let found: Vec<((String, i64), Option<String>)> = stream::iter(missing)
            .map(|(t, id)| {
                let tmdb = tmdb.clone();
                let region = region.clone();
                async move {
                    let tv = t == "tv";
                    let d = if tv { tmdb.tv_summary(id).await } else { tmdb.movie_summary(id).await };
                    d.ok().map(|d| ((t, id), d.facts(tv, &region).certification))
                }
            })
            .buffer_unordered(6)
            .filter_map(|x| async move { x })
            .collect()
            .await;
        let mut r = RATINGS.lock().unwrap();
        let r = r.get_or_insert_with(HashMap::new);
        let now = std::time::Instant::now();
        for (k, c) in found {
            r.insert(k, (c, now));
        }
    }
    for i in items {
        i.certification = Some(kept(&i.media_type, i.tmdb_id).flatten());
    }
}

async fn items(state: &AppState, list: Vec<SearchItem>) -> AppResult<Vec<DiscoverItem>> {
    let st = status(state).await?;
    let mut out = Vec::with_capacity(list.len());
    for s in list {
        out.push(item(state, &st, s).await?);
    }
    Ok(out)
}

/// One page of Discover results.
#[derive(Serialize)]
struct DiscoverPage {
    results: Vec<DiscoverItem>,
    page: u32,
    total_pages: u32,
}

async fn page_of(state: &AppState, p: tmdb::Paged<SearchItem>) -> AppResult<DiscoverPage> {
    Ok(DiscoverPage { results: items(state, p.results).await?, page: p.page, total_pages: p.total_pages })
}

#[derive(Deserialize)]
struct TrendingQ {
    media_type: Option<String>,
    page: Option<u32>,
    /// With each item's age rating.
    #[serde(default)]
    ratings: bool,
}

async fn trending(State(s): State<AppState>, _u: CurrentUser, Query(q): Query<TrendingQ>) -> AppResult<Json<DiscoverPage>> {
    let p = s.tmdb().await.trending(q.media_type.as_deref().unwrap_or("all"), q.page.unwrap_or(1)).await.map_err(up)?;
    let mut page = page_of(&s, p).await?;
    if q.ratings {
        add_ratings(&s, &mut page.results).await;
    }
    Ok(Json(page))
}

#[derive(Deserialize)]
struct SearchQ {
    q: String,
    page: Option<u32>,
    /// With each item's age rating.
    #[serde(default)]
    ratings: bool,
}

async fn search(State(s): State<AppState>, _u: CurrentUser, Query(q): Query<SearchQ>) -> AppResult<Json<DiscoverPage>> {
    if q.q.trim().is_empty() {
        return Ok(Json(DiscoverPage { results: vec![], page: 1, total_pages: 0 }));
    }
    let p = s.tmdb().await.search(q.q.trim(), q.page.unwrap_or(1)).await.map_err(up)?;
    let mut page = page_of(&s, p).await?;
    if q.ratings {
        add_ratings(&s, &mut page.results).await;
    }
    Ok(Json(page))
}

fn up(e: anyhow::Error) -> AppError {
    AppError::Upstream(format!("{e:#}"))
}

#[derive(Deserialize)]
struct DetailQ {
    /// With the age ratings of its recommendations and similar titles (its own is always there).
    #[serde(default)]
    ratings: bool,
}

async fn movie(State(s): State<AppState>, _u: CurrentUser, Path(id): Path<i64>, Query(q): Query<DetailQ>) -> AppResult<Json<DiscoverDetail>> {
    let raw = s.tmdb().await.movie_details(id).await.map_err(up)?;
    detail(&s, raw, "movie", q.ratings).await
}

async fn tv(State(s): State<AppState>, _u: CurrentUser, Path(id): Path<i64>, Query(q): Query<DetailQ>) -> AppResult<Json<DiscoverDetail>> {
    let raw = s.tmdb().await.tv_details(id).await.map_err(up)?;
    detail(&s, raw, "tv", q.ratings).await
}

async fn detail(s: &AppState, raw: crate::tmdb_details::RawDetails, media_type: &str, ratings: bool) -> AppResult<Json<DiscoverDetail>> {
    let region = s.settings().await.region;
    let e = crate::tmdb_details::extend(raw, media_type, &region);
    let st = status(s).await?;
    let mut recommendations = Vec::with_capacity(e.recommendations.len());
    for r in e.recommendations {
        recommendations.push(item(s, &st, r).await?);
    }
    let mut similar = Vec::with_capacity(e.similar.len());
    for r in e.similar {
        similar.push(item(s, &st, r).await?);
    }
    if ratings {
        add_ratings(s, &mut recommendations).await;
        add_ratings(s, &mut similar).await;
    }
    let seasons = if media_type == "tv" { season_status(s, e.base.id).await? } else { HashMap::new() };
    let libs = crate::libraries::all(&s.db).await?;
    let table = if media_type == "tv" { "series" } else { "movies" };
    let root: Option<i64> = sqlx::query_scalar(&format!("SELECT root_folder_id FROM {table} WHERE tmdb_id = ?")).bind(e.base.id).fetch_optional(&s.db).await?;
    let library = match root {
        Some(r) => libs.iter().find(|l| l.root_folders.iter().any(|f| f.id == r)).map(|l| LibraryRef { id: l.id, name: l.name.clone(), current: true }),
        None => crate::libraries::route(&libs, media_type, Some(&e.facts)).map(|l| LibraryRef { id: l.id, name: l.name.clone(), current: false }),
    };
    let all_requested = seasons.get(&-1).is_some_and(|x| x.1);
    Ok(Json(DiscoverDetail {
        item: item(s, &st, e.base).await?,
        genres: e.genres,
        runtime: e.runtime,
        seasons: e
            .seasons
            .into_iter()
            .map(|x| {
                let (available, requested) = seasons.get(&x.season_number).copied().unwrap_or_default();
                Season {
                    season: x.season_number,
                    name: x.name,
                    episode_count: x.episode_count,
                    air_date: x.air_date,
                    available,
                    requested: requested || (all_requested && x.season_number > 0),
                }
            })
            .collect(),
        extended: e.fields,
        recommendations,
        similar,
        library,
    }))
}
