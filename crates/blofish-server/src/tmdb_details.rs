// crates/blofish-server/src/tmdb_details.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// TMDB detail lookup for Discover pages: credits, keywords, ratings and providers.

//! Everything the Discover detail page shows about one movie or series, in a single TMDB request
//! (`append_to_response`): credits, keywords, recommendations, similar titles, age ratings,
//! release dates and where to watch.

use crate::tmdb::{ContentRatings, Genre, Paged, ReleaseDates, SearchItem, Tmdb};
pub use libfish_scan::tmdb::Facts;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const PROFILE: &str = "https://image.tmdb.org/t/p/w185";
pub const LOGO: &str = "https://image.tmdb.org/t/p/w92";

fn image(base: &str, path: &Option<String>) -> Option<String> {
    path.as_ref().filter(|p| !p.is_empty()).map(|p| format!("{base}{p}"))
}

// ---------------------------------------------------------------- raw TMDB shapes

#[derive(Debug, Default, Deserialize)]
struct Named {
    #[serde(default)]
    name: String,
}

#[derive(Debug, Default, Deserialize)]
struct Country {
    #[serde(default)]
    iso_3166_1: String,
    #[serde(default)]
    name: String,
}

#[derive(Debug, Default, Deserialize)]
struct Language {
    #[serde(default)]
    iso_639_1: String,
    #[serde(default)]
    english_name: String,
}

#[derive(Debug, Default, Deserialize)]
struct CastMember {
    #[serde(default)]
    name: String,
    #[serde(default)]
    character: Option<String>,
    #[serde(default)]
    profile_path: Option<String>,
    /// aggregate_credits (tv): one entry per role
    #[serde(default)]
    roles: Vec<Role>,
}

#[derive(Debug, Default, Deserialize)]
struct Role {
    #[serde(default)]
    character: String,
}

#[derive(Debug, Default, Deserialize)]
struct CrewMember {
    #[serde(default)]
    name: String,
    #[serde(default)]
    job: Option<String>,
    /// aggregate_credits (tv): one entry per job
    #[serde(default)]
    jobs: Vec<Job>,
}

#[derive(Debug, Default, Deserialize)]
struct Job {
    #[serde(default)]
    job: String,
}

#[derive(Debug, Default, Deserialize)]
struct Credits {
    #[serde(default)]
    cast: Vec<CastMember>,
    #[serde(default)]
    crew: Vec<CrewMember>,
}

#[derive(Debug, Default, Deserialize)]
struct Keywords {
    /// movies call the list "keywords", series "results"
    #[serde(default, alias = "results")]
    keywords: Vec<Named>,
}

#[derive(Debug, Default, Deserialize)]
struct WatchProviders {
    #[serde(default)]
    results: HashMap<String, RegionProviders>,
}

#[derive(Debug, Default, Deserialize)]
struct RegionProviders {
    #[serde(default)]
    link: Option<String>,
    #[serde(default)]
    flatrate: Vec<Provider>,
    #[serde(default)]
    free: Vec<Provider>,
    #[serde(default)]
    ads: Vec<Provider>,
    #[serde(default)]
    rent: Vec<Provider>,
    #[serde(default)]
    buy: Vec<Provider>,
}

#[derive(Debug, Default, Deserialize)]
struct Provider {
    #[serde(default)]
    provider_name: String,
    #[serde(default)]
    logo_path: Option<String>,
    #[serde(default)]
    display_priority: i64,
}

#[derive(Debug, Default, Deserialize)]
struct Episode {
    #[serde(default)]
    runtime: Option<i64>,
}

#[derive(Debug, Default, Deserialize)]
struct ExternalIds {
    #[serde(default)]
    imdb_id: Option<String>,
}

fn empty_page() -> Paged<SearchItem> {
    Paged { results: vec![], page: 1, total_pages: 1 }
}

