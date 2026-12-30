// apps/playfish-server/src/blofish_api.rs
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Blofish's API for the people signed in to Playfish, passed on with Playfish's service key.

//! Blofish's API, for the people signed in to Playfish: `/api/blofish/<path>` is passed on to
//! Blofish's `/api/<path>` with Playfish's service key, naming the account the call is for
//! (libfish_model's `acting` headers), so Blofish checks that person's role. Browsers and TVs only
//! ever talk to Playfish; the key stays on the server. Answers, events too, stream back as
//! Blofish sends them.
//!
//! Who gets through: admins, watching as their main profile (other profiles are never admins),
//! to all of it. Others only to the parts their switches open ([`allowed`]): Explore (Discover
//! and their requests) and Downloads (their requests, on their way). What they get back leaves
//! out what they may not watch ([`Limits`]): titles above their age limit, and titles in
//! libraries kept from them.
//!
//! Also here: the key's kind and changing the key (Admin → Libraries).

use crate::api::CurrentUser;
use crate::error::{AppError, AppResult, bad};
use crate::state::AppState;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderName, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, put};
use axum::{Json, Router};
use blofish_client::{Acting, BlofishClient};
use serde::{Deserialize, Serialize};

/// The most a call may send on (settings, a torrent file).
const MAX_BODY: usize = 16 << 20;

/// Headers of a call that Blofish needs (never cookies: Blofish knows the person by the key).
const ASKED: [HeaderName; 4] = [header::CONTENT_TYPE, header::ACCEPT, header::IF_NONE_MATCH, HeaderName::from_static("last-event-id")];
/// Headers of Blofish's answer that are passed back.
const ANSWERED: [HeaderName; 6] = [
    header::CONTENT_TYPE,
    header::CACHE_CONTROL,
    header::ETAG,
    header::LAST_MODIFIED,
    header::CONTENT_DISPOSITION,
    HeaderName::from_static("x-accel-buffering"),
];

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/blofish/{*path}", any(pass_on))
        .route("/movies/{id}/tmdb", get(movie_tmdb))
        .route("/series/{id}/tmdb", get(series_tmdb))
        .route("/admin/source/blofish-key", put(set_key))
}

/// What an answer holds, for leaving out what someone may not watch.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Answer {
    /// Explore's lists: `{results: [item]}`.
    Page,
    /// A title on Explore: an item, with `recommendations` and `similar`.
    Detail,
    /// Requests: `[request]` (with downloads: also the title's ids in the library).
    Requests,
    /// Nothing to leave out (music, an answer to a change).
    Other,
}

/// Whether this person may make this call, and what its answer holds. Admins (on their main
/// profile) may make any; others what Explore and Downloads need, if theirs are on.
fn allowed(u: &crate::api::User, method: &Method, path: &str) -> Option<Answer> {
    let answer = match path {
        "/discover/trending" | "/discover/search" => Answer::Page,
        p if p.starts_with("/discover/") => Answer::Detail,
        "/requests" | "/requests/downloads" if method == Method::GET => Answer::Requests,
        _ => Answer::Other,
    };
    if u.role == "admin" {
        return Some(answer);
    }
    let get = method == Method::GET;
    let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    // Discover (films and series, music) and its titles.
    let discover = match parts.as_slice() {
        ["discover", "trending" | "search"] | ["music", "discover" | "trending"] => true,
        ["discover", "movie" | "tv", id] => number(id),
        ["music", "discover", mbid] => !mbid.is_empty(),
        _ => false,
    };
    let requests = path == "/requests" || path == "/requests/downloads";
    let explore = u.explore
        && ((get && discover)
            || (requests && get)
            || (path == "/requests" && method == Method::POST)
            || (method == Method::DELETE && matches!(parts.as_slice(), ["requests", id] if number(id))));
    let downloads = u.downloads && get && requests;
    // (Which Blofish user they are: the pages tell their own requests by it.)
    let me = (u.explore || u.downloads) && get && path == "/me";
    (explore || downloads || me).then_some(answer)
}

/// What someone may watch, for leaving the rest out of Blofish's answers.
struct Limits<'a> {
    access: &'a crate::access::Access,
    view: crate::access::View<'a>,
    snap: &'a crate::library::Snapshot,
}

