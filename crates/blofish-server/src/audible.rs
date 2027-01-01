// crates/blofish-server/src/audible.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Audiobook metadata from Audible's catalog and Audnexus.

//! Audiobook metadata: Audible's public catalog (the source Audiobookshelf uses too; no key
//! needed) for books, series and narrators, and Audnexus for author bios and photos. Neither
//! is rate limited the way MusicBrainz is, but requests are still spaced a little.

use anyhow::{Context, bail};
use once_cell::sync::Lazy;
use regex::Regex;
use serde::Deserialize;
use std::time::{Duration, Instant};

const CATALOG: &str = "https://api.audible.com/1.0/catalog/products";
const AUDNEXUS: &str = "https://api.audnex.us";
const USER_AGENT: &str = concat!("blofish/", env!("CARGO_PKG_VERSION"), " ( self-hosted media manager )");
const GROUPS: &str = "contributors,product_desc,product_attrs,media,series";
const SPACING: Duration = Duration::from_millis(250);

static GATE: tokio::sync::Mutex<Option<Instant>> = tokio::sync::Mutex::const_new(None);
/// An Audible id in a file name: "Power Moves [B07H4XVBBW].m4b".
static ASIN_IN_NAME: Lazy<Regex> = Lazy::new(|| Regex::new(r"\[(B0[0-9A-Z]{8}|\d{9}[0-9X])\]").unwrap());

pub fn asin_in(name: &str) -> Option<String> {
    ASIN_IN_NAME.captures(name).map(|c| c[1].to_string())
}

