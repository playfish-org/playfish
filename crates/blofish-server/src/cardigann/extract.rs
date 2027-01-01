// crates/blofish-server/src/cardigann/extract.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Extracts rows and fields from HTML, XML and JSON search responses.

//! Rows and fields out of HTML, XML and JSON responses.

use super::definition::{Field, Rows, Selector};
use super::filters;
use super::template::{self, Vars};
use anyhow::{anyhow, bail};
use dom_query::{Document, Matcher, NodeRef, Selection};
use serde_json::Value;
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Html,
    Xml,
    Json,
}

impl Kind {
    pub fn from_response(t: Option<&str>) -> Kind {
        match t.map(str::to_ascii_lowercase).as_deref() {
            Some("json") => Kind::Json,
            Some("xml") => Kind::Xml,
            _ => Kind::Html,
        }
    }
}

// ---------------------------------------------------------------- selectors (HTML/XML)

/// Adapt a definition selector for dom_query: quote bare `:contains(text)` arguments and, for
/// XML, rename `link` elements (HTML treats `<link>` as empty, so XML is parsed with it renamed).
pub fn css(sel: &str, kind: Kind) -> String {
    static CONTAINS: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r#":contains\(\s*([^"'\s)][^)]*?)\s*\)"#).unwrap());
    let mut s = CONTAINS.replace_all(sel, |c: &regex::Captures| format!(":contains(\"{}\")", c[1].replace('"', "\\\""))).into_owned();
    if kind == Kind::Xml {
        // namespace prefixes are dropped from XML element names (`torznab\\:attr` → `attr`)
        static NS: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"[A-Za-z][\w-]*\\:").unwrap());
        s = NS.replace_all(&s, "").into_owned();
        static SPECIAL: once_cell::sync::Lazy<fancy_regex::Regex> =
            once_cell::sync::Lazy::new(|| fancy_regex::Regex::new(&format!(r"(^|[\s>+~,(])({})(?=$|[\s>+~,.:\[#)])", HTML_SPECIAL.join("|"))).unwrap());
        s = SPECIAL.replace_all(&s, "${1}cg-${2}").into_owned();
    }
    s
}

pub fn matcher(sel: &str) -> anyhow::Result<Matcher> {
    Matcher::new(sel).map_err(|_| anyhow!("unsupported selector {sel:?}"))
}

/// Element names the HTML parser treats specially (void, auto-closing, table structure, raw
/// text…). In XML documents they are renamed `cg-<name>`, and selectors are rewritten to match.
const HTML_SPECIAL: &[&str] = &[
    "link",
    "image",
    "img",
    "meta",
    "base",
    "br",
    "hr",
    "input",
    "source",
    "area",
    "col",
    "embed",
    "param",
    "track",
    "wbr",
    "table",
    "tr",
    "td",
    "th",
    "tbody",
    "thead",
    "tfoot",
    "caption",
    "colgroup",
    "p",
    "li",
    "dd",
    "dt",
    "option",
    "optgroup",
    "select",
    "form",
    "head",
    "body",
    "html",
    "script",
    "style",
    "textarea",
    "title",
    "frame",
    "frameset",
    "noscript",
    "template",
    "button",
    "a",
    "svg",
    "math",
    "iframe",
    "object",
    "plaintext",
    "xmp",
];

/// Parse an HTML page, or an XML document re-serialised so the HTML parser can't misread it.
pub fn parse_markup(body: &str, kind: Kind) -> Document {
    if kind != Kind::Xml {
        return Document::from(body);
    }
    match xml_to_markup(body) {
        Ok(m) => Document::from(m),
        Err(e) => {
            tracing::debug!("XML could not be read ({e}); parsing it as HTML");
            Document::from(body)
        }
    }
}

