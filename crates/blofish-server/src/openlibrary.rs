// crates/blofish-server/src/openlibrary.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// OpenLibrary client for ebook works, authors and covers.

//! Ebook metadata: OpenLibrary (works, authors, covers). No key needed.

use anyhow::{Context, bail};
use serde::Deserialize;
use std::time::Duration;

const OL: &str = "https://openlibrary.org";
const USER_AGENT: &str = concat!("blofish/", env!("CARGO_PKG_VERSION"), " ( self-hosted media manager )");

#[derive(Debug, Clone, Deserialize)]
pub struct Work {
    /// "/works/OL17373843W"
    pub key: String,
    pub title: String,
    #[serde(default)]
    pub subtitle: Option<String>,
    #[serde(default)]
    pub author_name: Vec<String>,
    #[serde(default)]
    pub author_key: Vec<String>,
    #[serde(default)]
    pub first_publish_year: Option<i64>,
    #[serde(default)]
    pub cover_i: Option<i64>,
}

impl Work {
    pub fn cover(&self) -> Option<String> {
        self.cover_i.map(|c| format!("https://covers.openlibrary.org/b/id/{c}-L.jpg"))
    }
    /// "OL17373843W"
    pub fn id(&self) -> String {
        self.key.trim_start_matches("/works/").to_string()
    }
}

#[derive(Deserialize)]
struct Search {
    #[serde(default)]
    docs: Vec<Work>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AuthorDoc {
    /// "OL7468980A"
    pub key: String,
    pub name: String,
    #[serde(default)]
    pub top_work: Option<String>,
    #[serde(default)]
    pub birth_date: Option<String>,
}

#[derive(Deserialize)]
struct AuthorSearch {
    #[serde(default)]
    docs: Vec<AuthorDoc>,
}

#[derive(Clone)]
pub struct OpenLibrary {
    http: reqwest::Client,
}

impl OpenLibrary {
    pub fn new(http: reqwest::Client) -> Self {
        OpenLibrary { http }
    }

    async fn get<T: serde::de::DeserializeOwned>(&self, path: &str, query: &[(&str, String)]) -> anyhow::Result<T> {
        for attempt in 0..3u64 {
            let r =
                self.http.get(format!("{OL}{path}")).query(query).header(reqwest::header::USER_AGENT, USER_AGENT).timeout(Duration::from_secs(30)).send().await;
            match r {
                Ok(r) if r.status().is_success() => return r.json::<T>().await.context("OpenLibrary answered with something unexpected"),
                Ok(r) if r.status().as_u16() == 429 || r.status().is_server_error() => {}
                Ok(r) => bail!("OpenLibrary returned {}", r.status()),
                Err(_) => {}
            }
            tokio::time::sleep(Duration::from_secs(1 + attempt * 2)).await;
        }
        bail!("OpenLibrary didn't answer; try again later")
    }

    const FIELDS: &'static str = "key,title,subtitle,author_name,author_key,first_publish_year,cover_i";

    pub async fn search(&self, title: &str, author: Option<&str>) -> anyhow::Result<Vec<Work>> {
        let mut q = vec![("title", title.to_string()), ("limit", "10".into()), ("fields", Self::FIELDS.into())];
        if let Some(a) = author {
            q.push(("author", a.to_string()));
        }
        Ok(self.get::<Search>("/search.json", &q).await?.docs)
    }

    /// An author's works published in English, the most published first, without omnibus
    /// editions ("The Martian / Artemis / Project Hail Mary").
    pub async fn author_works(&self, author_key: &str) -> anyhow::Result<Vec<Work>> {
        let q = [
            ("author_key", author_key.to_string()),
            ("language", "eng".into()),
            ("limit", "100".into()),
            ("fields", Self::FIELDS.into()),
            ("sort", "editions".into()),
        ];
        Ok(self.get::<Search>("/search.json", &q).await?.docs.into_iter().filter(|w| !w.title.contains(" / ")).collect())
    }

    pub async fn find_authors(&self, name: &str) -> anyhow::Result<Vec<AuthorDoc>> {
        Ok(self.get::<AuthorSearch>("/search/authors.json", &[("q", name.to_string()), ("limit", "10".into())]).await?.docs)
    }
}