#[derive(Debug, Clone, Deserialize)]
pub struct Person {
    #[serde(default)]
    pub asin: Option<String>,
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SeriesRef {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub sequence: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Product {
    pub asin: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub subtitle: Option<String>,
    #[serde(default)]
    pub authors: Vec<Person>,
    #[serde(default)]
    pub narrators: Vec<Person>,
    #[serde(default)]
    pub series: Option<Vec<SeriesRef>>,
    #[serde(default)]
    pub release_date: Option<String>,
    #[serde(default)]
    pub runtime_length_min: Option<i64>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub product_images: Option<std::collections::HashMap<String, String>>,
    #[serde(default)]
    pub publisher_summary: Option<String>,
    #[serde(default)]
    pub merchandising_summary: Option<String>,
}

impl Product {
    pub fn cover(&self) -> Option<String> {
        self.product_images.as_ref().and_then(|i| i.get("500").or_else(|| i.values().next()).cloned())
    }

    /// The description, as plain text.
    pub fn summary(&self) -> String {
        static TAG: Lazy<Regex> = Lazy::new(|| Regex::new(r"<[^>]+>").unwrap());
        let html = self.publisher_summary.clone().or_else(|| self.merchandising_summary.clone()).unwrap_or_default();
        TAG.replace_all(&html.replace("</p>", "\n\n").replace("<br>", "\n"), "")
            .replace("&amp;", "&")
            .replace("&quot;", "\"")
            .replace("&#39;", "'")
            .trim()
            .to_string()
    }

    /// The book's series and its place in it. Audible lists a book's series in no set order
    /// (["The Cosmere", "The Mistborn Saga" 2] one time, the other way round the next): the one
    /// it has a number in, and not a reading-order list ("Riftwar Cycle [Chronological Order]").
    pub fn main_series(&self) -> Option<(String, Option<String>)> {
        let all = self.series.as_ref()?.iter().filter_map(|s| s.title.clone().map(|t| (t, s.sequence.clone().filter(|q| !q.trim().is_empty()))));
        all.min_by_key(|(t, q)| (q.is_none(), t.contains('[')))
    }

    /// Authors only (Audible lists translators and the like as authors too: "Name — Translator").
    pub fn real_authors(&self) -> Vec<&Person> {
        self.authors.iter().filter(|a| !a.name.contains(" - ") && !a.name.contains(" — ")).collect()
    }
}

#[derive(Deserialize)]
struct One {
    product: Product,
}

#[derive(Deserialize)]
struct Many {
    #[serde(default)]
    products: Vec<Product>,
    #[serde(default)]
    total_results: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AuthorInfo {
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub image: Option<String>,
}

#[derive(Clone)]
pub struct Audible {
    http: reqwest::Client,
}

impl Audible {
    pub fn new(http: reqwest::Client) -> Self {
        Audible { http }
    }

    async fn get<T: serde::de::DeserializeOwned>(&self, url: &str, query: &[(&str, String)]) -> anyhow::Result<T> {
        for attempt in 0..4u64 {
            {
                let mut last = GATE.lock().await;
                if let Some(t) = *last
                    && t.elapsed() < SPACING
                {
                    tokio::time::sleep(SPACING - t.elapsed()).await;
                }
                *last = Some(Instant::now());
            }
            let resp = self.http.get(url).query(query).header(reqwest::header::USER_AGENT, USER_AGENT).timeout(Duration::from_secs(30)).send().await;
            match resp {
                Ok(r) if r.status().is_success() => return r.json::<T>().await.context("Audible answered with something unexpected"),
                Ok(r) if r.status().as_u16() == 404 => bail!("not found ({url})"),
                Ok(r) if r.status().as_u16() == 429 || r.status().is_server_error() => {}
                Ok(r) => bail!("{url} returned {}", r.status()),
                Err(_) => {}
            }
            tokio::time::sleep(Duration::from_secs(1 + attempt * 2)).await;
        }
        bail!("Audible didn't answer ({url}); try again later")
    }

    pub async fn product(&self, asin: &str) -> anyhow::Result<Product> {
        Ok(self.get::<One>(&format!("{CATALOG}/{asin}"), &[("response_groups", GROUPS.into())]).await?.product)
    }

    /// Books matching a title (and author), best first.
    pub async fn search(&self, title: &str, author: Option<&str>) -> anyhow::Result<Vec<Product>> {
        let mut q =
            vec![("title", title.to_string()), ("num_results", "10".into()), ("products_sort_by", "Relevance".into()), ("response_groups", GROUPS.into())];
        if let Some(a) = author {
            q.push(("author", a.to_string()));
        }
        Ok(self.get::<Many>(CATALOG, &q).await?.products)
    }

    /// An author's books in one language ("english"), newest first, up to 300.
    pub async fn author_books(&self, author: &str, language: &str) -> anyhow::Result<Vec<Product>> {
        let mut out: Vec<Product> = Vec::new();
        // Audible's pages start at 0.
        for page in 0..6 {
            let many: Many = self
                .get(
                    CATALOG,
                    &[
                        ("author", author.to_string()),
                        ("num_results", "50".into()),
                        ("page", page.to_string()),
                        ("products_sort_by", "-ReleaseDate".into()),
                        ("response_groups", GROUPS.into()),
                    ],
                )
                .await?;
            let n = many.products.len();
            out.extend(many.products.into_iter().filter(|p| p.language.as_deref().is_none_or(|l| l.eq_ignore_ascii_case(language))));
            if n < 50 || ((page + 1) * 50) as i64 >= many.total_results {
                break;
            }
        }
        Ok(out)
    }

    /// Audnexus: authors with this name (Audible ids).
    pub async fn find_authors(&self, name: &str) -> anyhow::Result<Vec<(String, String)>> {
        #[derive(Deserialize)]
        struct Hit {
            asin: String,
            name: String,
        }
        let mut found: Vec<Hit> = self.get(&format!("{AUDNEXUS}/authors"), &[("name", name.to_string())]).await?;
        found.dedup_by(|a, b| a.asin == b.asin);
        let mut out: Vec<(String, String)> = Vec::new();
        for h in found {
            if !out.iter().any(|(a, _)| *a == h.asin) {
                out.push((h.asin, h.name));
            }
        }
        Ok(out)
    }

    /// Audnexus: an author's bio and photo.
    pub async fn author(&self, asin: &str) -> anyhow::Result<AuthorInfo> {
        self.get(&format!("{AUDNEXUS}/authors/{asin}"), &[]).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asins_in_file_names() {
        assert_eq!(asin_in("Power Moves_ Lessons from Davos [B07H4XVBBW].m4b").as_deref(), Some("B07H4XVBBW"));
        assert_eq!(asin_in("Children of Ruin [1549119788].m4b").as_deref(), Some("1549119788"));
        assert_eq!(asin_in("Children of Time (2017).m4b"), None);
    }

    #[test]
    fn summaries_lose_their_html() {
        let p = Product {
            asin: "x".into(),
            title: None,
            subtitle: None,
            authors: vec![],
            narrators: vec![],
            series: None,
            release_date: None,
            runtime_length_min: None,
            language: None,
            product_images: None,
            publisher_summary: Some("<p>A <i>joy</i> &amp; more.</p><p>Two</p>".into()),
            merchandising_summary: None,
        };
        assert_eq!(p.summary(), "A joy & more.\n\nTwo");
    }
}