fn xml_to_markup(xml: &str) -> anyhow::Result<String> {
    use quick_xml::events::Event;
    fn local(name: &[u8]) -> String {
        let n = String::from_utf8_lossy(name);
        let n = n.rsplit(':').next().unwrap_or("").to_ascii_lowercase();
        if HTML_SPECIAL.contains(&n.as_str()) { format!("cg-{n}") } else { n }
    }
    fn esc(s: &str) -> String {
        s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
    }
    fn open(e: &quick_xml::events::BytesStart, out: &mut String) {
        out.push('<');
        out.push_str(&local(e.name().as_ref()));
        for a in e.attributes().flatten() {
            let key = String::from_utf8_lossy(a.key.as_ref()).into_owned();
            if key.starts_with("xmlns") {
                continue;
            }
            let key = key.rsplit(':').next().unwrap_or("").to_string();
            let val = a.unescape_value().map(|v| v.into_owned()).unwrap_or_else(|_| String::from_utf8_lossy(&a.value).into_owned());
            out.push_str(&format!(" {key}=\"{}\"", esc(&val)));
        }
        out.push('>');
    }
    let mut r = quick_xml::Reader::from_str(xml);
    let mut out = String::with_capacity(xml.len());
    loop {
        match r.read_event()? {
            Event::Start(e) => open(&e, &mut out),
            Event::Empty(e) => {
                open(&e, &mut out);
                out.push_str(&format!("</{}>", local(e.name().as_ref())));
            }
            Event::End(e) => out.push_str(&format!("</{}>", local(e.name().as_ref()))),
            Event::Text(t) => out.push_str(&esc(&t.unescape().map(|c| c.into_owned()).unwrap_or_else(|_| String::from_utf8_lossy(&t).into_owned()))),
            Event::CData(t) => out.push_str(&esc(&String::from_utf8_lossy(&t.into_inner()))),
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(out)
}

/// Text content of a node, skipping the subtrees in `skip` (the `remove:` selector).
fn text_of(node: &NodeRef, skip: &HashSet<dom_query::NodeId>) -> String {
    if skip.is_empty() {
        return node.text().to_string();
    }
    let mut out = String::new();
    fn walk(n: &NodeRef, skip: &HashSet<dom_query::NodeId>, out: &mut String) {
        for c in n.children() {
            if skip.contains(&c.id) {
                continue;
            }
            if c.is_text() {
                out.push_str(&c.text());
            } else {
                walk(&c, skip, out);
            }
        }
    }
    walk(node, skip, &mut out);
    out
}

/// Find the first element for `sel` within `row`; `:root…` searches the whole document.
fn find<'a>(doc: &'a Document, row: &Selection<'a>, sel: &str) -> anyhow::Result<Option<NodeRef<'a>>> {
    let trimmed = sel.trim();
    if let Some(rest) = trimmed.strip_prefix(":root") {
        let rest = rest.trim();
        if rest.is_empty() {
            return Ok(Some(doc.root()));
        }
        let rest = rest.strip_prefix(':').map(|r| format!(":{r}")).unwrap_or_else(|| rest.to_string());
        // ":root:contains(x)" style: test the root itself
        if rest.starts_with(':') {
            let m = matcher(&format!("html{rest}"))?;
            return Ok(doc.select_matcher(&m).nodes().first().cloned());
        }
        let m = matcher(&rest)?;
        return Ok(doc.select_matcher(&m).nodes().first().cloned());
    }
    let m = matcher(trimmed)?;
    Ok(row.select_matcher(&m).nodes().first().cloned())
}

/// Select the rows of a markup document. `after: n` folds the next n rows into each row.
pub fn markup_rows<'a>(doc: &'a Document, rows: &Rows, vars: &Vars, kind: Kind) -> anyhow::Result<Vec<Selection<'a>>> {
    let sel = css(&template::render(&rows.selector, vars)?, kind);
    let m = matcher(&sel)?;
    let found: Vec<NodeRef<'a>> = doc.select_matcher(&m).nodes().to_vec();
    if rows.after == 0 {
        return Ok(found.into_iter().map(Selection::from).collect());
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i < found.len() {
        let row = found[i];
        for extra in found.iter().skip(i + 1).take(rows.after) {
            for child in extra.children() {
                row.append_child(&child);
            }
        }
        out.push(Selection::from(row));
        i += rows.after + 1;
    }
    Ok(out)
}

/// The value of one selector block within a row (or the document). `Ok(None)` = not found.
pub fn markup_value(doc: &Document, row: &Selection, f: &FieldLike, vars: &Vars, kind: Kind) -> anyhow::Result<Option<String>> {
    if let Some(t) = &f.text {
        let v = template::render(t, vars)?;
        return filters::apply(f.filters, v, vars).map(Some);
    }
    let Some(sel) = &f.selector else { bail!("field has neither selector nor text") };
    let sel = css(&template::render(sel, vars)?, kind);
    let Some(node) = find(doc, row, &sel)? else { return Ok(None) };
    let value = if !f.case.is_empty() {
        let mut hit = None;
        for (case_sel, result) in f.case {
            let matched = case_sel == "*" || {
                let cs = css(case_sel, kind);
                let m = matcher(&cs)?;
                node.is_match(&m) || !Selection::from(node).select_matcher(&m).is_empty()
            };
            if matched {
                hit = Some(template::render(result, vars)?);
                break;
            }
        }
        match hit {
            Some(v) => v,
            None => bail!("no case matched for {sel:?}"),
        }
    } else if let Some(attr) = &f.attribute {
        match node.attr(attr) {
            Some(v) => v.to_string(),
            None => return Ok(None),
        }
    } else {
        let mut skip = HashSet::new();
        if let Some(remove) = &f.remove {
            let m = matcher(&css(remove, kind))?;
            for n in Selection::from(node).select_matcher(&m).nodes() {
                skip.insert(n.id);
            }
        }
        text_of(&node, &skip)
    };
    filters::apply(f.filters, value.trim().to_string(), vars).map(Some)
}

/// The parts of a field or selector block that extraction needs.
pub struct FieldLike<'a> {
    pub selector: &'a Option<String>,
    pub attribute: &'a Option<String>,
    pub text: &'a Option<String>,
    pub filters: &'a [super::definition::Filter],
    pub remove: &'a Option<String>,
    pub case: &'a [(String, String)],
}