impl Limits<'_> {
    /// A title Playfish has (by Blofish's id), by its library and age rating there; None when
    /// Playfish doesn't have it (yet).
    fn title(&self, media_type: &str, id: i64) -> Option<bool> {
        match media_type {
            "movie" => self.snap.movies.iter().find(|m| m.id == id).map(|m| self.view.title_ok(m.root_folder_id, m.facts.certification.as_deref())),
            "tv" => self.snap.series.iter().find(|s| s.id == id).map(|s| self.view.title_ok(s.root_folder_id, s.facts.certification.as_deref())),
            "music" => self.snap.artists.iter().any(|a| a.id == id).then(|| self.view.artist_ok(self.snap, id)),
            _ => None,
        }
    }

    /// An item of Explore: as Playfish has it, or else by the age rating Blofish found.
    fn item(&self, item: &serde_json::Value) -> bool {
        let media_type = item["media_type"].as_str().unwrap_or("movie");
        if let Some(ok) = item["library_id"].as_i64().and_then(|id| self.title(media_type, id)) {
            return ok;
        }
        self.access.rating_ok(item["certification"].as_str())
    }

    /// A request: not for a library kept from them, nor for a title they may not watch.
    fn request(&self, r: &serde_json::Value) -> bool {
        if r["library_id"].as_i64().is_some_and(|l| !self.view.library_ok(l)) {
            return false;
        }
        let ids = [("movie", &r["movie_id"]), ("tv", &r["series_id"]), ("music", &r["artist_id"])];
        !ids.iter().any(|(t, id)| id.as_i64().and_then(|id| self.title(t, id)) == Some(false))
    }

    /// The answer with what they may not watch left out (None: none of it: the title itself).
    fn filter(&self, answer: Answer, mut v: serde_json::Value) -> Option<serde_json::Value> {
        let keep = |list: &mut serde_json::Value, ok: &dyn Fn(&serde_json::Value) -> bool| {
            if let Some(a) = list.as_array_mut() {
                a.retain(|x| ok(x));
            }
        };
        match answer {
            Answer::Page => keep(&mut v["results"], &|x| self.item(x)),
            Answer::Detail => {
                if !self.item(&v) {
                    return None;
                }
                keep(&mut v["recommendations"], &|x| self.item(x));
                keep(&mut v["similar"], &|x| self.item(x));
            }
            Answer::Requests => keep(&mut v, &|x| self.request(x)),
            Answer::Other => {}
        }
        Some(v)
    }
}

async fn pass_on(State(s): State<AppState>, CurrentUser(u): CurrentUser, method: Method, uri: Uri, headers: HeaderMap, body: Body) -> AppResult<Response> {
    let client = s.blofish().await.ok_or_else(|| bad("Playfish plays its own library: there's no Blofish to pass this on to"))?;
    // (Under /api: the path as it came, still percent-encoded, and its query.)
    let path = uri.path().strip_prefix("/blofish").filter(|p| p.starts_with('/')).ok_or(AppError::NotFound)?;
    let answer = allowed(&u, &method, path).ok_or(AppError::Forbidden)?;
    let access = crate::access::for_user(&s.db, &u).await?;
    let limited = !access.unlimited() && answer != Answer::Other;
    let mut query = uri.query().map(str::to_string);
    if limited && access.max_level < 4 && matches!(answer, Answer::Page | Answer::Detail) {
        // (With each title's age rating, to leave out what's above theirs.)
        query = Some(match query {
            Some(q) if !q.is_empty() => format!("{q}&ratings=1"),
            _ => "ratings=1".into(),
        });
    }
    let path_and_query = match query {
        Some(q) => format!("{path}?{q}"),
        None => path.to_string(),
    };
    let mut asked = HeaderMap::new();
    for name in ASKED {
        if let Some(v) = headers.get(&name) {
            asked.insert(name, v.clone());
        }
    }
    let body = axum::body::to_bytes(body, MAX_BODY).await.map_err(|_| bad("that's too much to send on to Blofish"))?;
    // (The account is the person; a profile other than the main one acts as a user.)
    let acting = Acting { id: u.account_id, username: u.account_name.clone(), role: u.role.clone() };
    let r = client.forward(method, &path_and_query, &acting, asked, body.to_vec()).await?;
    let status = r.status();
    if status == StatusCode::UNAUTHORIZED {
        // (Not the person's sign-in: Playfish's key.)
        return Err(AppError::Blofish("Blofish refused Playfish's key (revoked?): give Playfish a new one under Admin → Libraries".into()));
    }
    if limited && status.is_success() {
        let v: serde_json::Value = r.json().await.map_err(|e| AppError::Blofish(format!("unexpected answer from Blofish: {e}")))?;
        let snap = s.snapshot().await;
        let limits = Limits { access: &access, view: crate::access::View::new(&access, &snap), snap: &snap };
        return limits.filter(answer, v).map(|v| Json(v).into_response()).ok_or(AppError::NotFound);
    }
    let mut reply = Response::builder().status(status);
    for name in ANSWERED {
        if let Some(v) = r.headers().get(&name) {
            reply = reply.header(name, v.clone());
        }
    }
    reply.body(Body::from_stream(r.bytes_stream())).map_err(|e| AppError::Internal(e.into()))
}

