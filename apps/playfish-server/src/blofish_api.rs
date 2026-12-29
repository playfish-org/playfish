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
//! Who gets through: admins, watching as their main profile (other profiles are never admins).
//! Explore and Downloads will open parts of it to others.
//!
//! Also here: the key's kind and changing the key (Admin → Libraries).

use crate::api::CurrentUser;
use crate::error::{AppError, AppResult, bad};
use crate::state::AppState;
use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderName, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, put};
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
    Router::new().route("/blofish/{*path}", any(pass_on)).route("/admin/source/blofish-key", put(set_key))
}

/// Whether this person may reach Blofish's API through Playfish.
fn may_reach(u: &crate::api::User) -> bool {
    u.role == "admin"
}

async fn pass_on(State(s): State<AppState>, CurrentUser(u): CurrentUser, method: Method, uri: Uri, headers: HeaderMap, body: Body) -> AppResult<Response> {
    if !may_reach(&u) {
        return Err(AppError::Forbidden);
    }
    let client = s.blofish().await.ok_or_else(|| bad("Playfish plays its own library: there's no Blofish to pass this on to"))?;
    // (Under /api: the path as it came, still percent-encoded, and its query.)
    let path = uri.path().strip_prefix("/blofish").filter(|p| p.starts_with('/')).ok_or(AppError::NotFound)?;
    let path_and_query = match uri.query() {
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
    let mut answer = Response::builder().status(status);
    for name in ANSWERED {
        if let Some(v) = r.headers().get(&name) {
            answer = answer.header(name, v.clone());
        }
    }
    answer.body(Body::from_stream(r.bytes_stream())).map_err(|e| AppError::Internal(e.into()))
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