impl<'a> From<&'a Field> for FieldLike<'a> {
    fn from(f: &'a Field) -> Self {
        FieldLike { selector: &f.selector, attribute: &f.attribute, text: &f.text, filters: &f.filters, remove: &f.remove, case: &f.case }
    }
}

impl<'a> From<&'a Selector> for FieldLike<'a> {
    fn from(s: &'a Selector) -> Self {
        FieldLike { selector: &s.selector, attribute: &s.attribute, text: &s.text, filters: &s.filters, remove: &s.remove, case: &[] }
    }
}

// ---------------------------------------------------------------- JSON

/// A JSON row and, for `multiple` rows, the parent object (`..field` selectors).
#[derive(Debug, Clone)]
pub struct JsonRow {
    pub item: Value,
    pub parent: Option<Value>,
}

/// "data.movies", "$", "$.data[0].id", "torrents[0]" → node.
pub fn json_path(root: &Value, path: &str) -> Option<Value> {
    let p = path.trim();
    let p = p.strip_prefix('$').unwrap_or(p);
    let p = p.strip_prefix('.').unwrap_or(p);
    let mut cur = root.clone();
    if p.is_empty() {
        return Some(cur);
    }
    for seg in split_path(p) {
        cur = match seg {
            Seg::Key(k) => match cur {
                Value::Object(mut m) => m.remove(&k)?,
                _ => return None,
            },
            Seg::Index(i) => match cur {
                Value::Array(mut a) if i < a.len() => a.swap_remove(i),
                _ => return None,
            },
        };
    }
    Some(cur)
}

enum Seg {
    Key(String),
    Index(usize),
}

fn split_path(p: &str) -> Vec<Seg> {
    let mut out = Vec::new();
    for part in p.split('.') {
        let mut rest = part;
        if let Some(b) = rest.find('[') {
            if b > 0 {
                out.push(Seg::Key(rest[..b].to_string()));
            }
            rest = &rest[b..];
            while let Some(stripped) = rest.strip_prefix('[') {
                let end = stripped.find(']').unwrap_or(stripped.len());
                if let Ok(i) = stripped[..end].trim().parse() {
                    out.push(Seg::Index(i));
                }
                rest = stripped.get(end + 1..).unwrap_or("");
            }
        } else if !rest.is_empty() {
            out.push(Seg::Key(rest.to_string()));
        }
    }
    out
}

pub fn json_text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => {
            if *b {
                "True".into()
            } else {
                "False".into()
            }
        }
        Value::Number(n) => n.to_string(),
        Value::Array(a) => a.iter().map(json_text).collect::<Vec<_>>().join(","),
        Value::Object(_) => v.to_string(),
    }
}

