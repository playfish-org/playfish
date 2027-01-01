// crates/blofish-server/src/cardigann/filters.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Cardigann value filters and date, size and number parsing.

//! Cardigann value filters (`filters:` lists), plus the date, size and number parsing
//! that turns scraped text into release fields.

use super::definition::Filter;
use super::template::{self, Vars};
use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveTime, TimeZone, Utc};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Apply a filter chain. String arguments are templates (e.g. `append: " {{ .Result.year }}"`).
pub fn apply(filters: &[Filter], mut data: String, vars: &Vars) -> anyhow::Result<String> {
    for f in filters {
        let args: Vec<String> = f.args().iter().map(|a| template::render(a, vars)).collect::<anyhow::Result<_>>()?;
        data = apply_one(&f.name, &args, data)?;
    }
    Ok(data)
}

fn arg(args: &[String], i: usize) -> &str {
    args.get(i).map(String::as_str).unwrap_or("")
}

fn apply_one(name: &str, args: &[String], data: String) -> anyhow::Result<String> {
    Ok(match name {
        "querystring" => {
            let base = url::Url::parse("http://localhost/")?;
            let u = base.join(data.trim())?;
            u.query_pairs().find(|(k, _)| k == arg(args, 0)).map(|(_, v)| v.into_owned()).unwrap_or_default()
        }
        "dateparse" | "timeparse" => match parse_layout(&data, arg(args, 0)) {
            Some(d) => rfc3339(d),
            None => anyhow::bail!("date {data:?} does not match layout {:?}", arg(args, 0)),
        },
        "regexp" => {
            let re = regex(arg(args, 0))?;
            match re.captures(&data)? {
                Some(c) => c.get(1).or_else(|| c.get(0)).map(|m| m.as_str().to_string()).unwrap_or_default(),
                None => String::new(),
            }
        }
        "re_replace" => re_replace(&data, arg(args, 0), arg(args, 1))?,
        "split" => {
            let sep = arg(args, 0).chars().next().unwrap_or(' ');
            let parts: Vec<&str> = data.split(sep).collect();
            let mut pos: i64 = arg(args, 1).trim().parse().unwrap_or(0);
            if pos < 0 {
                pos += parts.len() as i64;
            }
            parts.get(pos.max(0) as usize).map(|s| s.to_string()).unwrap_or_default()
        }
        "replace" => data.replace(arg(args, 0), arg(args, 1)),
        "trim" => match args.first().filter(|a| !a.is_empty()) {
            Some(cut) => data.trim_matches(|c| cut.contains(c)).to_string(),
            None => data.trim().to_string(),
        },
        "append" => data + arg(args, 0),
        "prepend" => format!("{}{data}", arg(args, 0)),
        "tolower" => data.to_lowercase(),
        "toupper" => data.to_uppercase(),
        "urldecode" => percent_encoding::percent_decode_str(&data.replace('+', " ")).decode_utf8_lossy().into_owned(),
        "urlencode" => url::form_urlencoded::byte_serialize(data.as_bytes()).collect(),
        "htmldecode" => html_decode(&data),
        "htmlencode" => data.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;"),
        "timeago" | "reltime" => rfc3339(time_ago(&data).ok_or_else(|| anyhow::anyhow!("cannot read relative time {data:?}"))?),
        "fuzzytime" => rfc3339(from_unknown(&data).ok_or_else(|| anyhow::anyhow!("cannot read date {data:?}"))?),
        "validfilename" => data.chars().filter(|c| !r#"<>:"/\|?*"#.contains(*c) && !c.is_control()).collect(),
        "diacritics" => strip_diacritics(&data),
        "jsonjoinarray" => {
            let v: serde_json::Value = serde_json::from_str(&data)?;
            let node = super::extract::json_path(&v, arg(args, 0)).unwrap_or(serde_json::Value::Null);
            match node {
                serde_json::Value::Array(a) => a.iter().map(super::extract::json_text).collect::<Vec<_>>().join(arg(args, 1)),
                other => super::extract::json_text(&other),
            }
        }
        "validate" => {
            let allowed: Vec<String> = arg(args, 0).split(',').map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()).collect();
            data.split(|c: char| !c.is_alphanumeric()).filter(|w| allowed.contains(&w.to_lowercase())).collect::<Vec<_>>().join(", ")
        }
        // debugging helpers and row-level filters are no-ops on values
        "strdump" | "hexdump" | "andmatch" => data,
        other => {
            tracing::debug!("unknown cardigann filter {other}, ignored");
            data
        }
    })
}

