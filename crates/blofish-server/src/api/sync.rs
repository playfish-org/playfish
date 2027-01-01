// crates/blofish-server/src/api/sync.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// API routes that keep other apps in step: change sync and live server-sent events.

//! API keys, and keeping other apps in step with the library: GET /sync (catch up) and
//! GET /events (live, as server-sent events).

use crate::api_keys::{self, ApiKey};
use crate::auth::Admin;
use crate::changes;
use crate::error::{AppError, AppResult, bad};
use crate::state::AppState;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::routing::{delete, get};
use axum::{Json, Router};
use futures::stream::{self, Stream, StreamExt};
use libfish_model::SyncPage;
use serde::{Deserialize, Serialize};
use std::convert::Infallible;
use std::time::Duration;

/// How often /events looks for new changes.
const POLL: Duration = Duration::from_secs(2);

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/keys", get(list_keys).post(create_key))
        .route("/keys/{id}", delete(delete_key))
        .route("/key", get(this_key))
        .route("/sync", get(sync))
        .route("/events", get(events))
}

async fn list_keys(State(s): State<AppState>, _a: Admin) -> AppResult<Json<Vec<ApiKey>>> {
    Ok(Json(api_keys::list(&s.db).await?))
}

#[derive(Deserialize)]
struct NewKey {
    name: String,
    /// "read" (the default) or "service".
    #[serde(default)]
    kind: Option<String>,
}

#[derive(Serialize)]
struct CreatedKey {
    /// The key itself: shown this once.
    key: String,
    #[serde(flatten)]
    api_key: ApiKey,
}

async fn create_key(State(s): State<AppState>, Admin(user): Admin, Json(b): Json<NewKey>) -> AppResult<Json<CreatedKey>> {
    let name = b.name.trim();
    if name.is_empty() {
        return Err(bad("give the key a name, e.g. the app that will use it"));
    }
    let kind = match b.kind.as_deref().map(str::trim) {
        None | Some("") | Some("read") => "read",
        Some("service") => "service",
        Some(_) => return Err(bad("a key is a read key or a service key")),
    };
    let (key, api_key) = api_keys::create(&s.db, user.id, name, kind).await?;
    Ok(Json(CreatedKey { key, api_key }))
}

async fn delete_key(State(s): State<AppState>, _a: Admin, Path(id): Path<i64>) -> AppResult<StatusCode> {
    if api_keys::delete(&s.db, id).await? { Ok(StatusCode::NO_CONTENT) } else { Err(AppError::NotFound) }
}

/// What the key a call came with is (its kind and name), so an app can tell what it may do.
async fn this_key(State(s): State<AppState>, parts: axum::http::request::Parts) -> AppResult<Json<libfish_model::KeyInfo>> {
    let headers = &parts.headers;
    let h = |name| headers.get(name).and_then(|v: &axum::http::HeaderValue| v.to_str().ok()).map(str::trim);
    let key = h("x-api-key").or_else(|| h("authorization").and_then(|v| v.strip_prefix("Bearer "))).ok_or(AppError::Unauthorized)?;
    let found = api_keys::find(&s.db, key).await?.ok_or(AppError::Unauthorized)?;
    if found.kind == "service" {
        crate::service_from::check(&s, crate::auth::peer(&parts)).await.map_err(AppError::Refused)?;
    }
    Ok(Json(libfish_model::KeyInfo { kind: found.kind, name: found.name }))
}

#[derive(Deserialize)]
struct Since {
    since: Option<i64>,
}

async fn sync(State(s): State<AppState>, _a: Admin, Query(q): Query<Since>) -> AppResult<Json<SyncPage>> {
    Ok(Json(changes::sync(&s.db, q.since).await?))
}

/// Server-sent events: `ready` (data `{"seq": n}`) when connected, then `change` for each
/// change (data: a LibraryChange; the event id is its seq), and `reset` (data `{"seq": n}`)
/// when the client is too far behind and must fetch the whole library again. Resumes after the
/// `Last-Event-ID` header (browsers send it when reconnecting) or `?since=`.
async fn events(
    State(s): State<AppState>,
    _a: Admin,
    headers: HeaderMap,
    Query(q): Query<Since>,
) -> AppResult<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
    let resume = headers.get("last-event-id").and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse().ok()).or(q.since);
    let (latest, pruned) = changes::position(&s.db).await?;
    let (from, reset) = match resume {
        Some(n) if changes::can_resume(n, latest, pruned) => (n, false),
        Some(_) => (latest, true),
        None => (latest, false),
    };
    let first = if reset { seq_event("reset", latest) } else { seq_event("ready", from) };

    // Each step waits, then sends what changed since `last` (possibly nothing).
    let later = stream::unfold((s, from), |(s, last)| async move {
        tokio::time::sleep(POLL).await;
        let (events, last) = match next(&s, last).await {
            Ok(x) => x,
            Err(e) => {
                tracing::warn!("library events: {e}");
                (vec![], last)
            }
        };
        Some((stream::iter(events), (s, last)))
    })
    .flatten();
    // (Ends when Blofish stops, so it can: clients reconnect, resuming where they were.)
    let all = stream::once(async move { first }).chain(later).map(Ok).take_until(crate::stopping());
    Ok(Sse::new(all).keep_alive(KeepAlive::default()))
}

/// The events after `last`, and the seq to carry on from.
async fn next(s: &AppState, last: i64) -> anyhow::Result<(Vec<Event>, i64)> {
    let (latest, pruned) = changes::position(&s.db).await?;
    if last < pruned || last > latest {
        return Ok((vec![seq_event("reset", latest)], latest));
    }
    let mut out = vec![];
    let mut last = last;
    for c in changes::after(&s.db, last).await? {
        last = c.seq;
        out.push(Event::default().event("change").id(c.seq.to_string()).json_data(&c)?);
    }
    Ok((out, last))
}

fn seq_event(name: &str, seq: i64) -> Event {
    Event::default().event(name).data(format!("{{\"seq\":{seq}}}"))
}