/// What TMDB says about a film in the library (Discover's page for it, from Blofish: crew, facts,
/// cast, recommendations and similar titles), for anyone who may watch it, Explore or not. What
/// they may not watch is left out of the recommendations, as on Discover.
async fn movie_tmdb(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path(id): Path<i64>) -> AppResult<Response> {
    crate::api::Guard::of(&s, &u).await?.movie(id)?;
    let tmdb_id = s.snapshot().await.movies.iter().find(|m| m.id == id).and_then(|m| m.tmdb_id).ok_or(AppError::NotFound)?;
    tmdb_details(&s, &u, "movie", tmdb_id).await
}

/// The same for a series.
async fn series_tmdb(State(s): State<AppState>, CurrentUser(u): CurrentUser, Path(id): Path<i64>) -> AppResult<Response> {
    crate::api::Guard::of(&s, &u).await?.series(id)?;
    let tmdb_id = s.snapshot().await.series.iter().find(|x| x.id == id).map(|x| x.tmdb_id).ok_or(AppError::NotFound)?;
    tmdb_details(&s, &u, "tv", tmdb_id).await
}

/// Discover's page for a title ("movie" or "tv") from Blofish, as this person may see it.
async fn tmdb_details(s: &AppState, u: &crate::api::User, media_type: &str, tmdb_id: i64) -> AppResult<Response> {
    let client = s.blofish().await.ok_or(AppError::NotFound)?;
    let access = crate::access::for_user(&s.db, u).await?;
    let limited = !access.unlimited();
    let ratings = if limited && access.max_level < 4 { "?ratings=1" } else { "" };
    let acting = Acting { id: u.account_id, username: u.account_name.clone(), role: u.role.clone() };
    let r = client.forward(Method::GET, &format!("/discover/{media_type}/{tmdb_id}{ratings}"), &acting, HeaderMap::new(), Vec::new()).await?;
    if !r.status().is_success() {
        return Err(AppError::Blofish(format!("Blofish couldn't get TMDB's details ({})", r.status())));
    }
    let v: serde_json::Value = r.json().await.map_err(|e| AppError::Blofish(format!("unexpected answer from Blofish: {e}")))?;
    if !limited {
        return Ok(Json(v).into_response());
    }
    let snap = s.snapshot().await;
    let limits = Limits { access: &access, view: crate::access::View::new(&access, &snap), snap: &snap };
    limits.filter(Answer::Detail, v).map(|v| Json(v).into_response()).ok_or(AppError::NotFound)
}

#[derive(Deserialize)]
struct NewKey {
    api_key: String,
}

#[derive(Serialize)]
struct KeyKind {
    /// "read" or "service".
    kind: String,
}