// ---------------------------------------------------------------- regex (.NET flavour)

static REGEX_CACHE: Mutex<Option<HashMap<String, Arc<fancy_regex::Regex>>>> = Mutex::new(None);

/// Compile (and cache) a .NET-style pattern. Unicode block names (`\p{IsCJKUnifiedIdeographs}`)
/// are translated to the closest script class.
pub fn regex(pattern: &str) -> anyhow::Result<Arc<fancy_regex::Regex>> {
    if let Some(r) = REGEX_CACHE.lock().unwrap().as_ref().and_then(|m| m.get(pattern).cloned()) {
        return Ok(r);
    }
    let translated = pattern
        .replace(r"\p{IsCJKUnifiedIdeographs}", r"\p{Han}")
        .replace(r"\p{IsCyrillic}", r"\p{Cyrillic}")
        .replace(r"\p{IsGreek}", r"\p{Greek}")
        .replace(r"\p{IsArabic}", r"\p{Arabic}")
        .replace(r"\p{IsHebrew}", r"\p{Hebrew}")
        .replace(r"\p{IsThai}", r"\p{Thai}")
        .replace(r"\p{IsHangulSyllables}", r"\p{Hangul}")
        .replace(r"\p{IsHiragana}", r"\p{Hiragana}")
        .replace(r"\p{IsKatakana}", r"\p{Katakana}");
    let re =
        Arc::new(fancy_regex::RegexBuilder::new(&translated).backtrack_limit(1_000_000).build().map_err(|e| anyhow::anyhow!("bad regex {pattern:?}: {e}"))?);
    REGEX_CACHE.lock().unwrap().get_or_insert_with(HashMap::new).insert(pattern.to_string(), re.clone());
    Ok(re)
}

pub fn re_replace(input: &str, pattern: &str, replacement: &str) -> anyhow::Result<String> {
    let re = regex(pattern)?;
    // .NET writes `$1` / `${name}` like Rust, so the replacement passes through as is.
    Ok(re.try_replacen(input, 0, replacement)?.into_owned())
}

// ---------------------------------------------------------------- text helpers

