// apps/playfish-server/src/stream.rs
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Streams library files as they are, with HTTP range seeking.

//! Streaming files from the library: the file as it is, with seeking (HTTP ranges), for the
//! browser to play. Paths only ever come from Blofish's records, never from the request.

use crate::error::{AppError, AppResult};
use crate::state::AppState;
use axum::extract::Request;
use axum::response::{IntoResponse, Response};
use tower::ServiceExt;
use tower_http::services::ServeFile;

pub async fn file(state: &AppState, blofish_path: &str, req: Request) -> AppResult<Response> {
    let path = state.local_path(blofish_path);
    if !path.is_file() {
        tracing::warn!("stream: {} isn't there (is the media mounted at the same path as in Blofish?)", path.display());
        return Err(AppError::NotFound);
    }
    // Serving a file can't fail as a service (errors come back as responses).
    let Ok(res) = ServeFile::new(&path).oneshot(req).await;
    Ok(res.into_response())
}
