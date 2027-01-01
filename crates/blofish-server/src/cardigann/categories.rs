// crates/blofish-server/src/cardigann/categories.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Torznab standard categories and site-to-Torznab category mapping.

//! Torznab (Newznab) standard categories and a definition's site ↔ Torznab mapping.

use super::definition::Definition;

const STANDARD: &[(i64, &str)] = &[
    (1000, "Console"),
    (1010, "Console/NDS"),
    (1020, "Console/PSP"),
    (1030, "Console/Wii"),
    (1040, "Console/XBox"),
    (1050, "Console/XBox 360"),
    (1060, "Console/Wiiware"),
    (1070, "Console/XBox 360 DLC"),
    (1080, "Console/PS3"),
    (1090, "Console/Other"),
    (1110, "Console/3DS"),
    (1120, "Console/PS Vita"),
    (1130, "Console/WiiU"),
    (1140, "Console/XBox One"),
    (1180, "Console/PS4"),
    (2000, "Movies"),
    (2010, "Movies/Foreign"),
    (2020, "Movies/Other"),
    (2030, "Movies/SD"),
    (2040, "Movies/HD"),
    (2045, "Movies/UHD"),
    (2050, "Movies/BluRay"),
    (2060, "Movies/3D"),
    (2070, "Movies/DVD"),
    (2080, "Movies/WEB-DL"),
    (2090, "Movies/x265"),
    (3000, "Audio"),
    (3010, "Audio/MP3"),
    (3020, "Audio/Video"),
    (3030, "Audio/Audiobook"),
    (3040, "Audio/Lossless"),
    (3050, "Audio/Other"),
    (3060, "Audio/Foreign"),
    (4000, "PC"),
    (4010, "PC/0day"),
    (4020, "PC/ISO"),
    (4030, "PC/Mac"),
    (4040, "PC/Mobile-Other"),
    (4050, "PC/Games"),
    (4060, "PC/Mobile-iOS"),
    (4070, "PC/Mobile-Android"),
    (5000, "TV"),
    (5010, "TV/WEB-DL"),
    (5020, "TV/Foreign"),
    (5030, "TV/SD"),
    (5040, "TV/HD"),
    (5045, "TV/UHD"),
    (5050, "TV/Other"),
    (5060, "TV/Sport"),
    (5070, "TV/Anime"),
    (5080, "TV/Documentary"),
    (5090, "TV/x265"),
    (6000, "XXX"),
    (6010, "XXX/DVD"),
    (6020, "XXX/WMV"),
    (6030, "XXX/XviD"),
    (6040, "XXX/x264"),
    (6045, "XXX/UHD"),
    (6050, "XXX/Pack"),
    (6060, "XXX/ImageSet"),
    (6070, "XXX/Other"),
    (6080, "XXX/SD"),
    (6090, "XXX/WEB-DL"),
    (7000, "Books"),
    (7010, "Books/Mags"),
    (7020, "Books/EBook"),
    (7030, "Books/Comics"),
    (7040, "Books/Technical"),
    (7050, "Books/Other"),
    (7060, "Books/Foreign"),
    (8000, "Other"),
    (8010, "Other/Misc"),
    (8020, "Other/Hashed"),
];

const ALIASES: &[(&str, i64)] = &[
    ("PC/Phone-Other", 4040),
    ("PC/Phone-IOS", 4060),
    ("PC/Phone-Android", 4070),
    ("Books/Magazines", 7010),
    ("Audio/Audiobooks", 3030),
    ("TV/HD", 5040),
    ("Movies/WEBDL", 2080),
    ("TV/WEBDL", 5010),
];

/// "Movies/HD" → 2040; unknown subcategories fall back to their parent ("Movies/Whatever" → 2000).
pub fn torznab_id(name: &str) -> Option<i64> {
    let n = name.trim();
    if let Ok(id) = n.parse::<i64>() {
        return Some(id);
    }
    if let Some((id, _)) = STANDARD.iter().find(|(_, s)| s.eq_ignore_ascii_case(n)) {
        return Some(*id);
    }
    if let Some((_, id)) = ALIASES.iter().find(|(s, _)| s.eq_ignore_ascii_case(n)) {
        return Some(*id);
    }
    let parent = n.split('/').next()?;
    STANDARD.iter().find(|(_, s)| s.eq_ignore_ascii_case(parent)).map(|(id, _)| *id)
}

/// Is `cat` in the family of `wanted` (2040 is in 2000, 2040 is in 2040)?
pub fn in_family(cat: i64, wanted: i64) -> bool {
    if wanted % 1000 == 0 { cat / 1000 == wanted / 1000 && cat < 100_000 } else { cat == wanted }
}

#[derive(Debug, Clone)]
struct Entry {
    site: String,
    desc: Option<String>,
    torznab: Option<i64>,
    default: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Categories {
    entries: Vec<Entry>,
}

impl Categories {
    pub fn from_definition(d: &Definition) -> Self {
        let mut entries: Vec<Entry> = d
            .caps
            .categorymappings
            .iter()
            .map(|m| Entry { site: m.id.clone(), desc: m.desc.clone(), torznab: m.cat.as_deref().and_then(torznab_id), default: m.default })
            .collect();
        entries.extend(d.caps.categories.iter().map(|(site, cat)| Entry { site: site.clone(), desc: None, torznab: torznab_id(cat), default: false }));
        Categories { entries }
    }

    /// Site categories for the wanted Torznab categories. Empty `wanted` → the definition's
    /// default categories (or none, meaning "don't filter").
    pub fn to_site(&self, wanted: &[i64]) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for e in &self.entries {
            let hit = if wanted.is_empty() { e.default } else { e.torznab.is_some_and(|t| wanted.iter().any(|w| in_family(t, *w))) };
            if hit && !out.contains(&e.site) {
                out.push(e.site.clone());
            }
        }
        out
    }

    /// Torznab categories for a scraped site category (matched by id, then by description).
    pub fn torznab_for(&self, value: &str) -> Vec<i64> {
        let v = value.trim();
        let mut out: Vec<i64> = self.entries.iter().filter(|e| e.site == v).filter_map(|e| e.torznab).collect();
        if out.is_empty() {
            out = self.entries.iter().filter(|e| e.desc.as_deref().is_some_and(|d| d.eq_ignore_ascii_case(v))).filter_map(|e| e.torznab).collect();
        }
        if out.is_empty()
            && let Some(id) = torznab_id(v).filter(|id| *id >= 1000 && *id < 100_000)
        {
            out.push(id);
        }
        out.dedup();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_families() {
        assert_eq!(torznab_id("Movies/HD"), Some(2040));
        assert_eq!(torznab_id("movies/uhd"), Some(2045));
        assert_eq!(torznab_id("TV/Whatever"), Some(5000));
        assert!(in_family(2040, 2000));
        assert!(!in_family(5040, 2000));
        assert!(in_family(2040, 2040));
    }
}