pub fn html_decode(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest.find(';').filter(|e| *e <= 10);
        let decoded = end.and_then(|e| {
            let ent = &rest[1..e];
            let ch = match ent {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" | "#39" => Some('\''),
                "nbsp" => Some('\u{a0}'),
                _ if ent.starts_with("#x") || ent.starts_with("#X") => u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32),
                _ if ent.starts_with('#') => ent[1..].parse().ok().and_then(char::from_u32),
                _ => None,
            };
            ch.map(|c| (c, e))
        });
        match decoded {
            Some((c, e)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn strip_diacritics(s: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    s.nfd().filter(|c| !unicode_normalization::char::is_combining_mark(*c)).collect()
}

/// "1.5 GB", "700 MiB", "1,234.5 MB", "4.2 ГБ", "123456" → bytes (binary multiples, like Prowlarr).
pub fn parse_size(s: &str) -> Option<i64> {
    static RE: once_cell::sync::Lazy<regex::Regex> =
        once_cell::sync::Lazy::new(|| regex::Regex::new(r"(?i)([\d][\d.,\s]*)\s*(bytes?|[kmgtp]i?b|[kmgtp]o|[кмгт]?б|b)?(?:[^a-zа-я]|$)").unwrap());
    let s = s.replace('\u{a0}', " ");
    let c = RE.captures(s.trim())?;
    let num = parse_decimal(c.get(1)?.as_str())?;
    let unit = c.get(2).map(|m| m.as_str().to_lowercase()).unwrap_or_default();
    let mult: f64 = match unit.chars().next() {
        Some('k') | Some('к') => 1024f64,
        Some('m') | Some('м') => 1024f64.powi(2),
        Some('g') | Some('г') => 1024f64.powi(3),
        Some('t') | Some('т') => 1024f64.powi(4),
        Some('p') => 1024f64.powi(5),
        _ => 1.0,
    };
    Some((num * mult).round() as i64)
}

/// A decimal number written with either "," or "." as the decimal mark and optional
/// thousands separators.
fn parse_decimal(raw: &str) -> Option<f64> {
    let s: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
    let s = s.trim_end_matches(['.', ',']);
    let normalized = match (s.rfind(','), s.rfind('.')) {
        (Some(c), Some(d)) if c > d => s.replace('.', "").replace(',', "."), // 1.234,5
        (Some(_), Some(_)) => s.replace(',', ""),                            // 1,234.5
        (Some(c), None) => {
            let decimals = s.len() - c - 1;
            if s.matches(',').count() == 1 && decimals != 3 { s.replace(',', ".") } else { s.replace(',', "") }
        }
        _ => s.to_string(),
    };
    normalized.parse().ok()
}

/// "1,234" → 1234; anything without digits → None.
pub fn parse_int(s: &str) -> Option<i64> {
    let digits: String = s.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return None;
    }
    if let Some(n) = s.trim().strip_suffix(['k', 'K']).and_then(parse_decimal) {
        return Some((n * 1000.0) as i64);
    }
    digits.parse().ok()
}

// ---------------------------------------------------------------- dates

fn rfc3339(d: DateTime<Utc>) -> String {
    d.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// Parse with a .NET (`yyyy-MM-dd HH:mm zzz`) or Go (`2006-01-02 15:04 -0700`) layout.
pub fn parse_layout(data: &str, layout: &str) -> Option<DateTime<Utc>> {
    let fmt = if layout.chars().any(|c| c.is_ascii_digit()) { go_to_strftime(layout) } else { dotnet_to_strftime(layout) };
    parse_with(data.trim(), &fmt)
}

fn parse_with(data: &str, fmt: &str) -> Option<DateTime<Utc>> {
    use chrono::format::{Parsed, StrftimeItems, parse};
    let mut p = Parsed::new();
    parse(&mut p, data, StrftimeItems::new(fmt)).ok()?;
    let now = Utc::now();
    if p.year.is_none() && p.year_mod_100.is_none() {
        p.set_year(now.year() as i64).ok()?;
    }
    if p.month.is_none() {
        p.set_month(1).ok()?;
    }
    if p.day.is_none() {
        p.set_day(1).ok()?;
    }
    let date = p.to_naive_date().ok()?;
    let time = if p.hour_mod_12.is_some() || p.hour_div_12.is_some() {
        if p.minute.is_none() {
            p.set_minute(0).ok()?;
        }
        p.to_naive_time().ok()?
    } else {
        NaiveTime::MIN
    };
    let offset = p.offset.unwrap_or(0);
    let naive = date.and_time(time) - Duration::seconds(offset as i64);
    let mut d = Utc.from_utc_datetime(&naive);
    // a layout without a year that lands in the future means last year
    if fmt.find("%Y").or(fmt.find("%y")).is_none() && d > now + Duration::days(1) {
        d = d.with_year(d.year() - 1).unwrap_or(d);
    }
    Some(d)
}

fn dotnet_to_strftime(layout: &str) -> String {
    let c: Vec<char> = layout.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if ch == '\'' || ch == '"' {
            i += 1;
            while i < c.len() && c[i] != ch {
                push_literal(&mut out, c[i]);
                i += 1;
            }
            i += 1;
            continue;
        }
        if ch == '\\' && i + 1 < c.len() {
            push_literal(&mut out, c[i + 1]);
            i += 2;
            continue;
        }
        let mut n = 1;
        while i + n < c.len() && c[i + n] == ch {
            n += 1;
        }
        let spec = match (ch, n) {
            ('y', 1 | 2) => "%y",
            ('y', _) => "%Y",
            ('M', 1 | 2) => "%m",
            ('M', 3) => "%b",
            ('M', _) => "%B",
            ('d', 1 | 2) => "%d",
            ('d', 3) => "%a",
            ('d', _) => "%A",
            ('H', _) => "%H",
            ('h', _) => "%I",
            ('m', _) => "%M",
            ('s', _) => "%S",
            ('t', _) => "%p",
            ('f' | 'F', 3) => "%3f",
            ('f' | 'F', 6) => "%6f",
            ('f' | 'F', _) => "%9f",
            ('z', _) | ('K', _) => "%z",
            _ => {
                for _ in 0..n {
                    push_literal(&mut out, ch);
                }
                i += n;
                continue;
            }
        };
        out.push_str(spec);
        i += n;
    }
    out
}

fn go_to_strftime(layout: &str) -> String {
    const TOKENS: &[(&str, &str)] = &[
        ("January", "%B"),
        ("Monday", "%A"),
        ("Z07:00", "%z"),
        ("-07:00", "%z"),
        ("-0700", "%z"),
        ("2006", "%Y"),
        ("Jan", "%b"),
        ("Mon", "%a"),
        ("MST", "%Z"),
        ("_2", "%e"),
        ("01", "%m"),
        ("02", "%d"),
        ("03", "%I"),
        ("04", "%M"),
        ("05", "%S"),
        ("06", "%y"),
        ("15", "%H"),
        ("PM", "%p"),
        ("pm", "%p"),
        ("1", "%m"),
        ("2", "%d"),
        ("3", "%I"),
        ("4", "%M"),
        ("5", "%S"),
    ];
    let mut out = String::new();
    let mut rest = layout;
    'outer: while !rest.is_empty() {
        for (tok, spec) in TOKENS {
            if let Some(r) = rest.strip_prefix(tok) {
                out.push_str(spec);
                rest = r;
                continue 'outer;
            }
        }
        let ch = rest.chars().next().unwrap();
        push_literal(&mut out, ch);
        rest = &rest[ch.len_utf8()..];
    }
    out
}

