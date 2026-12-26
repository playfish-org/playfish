// apps/playfish-server/src/error.rs
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Playfish's application error type and its HTTP responses.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;

#[derive(Debug)]
pub enum AppError {
    BadRequest(String),
    Unauthorized,
    Forbidden,
    NotFound,
    /// Playfish isn't connected to Blofish yet, or Blofish can't be reached.
    Blofish(String),
    /// Too much is being converted already.
    Busy(String),
    /// An admin stopped this stream.
    Stopped(String),
    Internal(anyhow::Error),
}

pub type AppResult<T> = Result<T, AppError>;

pub fn bad(msg: impl Into<String>) -> AppError {
    AppError::BadRequest(msg.into())
}

impl From<sqlx::Error> for AppError {
    fn from(e: sqlx::Error) -> Self {
        match e {
            sqlx::Error::RowNotFound => AppError::NotFound,
            e => AppError::Internal(e.into()),
        }
    }
}

/// Errors from the Blofish client: "not there" stays 404, the rest says Blofish is the trouble.
impl From<anyhow::Error> for AppError {
    fn from(e: anyhow::Error) -> Self {
        if blofish_client::is_not_found(&e) { AppError::NotFound } else { AppError::Blofish(format!("{e:#}")) }
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, msg) = match self {
            AppError::BadRequest(m) => (StatusCode::BAD_REQUEST, m),
            AppError::Unauthorized => (StatusCode::UNAUTHORIZED, "sign in first".into()),
            AppError::Forbidden => (StatusCode::FORBIDDEN, "only an admin can do that".into()),
            AppError::NotFound => (StatusCode::NOT_FOUND, "not found".into()),
            AppError::Blofish(m) => (StatusCode::BAD_GATEWAY, m),
            AppError::Busy(m) => (StatusCode::SERVICE_UNAVAILABLE, m),
            AppError::Stopped(m) => (StatusCode::GONE, m),
            AppError::Internal(e) => {
                tracing::error!("{e:#}");
                (StatusCode::INTERNAL_SERVER_ERROR, "something went wrong; see Playfish's log".into())
            }
        };
        (status, Json(serde_json::json!({ "error": msg }))).into_response()
    }
}