/// `path:has(key)`, `path:not(key)`, `path:has(key:contains(text))` → (path, conditions).
fn split_json_selector(sel: &str) -> (String, Vec<(bool, String, Option<String>)>) {
    let mut path = sel.to_string();
    let mut conds = Vec::new();
    while let Some(pos) = path.rfind(":has(").or_else(|| path.rfind(":not(")) {
        let negate = path[pos..].starts_with(":not(");
        let inner = path[pos + 5..].trim_end_matches(')').to_string();
        let (key, contains) = match inner.find(":contains(") {
            Some(c) => (inner[..c].to_string(), Some(inner[c + 10..].trim_end_matches(')').trim_matches(['"', '\'']).to_string())),
            None => (inner, None),
        };
        conds.push((negate, key, contains));
        path.truncate(pos);
    }
    (path, conds)
}

fn json_matches(item: &Value, conds: &[(bool, String, Option<String>)]) -> bool {
    conds.iter().all(|(negate, key, contains)| {
        let v = json_path(item, key).filter(|v| !v.is_null());
        let ok = match (v, contains) {
            (Some(v), Some(text)) => json_text(&v).contains(text.as_str()),
            (Some(_), None) => true,
            (None, _) => false,
        };
        ok != *negate
    })
}

pub fn json_rows(root: &Value, rows: &Rows, vars: &Vars) -> anyhow::Result<Vec<JsonRow>> {
    let sel = template::render(&rows.selector, vars)?;
    let (path, conds) = split_json_selector(&sel);
    let node = json_path(root, &path).unwrap_or(Value::Null);
    let items: Vec<Value> = match node {
        Value::Array(a) => a,
        Value::Null => vec![],
        Value::Object(m) if path.trim().is_empty() || path.trim() == "$" => vec![Value::Object(m)],
        Value::Object(m) => m.into_iter().map(|(_, v)| v).collect(),
        other => vec![other],
    };
    let mut out = Vec::new();
    for item in items.into_iter().filter(|i| json_matches(i, &conds)) {
        match &rows.attribute {
            None => out.push(JsonRow { item, parent: None }),
            Some(attr) => {
                let Some(sub) = json_path(&item, attr).filter(|v| !v.is_null()) else {
                    if rows.missing_attribute_equals_no_results {
                        continue;
                    }
                    bail!("row is missing {attr}");
                };
                if rows.multiple {
                    if let Value::Array(subs) = sub {
                        out.extend(subs.into_iter().map(|s| JsonRow { item: s, parent: Some(item.clone()) }));
                    }
                } else {
                    out.push(JsonRow { item: sub, parent: Some(item.clone()) });
                }
            }
        }
    }
    Ok(out)
}