#[derive(Debug, Deserialize)]
pub struct RawDetails {
    id: i64,
    #[serde(default, alias = "name")]
    title: String,
    #[serde(default, alias = "first_air_date")]
    release_date: Option<String>,
    #[serde(default)]
    last_air_date: Option<String>,
    #[serde(default)]
    overview: Option<String>,
    #[serde(default)]
    poster_path: Option<String>,
    #[serde(default)]
    backdrop_path: Option<String>,
    #[serde(default)]
    vote_average: Option<f64>,
    #[serde(default)]
    vote_count: i64,
    #[serde(default)]
    tagline: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    genres: Vec<Genre>,
    #[serde(default)]
    runtime: Option<i64>,
    #[serde(default)]
    episode_run_time: Vec<i64>,
    #[serde(default)]
    last_episode_to_air: Option<Episode>,
    #[serde(default)]
    budget: Option<i64>,
    #[serde(default)]
    revenue: Option<i64>,
    #[serde(default)]
    imdb_id: Option<String>,
    #[serde(default)]
    original_language: Option<String>,
    #[serde(default)]
    spoken_languages: Vec<Language>,
    #[serde(default)]
    production_countries: Vec<Country>,
    #[serde(default)]
    production_companies: Vec<Named>,
    #[serde(default)]
    networks: Vec<Named>,
    #[serde(default)]
    created_by: Vec<Named>,
    #[serde(default)]
    number_of_seasons: Option<i64>,
    #[serde(default)]
    number_of_episodes: Option<i64>,
    #[serde(default)]
    seasons: Vec<crate::tmdb::SeasonSummary>,
    #[serde(default)]
    credits: Credits,
    #[serde(default)]
    aggregate_credits: Option<Credits>,
    #[serde(default)]
    keywords: Keywords,
    #[serde(default = "empty_page")]
    recommendations: Paged<SearchItem>,
    #[serde(default = "empty_page")]
    similar: Paged<SearchItem>,
    #[serde(default)]
    release_dates: ReleaseDates,
    #[serde(default)]
    content_ratings: ContentRatings,
    #[serde(rename = "watch/providers", default)]
    watch_providers: WatchProviders,
    #[serde(default)]
    external_ids: ExternalIds,
}

/// Blofish's own TMDB requests: everything about a title.
pub trait Details {
    fn movie_details(&self, id: i64) -> impl Future<Output = anyhow::Result<RawDetails>> + Send;
    fn tv_details(&self, id: i64) -> impl Future<Output = anyhow::Result<RawDetails>> + Send;
}

impl Details for Tmdb {
    async fn movie_details(&self, id: i64) -> anyhow::Result<RawDetails> {
        self.get_json(&format!("/movie/{id}"), &[("append_to_response", "credits,keywords,recommendations,similar,release_dates,watch/providers")]).await
    }

    async fn tv_details(&self, id: i64) -> anyhow::Result<RawDetails> {
        self.get_json(
            &format!("/tv/{id}"),
            &[("append_to_response", "credits,aggregate_credits,keywords,recommendations,similar,content_ratings,watch/providers,external_ids")],
        )
        .await
    }
}

// ---------------------------------------------------------------- API shape (see docs/API.md)

