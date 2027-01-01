// crates/blofish-server/src/tmdb.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// TMDB v3 client for movie and TV metadata.

//! TMDB v3 client (movies and TV metadata): libfish's, with Blofish's key and settings.

pub use libfish_scan::tmdb::*;

/// A key compiled into the binary (like Seerr ships its own), taken from the
/// `BLOFISH_TMDB_API_KEY` environment variable at build time. Kept out of the source.
const BUILT_IN_KEY: Option<&str> = match option_env!("BLOFISH_TMDB_API_KEY") {
    Some(k) => Some(k),
    None => option_env!("ARGUS_TMDB_API_KEY"),
};

pub fn has_built_in_key() -> bool {
    BUILT_IN_KEY.is_some_and(|k| !k.trim().is_empty())
}

/// The key from Settings when one is entered, otherwise the built-in key.
pub fn effective_key(configured: &str) -> &str {
    match configured.trim() {
        "" => BUILT_IN_KEY.unwrap_or("").trim(),
        k => k,
    }
}

/// `BLOFISH_TMDB_URL` overrides the API base (used by tests and for proxies).
fn base() -> String {
    crate::env("TMDB_URL").unwrap_or_else(|_| BASE.to_string())
}

/// What the TMDB client says when there's no key.
pub const NO_KEY: &str = "No TMDB API key: enter one in Settings → General, or build Blofish with BLOFISH_TMDB_API_KEY set";

/// A client with this key (`BLOFISH_TMDB_URL` may point it elsewhere).
pub fn client(http: reqwest::Client, key: &str) -> Tmdb {
    Tmdb::new(http, key).with_base(&base()).with_no_key_message(NO_KEY)
}

#[cfg(test)]
mod tests {
    #[test]
    fn configured_key_wins() {
        assert_eq!(super::effective_key("  abc  "), "abc");
        if !super::has_built_in_key() {
            assert_eq!(super::effective_key(""), "");
        }
    }
}