fn push_literal(out: &mut String, ch: char) {
    if ch == '%' {
        out.push_str("%%");
    } else {
        out.push(ch);
    }
}

/// "3 hours ago", "an hour", "1 week 2 days ago", "2h 5m" → that long before now.
pub fn time_ago(s: &str) -> Option<DateTime<Utc>> {
    static RE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| {
        regex::Regex::new(r"(?i)(\d+(?:[.,]\d+)?|an?)\s*(sec|second|min|minute|hour|hr|h|day|d|week|wk|w|month|mon|year|yr|y|s|m)").unwrap()
    });
    let lower = s.to_lowercase();
    if lower.trim() == "now" || lower.contains("just now") {
        return Some(Utc::now());
    }
    let mut secs = 0f64;
    let mut any = false;
    for c in RE.captures_iter(&lower) {
        let n = match &c[1] {
            "a" | "an" => 1.0,
            v => v.replace(',', ".").parse().unwrap_or(0.0),
        };
        let unit = &c[2];
        let per: f64 = match unit {
            "sec" | "second" | "s" => 1.0,
            "min" | "minute" | "m" => 60.0,
            "hour" | "hr" | "h" => 3600.0,
            "day" | "d" => 86400.0,
            "week" | "wk" | "w" => 7.0 * 86400.0,
            "month" | "mon" => 30.0 * 86400.0,
            _ => 365.0 * 86400.0,
        };
        secs += n * per;
        any = true;
    }
    any.then(|| Utc::now() - Duration::seconds(secs as i64))
}