pub fn json_value(row: &JsonRow, f: &FieldLike, vars: &Vars) -> anyhow::Result<Option<String>> {
    if let Some(t) = &f.text {
        let v = template::render(t, vars)?;
        return filters::apply(f.filters, v, vars).map(Some);
    }
    let Some(sel) = &f.selector else { bail!("field has neither selector nor text") };
    let sel = template::render(sel, vars)?;
    let (src, path) = match sel.strip_prefix("..") {
        Some(rest) => (row.parent.as_ref().unwrap_or(&row.item), rest),
        None => (&row.item, sel.as_str()),
    };
    let (path, conds) = split_json_selector(path);
    let Some(v) = json_path(src, &path).filter(|v| !v.is_null() && json_matches(v, &conds)) else { return Ok(None) };
    let text = json_text(&v);
    let value = if f.case.is_empty() {
        text
    } else {
        match f.case.iter().find(|(k, _)| k == "*" || *k == text) {
            Some((_, result)) => template::render(result, vars)?,
            None => bail!("no case matched {text:?}"),
        }
    };
    filters::apply(f.filters, value.trim().to_string(), vars).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cardigann::definition::{Field, Rows};

    fn rows(sel: &str) -> Rows {
        serde_yaml::from_str(&format!("selector: {}", serde_json::to_string(sel).unwrap())).unwrap()
    }

    #[test]
    fn html_rows_and_fields() {
        let html = r#"<table><tbody>
            <tr><td><a href="/torrent/1/">Movie.2020.1080p</a> <span class="x">junk</span></td><td>1.5 GB</td><td>12</td></tr>
            <tr><td>We couldn't find anything for</td></tr>
        </tbody></table>"#;
        let doc = parse_markup(html, Kind::Html);
        let v = Vars::default();
        let r = markup_rows(&doc, &rows(r#"tr:has(td):not(:contains("We couldn't find anything for"))"#), &v, Kind::Html).unwrap();
        assert_eq!(r.len(), 1);
        let title: Field = serde_yaml::from_str("selector: td:nth-child(1)\nremove: span").unwrap();
        assert_eq!(markup_value(&doc, &r[0], &(&title).into(), &v, Kind::Html).unwrap().unwrap(), "Movie.2020.1080p");
        let link: Field = serde_yaml::from_str("selector: a[href^=\"/torrent/\"]\nattribute: href").unwrap();
        assert_eq!(markup_value(&doc, &r[0], &(&link).into(), &v, Kind::Html).unwrap().unwrap(), "/torrent/1/");
        let unquoted: Field = serde_yaml::from_str("selector: 'td:contains(GB)'").unwrap();
        assert_eq!(markup_value(&doc, &r[0], &(&unquoted).into(), &v, Kind::Html).unwrap().unwrap(), "1.5 GB");
        let case: Field = serde_yaml::from_str("selector: td:nth-child(3)\ncase:\n  'td:contains(\"12\")': hot\n  '*': cold").unwrap();
        assert_eq!(markup_value(&doc, &r[0], &(&case).into(), &v, Kind::Html).unwrap().unwrap(), "hot");
    }

    #[test]
    fn xml_link_and_cdata() {
        let xml = r#"<?xml version="1.0"?><rss xmlns:tv="x"><channel><atom:link href="self" rel="self"/><image><url>u</url></image><item><title><![CDATA[A & B]]></title><link>https://x/1</link><torznab:attr name="peers" value="3"/><tv:raw_title>Raw</tv:raw_title><torznab:attr name="seeders" value="9"/></item><item><title>Second</title></item></channel></rss>"#;
        let doc = parse_markup(xml, Kind::Xml);
        let v = Vars::default();
        let r = markup_rows(&doc, &rows("rss > channel > item"), &v, Kind::Xml).unwrap();
        assert_eq!(r.len(), 2, "self-closing tags must not swallow the next item");
        let link: Field = serde_yaml::from_str("selector: link").unwrap();
        assert_eq!(markup_value(&doc, &r[0], &(&link).into(), &v, Kind::Xml).unwrap().unwrap(), "https://x/1");
        let title: Field = serde_yaml::from_str("selector: title").unwrap();
        assert_eq!(markup_value(&doc, &r[0], &(&title).into(), &v, Kind::Xml).unwrap().unwrap(), "A & B");
        let raw: Field = serde_yaml::from_str("selector: raw_title").unwrap();
        assert_eq!(markup_value(&doc, &r[0], &(&raw).into(), &v, Kind::Xml).unwrap().unwrap(), "Raw");
        let seeders: Field = serde_yaml::from_str("selector: 'torznab\\:attr[name=\"seeders\"]'\nattribute: value").unwrap();
        assert_eq!(markup_value(&doc, &r[0], &(&seeders).into(), &v, Kind::Xml).unwrap().unwrap(), "9");
    }

    #[test]
    fn json_rows_multiple_and_parent() {
        let j: Value = serde_json::from_str(r#"{"data":{"movies":[{"title":"M","torrents":[{"quality":"1080p"},{"quality":"720p"}]}]}}"#).unwrap();
        let mut r = rows("data.movies");
        r.attribute = Some("torrents".into());
        r.multiple = true;
        let v = Vars::default();
        let out = json_rows(&j, &r, &v).unwrap();
        assert_eq!(out.len(), 2);
        let q: Field = serde_yaml::from_str("selector: quality").unwrap();
        let t: Field = serde_yaml::from_str("selector: ..title").unwrap();
        assert_eq!(json_value(&out[1], &(&q).into(), &v).unwrap().unwrap(), "720p");
        assert_eq!(json_value(&out[1], &(&t).into(), &v).unwrap().unwrap(), "M");
        let tpb: Value = serde_json::from_str(r#"[{"id":"1","username":"bob"},{"id":"2","username":"eve"}]"#).unwrap();
        assert_eq!(json_rows(&tpb, &rows("$:has(username:contains(eve))"), &v).unwrap().len(), 1);
        assert_eq!(json_path(&tpb, "$[0].id").unwrap(), Value::String("1".into()));
    }
}
