// crates/blofish-server/src/api/mod.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// HTTP API router that combines the route modules.

//! HTTP API (see docs/API.md).

mod activity;
mod admin;
mod books;
mod discover;
mod libraries;
mod library;
mod music;
mod requests;
mod services;
mod session;
mod storage;
mod sync;
mod system;

use crate::state::AppState;
use axum::Router;

pub fn router() -> Router<AppState> {
    Router::new()
        .merge(session::routes())
        .merge(admin::routes())
        .merge(discover::routes())
        .merge(requests::routes())
        .merge(library::routes())
        .merge(libraries::routes())
        .merge(music::routes())
        .merge(books::routes())
        .merge(activity::routes())
        .merge(system::routes())
        .merge(services::routes())
        .merge(storage::routes())
        .merge(sync::routes())
        .fallback(|| async { crate::error::AppError::NotFound })
}

#[derive(serde::Deserialize)]
pub struct PageQuery {
    pub page: Option<i64>,
    pub page_size: Option<i64>,
}

impl PageQuery {
    pub fn resolve(&self) -> (i64, i64) {
        let size = self.page_size.unwrap_or(25).clamp(1, 500);
        let page = self.page.unwrap_or(1).max(1);
        (page, size)
    }
}

#[derive(serde::Serialize)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
}

#[derive(serde::Serialize)]
pub struct TestResult {
    pub ok: bool,
    pub message: String,
}

impl TestResult {
    pub fn from<E: std::fmt::Display>(r: Result<String, E>) -> Self {
        match r {
            Ok(message) => TestResult { ok: true, message },
            Err(e) => TestResult { ok: false, message: e.to_string() },
        }
    }
}