/// Best-effort date parsing for scraped text (Prowlarr's `FromUnknown`).
pub fn from_unknown(raw: &str) -> Option<DateTime<Utc>> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let lower = s.to_lowercase();
    // unix timestamps
    if s.chars().all(|c| c.is_ascii_digit()) {
        let n: i64 = s.parse().ok()?;
        return match s.len() {
            13 => Utc.timestamp_millis_opt(n).single(),
            9..=11 => Utc.timestamp_opt(n, 0).single(),
            _ => None,
        };
    }
    if let Ok(d) = DateTime::parse_from_rfc3339(s) {
        return Some(d.with_timezone(&Utc));
    }
    if let Ok(d) = DateTime::parse_from_rfc2822(s) {
        return Some(d.with_timezone(&Utc));
    }
    for (word, days) in [("today", 0), ("yesterday", 1), ("tomorrow", -1)] {
        if let Some(rest) = lower.strip_prefix(word) {
            let date = (Utc::now() - Duration::days(days)).date_naive();
            let time = parse_time_of_day(rest.trim_start_matches([',', ' ', 'a', 't'])).unwrap_or(NaiveTime::MIN);
            return Some(Utc.from_utc_datetime(&date.and_time(time)));
        }
    }
    if (lower.contains("ago") || lower.contains("now") || lower.ends_with(" min") || lower.ends_with(" mins"))
        && let Some(d) = time_ago(&lower)
    {
        return Some(d);
    }
    // strip ordinals: 1st 2nd 3rd 4th
    static ORD: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"(?i)\b(\d{1,2})(st|nd|rd|th)\b").unwrap());
    let cleaned = ORD.replace_all(s, "$1").replace(['\u{a0}'], " ");
    const FORMATS: &[&str] = &[
        "%Y-%m-%d %H:%M:%S %z",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S%z",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M",
        "%Y-%m-%d",
        "%Y/%m/%d %H:%M:%S",
        "%Y/%m/%d %H:%M",
        "%Y/%m/%d",
        "%d.%m.%Y %H:%M:%S",
        "%d.%m.%Y %H:%M",
        "%d.%m.%Y",
        "%d-%m-%Y %H:%M:%S",
        "%d-%m-%Y %H:%M",
        "%d-%m-%Y",
        "%d/%m/%Y %H:%M:%S",
        "%d/%m/%Y %H:%M",
        "%d/%m/%Y",
        "%m/%d/%Y %H:%M:%S",
        "%m/%d/%Y %I:%M:%S %p",
        "%m/%d/%Y",
        "%b %d, %Y %H:%M",
        "%b %d, %Y",
        "%b %d %Y",
        "%B %d, %Y",
        "%B %d %Y",
        "%d %b %Y %H:%M:%S",
        "%d %b %Y %H:%M",
        "%d %b %Y",
        "%d %B %Y %H:%M",
        "%d %B %Y",
        "%a, %d %b %Y %H:%M:%S %z",
        "%a, %d %b %Y %H:%M:%S",
        "%a %b %d %H:%M:%S %Y",
        "%d %b %y",
        "%b %d",
        "%d %b",
    ];
    for f in FORMATS {
        if let Some(d) = parse_with(cleaned.trim(), f) {
            return Some(d);
        }
    }
    // a date anywhere inside longer text
    static ISO: once_cell::sync::Lazy<regex::Regex> =
        once_cell::sync::Lazy::new(|| regex::Regex::new(r"\d{4}-\d{2}-\d{2}(?:[ T]\d{2}:\d{2}(?::\d{2})?)?").unwrap());
    if let Some(m) = ISO.find(&cleaned)
        && m.as_str() != s
    {
        return from_unknown(m.as_str());
    }
    None
}

fn parse_time_of_day(s: &str) -> Option<NaiveTime> {
    let s = s.trim();
    for f in ["%H:%M:%S", "%H:%M", "%I:%M %p", "%I:%M%p"] {
        if let Ok(t) = NaiveTime::parse_from_str(s, f) {
            return Some(t);
        }
    }
    None
}