/// Gives Playfish another key for the same Blofish (a service key instead of a read key, or one
/// to replace a revoked key). Checked with Blofish first.
async fn set_key(State(s): State<AppState>, CurrentUser(u): CurrentUser, Json(b): Json<NewKey>) -> AppResult<impl IntoResponse> {
    if u.role != "admin" {
        return Err(AppError::Forbidden);
    }
    let now = s.blofish().await.ok_or_else(|| bad("Playfish plays its own library: it has no Blofish key"))?;
    let client = BlofishClient::new(now.base(), &b.api_key, crate::USER_AGENT).map_err(|e| bad(e.to_string()))?;
    client.check().await.map_err(|e| bad(format!("{e:#}")))?;
    let info = client.key_info().await.map_err(|e| bad(format!("{e:#}")))?;
    s.set_blofish_key(client, &b.api_key).await.map_err(AppError::Internal)?;
    tracing::info!("Playfish has a new Blofish key ({} key, by {})", info.kind, u.account_name);
    Ok(Json(KeyKind { kind: info.kind }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access::{Access, View};
    use crate::library::Snapshot;
    use serde_json::json;

    fn person(role: &str, explore: bool, downloads: bool) -> crate::api::User {
        crate::api::User {
            user_id: 2,
            username: "anna".into(),
            role: role.into(),
            account_id: 2,
            account_name: "anna".into(),
            account_role: role.into(),
            main: true,
            color: String::new(),
            explore,
            downloads,
            picked: true,
        }
    }

    #[test]
    fn what_each_person_may_call() {
        let (get, post, delete) = (Method::GET, Method::POST, Method::DELETE);
        let admin = person("admin", false, false);
        assert_eq!(allowed(&admin, &get, "/settings"), Some(Answer::Other));
        assert_eq!(allowed(&admin, &get, "/discover/trending"), Some(Answer::Page));

        let nothing = person("user", false, false);
        for (m, p) in [(&get, "/discover/trending"), (&get, "/requests"), (&post, "/requests")] {
            assert_eq!(allowed(&nothing, m, p), None, "{m} {p}");
        }

        let explore = person("user", true, false);
        assert_eq!(allowed(&explore, &get, "/discover/search"), Some(Answer::Page));
        assert_eq!(allowed(&explore, &get, "/discover/movie/603"), Some(Answer::Detail));
        assert_eq!(allowed(&explore, &get, "/discover/tv/1399"), Some(Answer::Detail));
        assert_eq!(allowed(&explore, &get, "/music/discover/a74b1b7f-71a5"), Some(Answer::Other));
        assert_eq!(allowed(&explore, &get, "/music/trending"), Some(Answer::Other));
        assert_eq!(allowed(&explore, &get, "/requests"), Some(Answer::Requests));
        assert_eq!(allowed(&explore, &post, "/requests"), Some(Answer::Other));
        assert_eq!(allowed(&explore, &delete, "/requests/12"), Some(Answer::Other));
        for (m, p) in [
            (&get, "/discover/movie/x"),
            (&get, "/settings"),
            (&get, "/queue"),
            (&post, "/requests/12/approve"),
            (&delete, "/requests/x"),
            (&get, "/users"),
            (&get, "/discover/movie/603/../../settings"),
        ] {
            assert_eq!(allowed(&explore, m, p), None, "{m} {p}");
        }

        let downloads = person("user", false, true);
        assert_eq!(allowed(&downloads, &get, "/requests/downloads"), Some(Answer::Requests));
        assert_eq!(allowed(&downloads, &get, "/requests"), Some(Answer::Requests));
        assert_eq!(allowed(&downloads, &post, "/requests"), None);
        assert_eq!(allowed(&downloads, &get, "/discover/trending"), None);
        assert_eq!(allowed(&downloads, &get, "/me"), Some(Answer::Other));
        assert_eq!(allowed(&nothing, &get, "/me"), None);
    }

    #[test]
    fn what_limited_people_get_back() {
        let snap = Snapshot::default();
        let kid = Access { max_level: 2, allow_unrated: false, blocked: vec![5], ..Access::default() };
        let limits = Limits { access: &kid, view: View::new(&kid, &snap), snap: &snap };
        let item = |id: i64, cert: Option<&str>| json!({"media_type": "movie", "tmdb_id": id, "library_id": null, "certification": cert});

        let page = json!({"results": [item(1, Some("G")), item(2, Some("R")), item(3, None), item(4, Some("PG"))], "page": 1});
        let page = limits.filter(Answer::Page, page).unwrap();
        let ids: Vec<i64> = page["results"].as_array().unwrap().iter().map(|x| x["tmdb_id"].as_i64().unwrap()).collect();
        assert_eq!(ids, [1, 4]);

        let mut detail = item(9, Some("PG"));
        detail["recommendations"] = json!([item(10, Some("NC-17")), item(11, Some("G"))]);
        detail["similar"] = json!([item(12, None)]);
        let detail = limits.filter(Answer::Detail, detail).unwrap();
        assert_eq!(detail["recommendations"].as_array().unwrap().len(), 1);
        assert_eq!(detail["similar"].as_array().unwrap().len(), 0);
        assert!(limits.filter(Answer::Detail, item(13, Some("R"))).is_none());

        // Requests: not those going to a library kept from them.
        let requests = json!([{"id": 1, "library_id": 5}, {"id": 2, "library_id": 6}, {"id": 3, "library_id": null}]);
        let requests = limits.filter(Answer::Requests, requests).unwrap();
        let ids: Vec<i64> = requests.as_array().unwrap().iter().map(|x| x["id"].as_i64().unwrap()).collect();
        assert_eq!(ids, [2, 3]);
    }
}