#[derive(Debug, Serialize)]
pub struct Person {
    pub name: String,
    pub character: Option<String>,
    pub profile_url: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct CrewGroup {
    pub job: String,
    pub names: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct CountryView {
    pub code: String,
    pub name: String,
}

#[derive(Debug, Serialize)]
pub struct ReleaseView {
    pub kind: &'static str,
    pub date: String,
}

#[derive(Debug, Serialize)]
pub struct ProviderView {
    pub name: String,
    pub logo_url: Option<String>,
    pub kind: &'static str,
}

/// The extended fields, ready to flatten into the detail response. `recommendations` and
/// `similar` are left as TMDB items for the caller to enrich with library/request status.
pub struct Extended {
    pub base: SearchItem,
    pub facts: Facts,
    pub genres: Vec<String>,
    pub runtime: Option<i64>,
    pub seasons: Vec<crate::tmdb::SeasonSummary>,
    pub fields: ExtendedFields,
    pub recommendations: Vec<SearchItem>,
    pub similar: Vec<SearchItem>,
}

#[derive(Debug, Serialize)]
pub struct ExtendedFields {
    pub tagline: Option<String>,
    pub status: Option<String>,
    pub certification: Option<String>,
    pub vote_count: i64,
    pub imdb_id: Option<String>,
    pub original_language: Option<String>,
    pub production_countries: Vec<CountryView>,
    pub studios: Vec<String>,
    pub networks: Vec<String>,
    pub budget: Option<i64>,
    pub revenue: Option<i64>,
    pub release_dates: Vec<ReleaseView>,
    pub first_air_date: Option<String>,
    pub last_air_date: Option<String>,
    pub number_of_seasons: Option<i64>,
    pub number_of_episodes: Option<i64>,
    pub crew: Vec<CrewGroup>,
    pub cast: Vec<Person>,
    pub keywords: Vec<String>,
    pub watch_providers: Vec<ProviderView>,
    pub watch_link: Option<String>,
    pub tmdb_url: String,
}

/// Jobs that change every episode, so they say little about a series as a whole.
const PER_EPISODE_JOBS: &[&str] = &["Director", "Editor", "Director of Photography", "Teleplay"];

/// Crew jobs worth showing, in display order.
const KEY_JOBS: &[&str] = &[
    "Creator",
    "Director",
    "Screenplay",
    "Writer",
    "Teleplay",
    "Story",
    "Novel",
    "Characters",
    "Editor",
    "Original Music Composer",
    "Director of Photography",
    "Producer",
    "Co-Producer",
    "Executive Producer",
];

fn non_empty(s: Option<String>) -> Option<String> {
    s.map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

impl RawDetails {
    pub fn facts(&self, media_type: &str, region: &str) -> Facts {
        Facts {
            genres: self.genres.iter().map(|g| g.name.clone()).collect(),
            language: non_empty(self.original_language.clone()),
            keywords: self.keywords.keywords.iter().map(|k| k.name.clone()).filter(|n| !n.is_empty()).collect(),
            certification: libfish_scan::tmdb::certification(&self.release_dates, &self.content_ratings, media_type == "tv", region),
        }
    }
}

pub fn extend(raw: RawDetails, media_type: &str, region: &str) -> Extended {
    let region = region.trim().to_ascii_uppercase();
    let tv = media_type == "tv";
    let facts = raw.facts(media_type, &region);

    // crew: key jobs only, names deduplicated, a few per job
    let mut by_job: Vec<(String, Vec<String>)> = Vec::new();
    if tv {
        let creators: Vec<String> = raw.created_by.iter().map(|c| c.name.clone()).filter(|n| !n.is_empty()).collect();
        if !creators.is_empty() {
            by_job.push(("Creator".into(), creators));
        }
    }
    let crew = raw.aggregate_credits.as_ref().map(|a| &a.crew).filter(|c| !c.is_empty()).unwrap_or(&raw.credits.crew);
    for member in crew {
        let jobs: Vec<String> = match &member.job {
            Some(j) => vec![j.clone()],
            None => member.jobs.iter().map(|j| j.job.clone()).collect(),
        };
        for job in jobs.into_iter().filter(|j| KEY_JOBS.contains(&j.as_str()) && !(tv && PER_EPISODE_JOBS.contains(&j.as_str()))) {
            match by_job.iter_mut().find(|(j, _)| *j == job) {
                Some((_, names)) => {
                    if !names.contains(&member.name) {
                        names.push(member.name.clone());
                    }
                }
                None => by_job.push((job, vec![member.name.clone()])),
            }
        }
    }
    by_job.sort_by_key(|(j, _)| KEY_JOBS.iter().position(|k| k == j).unwrap_or(usize::MAX));
    let crew: Vec<CrewGroup> = by_job
        .into_iter()
        .map(|(job, mut names)| {
            names.truncate(if job == "Executive Producer" { 3 } else { 4 });
            CrewGroup { job, names }
        })
        .collect();

    // cast: series use the aggregate (all seasons) credits when TMDB has them
    let cast_src = raw.aggregate_credits.as_ref().map(|a| &a.cast).filter(|c| !c.is_empty()).unwrap_or(&raw.credits.cast);
    let cast: Vec<Person> = cast_src
        .iter()
        .take(30)
        .map(|c| Person {
            name: c.name.clone(),
            character: non_empty(c.character.clone()).or_else(|| {
                let roles: Vec<&str> = c.roles.iter().map(|r| r.character.as_str()).filter(|r| !r.is_empty()).collect();
                (!roles.is_empty()).then(|| roles.join(" / "))
            }),
            profile_url: image(PROFILE, &c.profile_path),
        })
        .collect();

    // age rating and release dates for the region (falling back to the US for the rating)
    let certification = facts.certification.clone();
    let mut release_dates = Vec::new();
    if !tv {
        let for_region = |cc: &str| raw.release_dates.results.iter().find(|r| r.iso_3166_1 == cc);
        if let Some(r) = for_region(&region) {
            for d in &r.release_dates {
                let kind = match d.kind {
                    1 => "premiere",
                    2 => "limited",
                    3 => "theatrical",
                    4 => "digital",
                    5 => "physical",
                    _ => "tv",
                };
                let date = d.release_date.get(..10).unwrap_or(&d.release_date).to_string();
                if !date.is_empty() && !release_dates.iter().any(|x: &ReleaseView| x.kind == kind) {
                    release_dates.push(ReleaseView { kind, date });
                }
            }
            release_dates.sort_by(|a, b| a.date.cmp(&b.date));
        }
    }

    // where to watch in the region
    let mut watch_providers = Vec::new();
    let mut watch_link = None;
    if let Some(p) = raw.watch_providers.results.get(&region) {
        watch_link = p.link.clone();
        let mut add = |list: &Vec<Provider>, kind: &'static str| {
            let mut list: Vec<&Provider> = list.iter().collect();
            list.sort_by_key(|p| p.display_priority);
            for p in list {
                if !watch_providers.iter().any(|x: &ProviderView| x.name == p.provider_name) {
                    watch_providers.push(ProviderView { name: p.provider_name.clone(), logo_url: image(LOGO, &p.logo_path), kind });
                }
            }
        };
        add(&p.flatrate, "stream");
        add(&p.free, "free");
        add(&p.ads, "ads");
        add(&p.rent, "rent");
        add(&p.buy, "buy");
    }

    let original_language = raw.original_language.as_ref().map(|code| {
        raw.spoken_languages
            .iter()
            .find(|l| &l.iso_639_1 == code && !l.english_name.is_empty())
            .map(|l| l.english_name.clone())
            .unwrap_or_else(|| code.to_uppercase())
    });

    let with_type = |mut v: Vec<SearchItem>| {
        for i in &mut v {
            if i.media_type.is_none() {
                i.media_type = Some(media_type.to_string());
            }
        }
        v.retain(|i| matches!(i.media_type.as_deref(), Some("movie") | Some("tv")));
        v.truncate(20);
        v
    };

    let money = |v: Option<i64>| v.filter(|n| *n > 0);
    let fields = ExtendedFields {
        tagline: non_empty(raw.tagline),
        status: non_empty(raw.status),
        certification,
        vote_count: raw.vote_count,
        imdb_id: non_empty(raw.imdb_id).or_else(|| non_empty(raw.external_ids.imdb_id)),
        original_language,
        production_countries: raw.production_countries.into_iter().map(|c| CountryView { code: c.iso_3166_1, name: c.name }).collect(),
        studios: raw.production_companies.into_iter().map(|c| c.name).filter(|n| !n.is_empty()).collect(),
        networks: raw.networks.into_iter().map(|c| c.name).filter(|n| !n.is_empty()).collect(),
        budget: if tv { None } else { money(raw.budget) },
        revenue: if tv { None } else { money(raw.revenue) },
        release_dates,
        first_air_date: if tv { non_empty(raw.release_date.clone()) } else { None },
        last_air_date: if tv { non_empty(raw.last_air_date) } else { None },
        number_of_seasons: if tv { raw.number_of_seasons } else { None },
        number_of_episodes: if tv { raw.number_of_episodes } else { None },
        crew,
        cast,
        keywords: raw.keywords.keywords.into_iter().map(|k| k.name).filter(|n| !n.is_empty()).collect(),
        watch_providers,
        watch_link,
        tmdb_url: format!("https://www.themoviedb.org/{media_type}/{}", raw.id),
    };
    Extended {
        facts,
        base: SearchItem {
            media_type: Some(media_type.to_string()),
            id: raw.id,
            title: Some(raw.title),
            release_date: raw.release_date,
            original_title: None,
            overview: raw.overview,
            poster_path: raw.poster_path,
            backdrop_path: raw.backdrop_path,
            vote_average: raw.vote_average,
        },
        genres: raw.genres.into_iter().map(|g| g.name).collect(),
        runtime: raw
            .runtime
            .or_else(|| raw.episode_run_time.first().copied())
            .or_else(|| raw.last_episode_to_air.as_ref().and_then(|e| e.runtime))
            .filter(|r| *r > 0),
        seasons: raw.seasons,
        fields,
        recommendations: with_type(raw.recommendations.results),
        similar: with_type(raw.similar.results),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_a_movie() {
        let raw: RawDetails = serde_json::from_value(serde_json::json!({
            "id": 603, "title": "The Matrix", "release_date": "1999-03-31", "tagline": "Welcome to the Real World.",
            "status": "Released", "budget": 63000000, "revenue": 0, "runtime": 136, "vote_count": 27000,
            "original_language": "en", "spoken_languages": [{"iso_639_1": "en", "english_name": "English"}],
            "production_countries": [{"iso_3166_1": "US", "name": "United States of America"}],
            "production_companies": [{"name": "Warner Bros. Pictures"}],
            "genres": [{"name": "Action"}],
            "credits": {
                "cast": [{"name": "Keanu Reeves", "character": "Neo", "profile_path": "/k.jpg"}],
                "crew": [
                    {"name": "Joel Silver", "job": "Producer"},
                    {"name": "Lana Wachowski", "job": "Director"},
                    {"name": "Lilly Wachowski", "job": "Director"},
                    {"name": "Someone", "job": "Gaffer"}
                ]
            },
            "keywords": {"keywords": [{"name": "simulated reality"}]},
            "recommendations": {"results": [{"id": 604, "title": "The Matrix Reloaded", "media_type": "movie"}]},
            "similar": {"results": [{"id": 1, "title": "Dark City"}]},
            "release_dates": {"results": [{"iso_3166_1": "US", "release_dates": [
                {"certification": "R", "release_date": "1999-03-31T00:00:00.000Z", "type": 3},
                {"certification": "", "release_date": "1999-09-21T00:00:00.000Z", "type": 5}
            ]}]},
            "watch/providers": {"results": {"US": {"link": "https://www.themoviedb.org/movie/603/watch?locale=US",
                "flatrate": [{"provider_name": "Max", "logo_path": "/max.jpg", "display_priority": 2}],
                "rent": [{"provider_name": "Apple TV", "logo_path": null, "display_priority": 1}]}}}
        }))
        .unwrap();
        let e = extend(raw, "movie", "us");
        let f = &e.fields;
        assert_eq!(f.certification.as_deref(), Some("R"));
        assert_eq!(f.revenue, None, "0 means unknown");
        assert_eq!(f.budget, Some(63_000_000));
        assert_eq!(f.original_language.as_deref(), Some("English"));
        assert_eq!(f.crew[0].job, "Director");
        assert_eq!(f.crew[0].names, vec!["Lana Wachowski", "Lilly Wachowski"]);
        assert_eq!(f.crew.len(), 2, "gaffer is not a key job");
        assert_eq!(f.cast[0].profile_url.as_deref(), Some("https://image.tmdb.org/t/p/w185/k.jpg"));
        assert_eq!(f.release_dates.iter().map(|r| r.kind).collect::<Vec<_>>(), vec!["theatrical", "physical"]);
        assert_eq!(f.watch_providers.iter().map(|p| (p.name.as_str(), p.kind)).collect::<Vec<_>>(), vec![("Max", "stream"), ("Apple TV", "rent")]);
        assert_eq!(e.similar[0].media_type.as_deref(), Some("movie"));
        assert_eq!(f.tmdb_url, "https://www.themoviedb.org/movie/603");
    }

    #[test]
    fn maps_a_series() {
        let raw: RawDetails = serde_json::from_value(serde_json::json!({
            "id": 1396, "name": "Breaking Bad", "first_air_date": "2008-01-20", "last_air_date": "2013-09-29",
            "number_of_seasons": 5, "number_of_episodes": 62, "created_by": [{"name": "Vince Gilligan"}],
            "networks": [{"name": "AMC"}], "last_episode_to_air": {"runtime": 47},
            "aggregate_credits": {"cast": [{"name": "Bryan Cranston", "roles": [{"character": "Walter White"}]}], "crew": [
                {"name": "Vince Gilligan", "jobs": [{"job": "Executive Producer"}, {"job": "Writer"}]},
                {"name": "Michelle MacLaren", "jobs": [{"job": "Director"}]}
            ]},
            "keywords": {"results": [{"name": "drug dealer"}]},
            "content_ratings": {"results": [{"iso_3166_1": "US", "rating": "TV-MA"}]},
            "external_ids": {"imdb_id": "tt0903747"}
        }))
        .unwrap();
        let e = extend(raw, "tv", "GB");
        let f = &e.fields;
        assert_eq!(f.certification.as_deref(), Some("TV-MA"), "falls back to the US rating");
        assert_eq!(f.crew[0].job, "Creator");
        assert!(f.crew.iter().any(|c| c.job == "Writer"));
        assert_eq!(f.cast[0].character.as_deref(), Some("Walter White"));
        assert_eq!(f.keywords, vec!["drug dealer"]);
        assert_eq!(f.imdb_id.as_deref(), Some("tt0903747"));
        assert_eq!(f.number_of_episodes, Some(62));
        assert_eq!(f.networks, vec!["AMC"]);
        assert_eq!(e.runtime, Some(47), "series runtime from the latest episode");
        assert!(!f.crew.iter().any(|c| c.job == "Director"), "per-episode jobs are left out for series");
    }
}