#[allow(dead_code)]
fn date_only(d: NaiveDate) -> DateTime<Utc> {
    Utc.from_utc_datetime(&d.and_time(NaiveTime::MIN))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cardigann::definition::Filter;

    fn f(name: &str, args: serde_yaml::Value) -> Filter {
        Filter { name: name.into(), args: Some(args) }
    }

    #[test]
    fn filters_chain() {
        let v = Vars::default();
        let chain = vec![
            f("re_replace", serde_yaml::from_str(r#"["(?i)\\bSeason[\\s\\.]+(\\d)\\b", "S0$1"]"#).unwrap()),
            f("append", serde_yaml::Value::String(" x".into())),
            f("replace", serde_yaml::from_str(r#"[" x", "!"]"#).unwrap()),
        ];
        assert_eq!(apply(&chain, "Show Season 2".into(), &v).unwrap(), "Show S02!");
        assert_eq!(apply_one("regexp", &["(\\d+) seeds".into()], "42 seeds".into()).unwrap(), "42");
        assert_eq!(apply_one("split", &["/".into(), "-1".into()], "a/b/c".into()).unwrap(), "c");
        assert_eq!(apply_one("querystring", &["id".into()], "/dl.php?id=77&x=1".into()).unwrap(), "77");
        assert_eq!(apply_one("trim", &[], "  hi  ".into()).unwrap(), "hi");
        assert_eq!(apply_one("diacritics", &["replace".into()], "Amélie".into()).unwrap(), "Amelie");
    }

    #[test]
    fn dates() {
        let d = parse_layout("2024-03-05 14:30 +00:00", "yyyy-MM-dd HH:mm zzz").unwrap();
        assert_eq!(rfc3339(d), "2024-03-05T14:30:00Z");
        let d = parse_layout("Tue, 05 Mar 2024 14:30:00 +0100", "ddd, dd MMM yyyy HH:mm:ss zzz").unwrap();
        assert_eq!(rfc3339(d), "2024-03-05T13:30:00Z");
        let d = parse_layout("Mar 5, 2024, 2 PM +00:00", "MMM d, yyyy, h tt zzz").unwrap();
        assert_eq!(rfc3339(d), "2024-03-05T14:00:00Z");
        let d = parse_layout("2024-03-05 14:30:00", "2006-01-02 15:04:05").unwrap();
        assert_eq!(rfc3339(d), "2024-03-05T14:30:00Z");
        assert_eq!(rfc3339(from_unknown("1709649000").unwrap()), "2024-03-05T14:30:00Z");
        assert_eq!(rfc3339(from_unknown("2024-03-05 14:30:00").unwrap()), "2024-03-05T14:30:00Z");
        assert_eq!(rfc3339(from_unknown("5th Mar 2024").unwrap()), "2024-03-05T00:00:00Z");
        let ago = from_unknown("3 hours ago").unwrap();
        assert!((Utc::now() - ago - Duration::hours(3)).num_seconds().abs() < 5);
        assert!(time_ago("an hour ago").is_some());
    }

    #[test]
    fn sizes_and_numbers() {
        assert_eq!(parse_size("1.5 GB"), Some(1_610_612_736));
        assert_eq!(parse_size("700 MiB"), Some(734_003_200));
        assert_eq!(parse_size("1,234.5 MB"), Some(1_294_467_072));
        assert_eq!(parse_size("1,5 GB"), Some(1_610_612_736));
        assert_eq!(parse_size("4 ГБ"), Some(4_294_967_296));
        assert_eq!(parse_size("123456"), Some(123_456));
        assert_eq!(parse_size("35.3 GB2342"), Some(37_903_086_387), "seed count glued to the unit (1337x)");
        assert_eq!(parse_int("1,234"), Some(1234));
        assert_eq!(parse_int("-"), None);
        assert_eq!(html_decode("a &amp; b &#39;c&#x27;"), "a & b 'c'");
    }
}
