// crates/blofish-server/src/cardigann/template.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Go text/template subset interpreter used by Cardigann definitions.

//! The subset of Go's text/template that Cardigann definitions use:
//! `{{ .Var }}`, `{{ if X }}…{{ else if Y }}…{{ else }}…{{ end }}`, `{{ range .List }}{{ . }}{{ end }}`,
//! and the functions `and`, `or`, `not`, `eq`, `ne`, `join`, `re_replace`, `len`.
//! `{{-` / `-}}` trim adjacent whitespace.

use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    Null,
    Str(String),
    List(Vec<String>),
}

impl Val {
    pub fn truthy(&self) -> bool {
        match self {
            Val::Null => false,
            Val::Str(s) => !s.is_empty(),
            Val::List(l) => !l.is_empty(),
        }
    }

    pub fn as_string(&self) -> String {
        match self {
            Val::Null => String::new(),
            Val::Str(s) => s.clone(),
            Val::List(l) => l.join(" "),
        }
    }
}

impl From<&str> for Val {
    fn from(s: &str) -> Self {
        Val::Str(s.to_string())
    }
}

impl From<String> for Val {
    fn from(s: String) -> Self {
        Val::Str(s)
    }
}

impl<T: Into<Val>> From<Option<T>> for Val {
    fn from(o: Option<T>) -> Self {
        o.map(Into::into).unwrap_or(Val::Null)
    }
}

/// Variables by their full name, e.g. ".Keywords", ".Config.sort", ".Result.title".
#[derive(Debug, Clone, Default)]
pub struct Vars(pub HashMap<String, Val>);

impl Vars {
    pub fn set(&mut self, name: impl Into<String>, v: impl Into<Val>) {
        self.0.insert(name.into(), v.into());
    }

    pub fn get(&self, name: &str) -> Val {
        self.0.get(name).cloned().unwrap_or(Val::Null)
    }
}

/// Render a template. Unknown variables render empty; malformed templates are an error.
pub fn render(src: &str, vars: &Vars) -> anyhow::Result<String> {
    if !src.contains("{{") {
        return Ok(src.to_string());
    }
    let tokens = tokenize(src)?;
    let mut pos = 0;
    let nodes = parse_nodes(&tokens, &mut pos, &[])?;
    if pos != tokens.len() {
        anyhow::bail!("template: unexpected {{{{ {} }}}}", action_text(&tokens[pos]));
    }
    let mut out = String::new();
    exec(&nodes, vars, &Val::Null, &mut out)?;
    Ok(out)
}

// ---------------------------------------------------------------- lexing

#[derive(Debug, Clone)]
enum Token {
    Text(String),
    Action(String),
}

fn action_text(t: &Token) -> &str {
    match t {
        Token::Text(s) | Token::Action(s) => s,
    }
}

fn tokenize(src: &str) -> anyhow::Result<Vec<Token>> {
    let mut out = Vec::new();
    let mut rest = src;
    let mut trim_next_text = false;
    while let Some(start) = rest.find("{{") {
        let mut text = rest[..start].to_string();
        if trim_next_text {
            text = text.trim_start().to_string();
        }
        let after = &rest[start + 2..];
        let trim_left = after.starts_with('-') && after[1..].starts_with(|c: char| c.is_whitespace());
        if trim_left {
            text = text.trim_end().to_string();
        }
        if !text.is_empty() {
            out.push(Token::Text(text));
        }
        let body_start = if trim_left { 1 } else { 0 };
        let end = find_action_end(&after[body_start..]).ok_or_else(|| anyhow::anyhow!("template: unclosed {{{{"))?;
        let mut body = &after[body_start..body_start + end];
        trim_next_text = false;
        if body.ends_with('-') && body[..body.len() - 1].ends_with(|c: char| c.is_whitespace()) {
            body = &body[..body.len() - 1];
            trim_next_text = true;
        }
        out.push(Token::Action(body.trim().to_string()));
        rest = &after[body_start + end + 2..];
    }
    let mut text = rest.to_string();
    if trim_next_text {
        text = text.trim_start().to_string();
    }
    if !text.is_empty() {
        out.push(Token::Text(text));
    }
    Ok(out)
}

/// Position of the closing `}}`, skipping over quoted strings.
fn find_action_end(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'"' => {
                i += 1;
                while i < b.len() && b[i] != b'"' {
                    if b[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
            }
            b'`' => {
                i += 1;
                while i < b.len() && b[i] != b'`' {
                    i += 1;
                }
            }
            b'}' if b.get(i + 1) == Some(&b'}') => return Some(i),
            _ => {}
        }
        i += 1;
    }
    None
}

// ---------------------------------------------------------------- parsing

#[derive(Debug, Clone)]
enum Node {
    Text(String),
    Out(Expr),
    If { branches: Vec<(Expr, Vec<Node>)>, otherwise: Vec<Node> },
    Range { list: Expr, body: Vec<Node>, otherwise: Vec<Node> },
}

#[derive(Debug, Clone)]
enum Expr {
    Var(String),
    Dot,
    Str(String),
    Call(String, Vec<Expr>),
}

/// Parse until one of `stop` actions ("else", "end", …); leaves `pos` at the stop token.
fn parse_nodes(tokens: &[Token], pos: &mut usize, stop: &[&str]) -> anyhow::Result<Vec<Node>> {
    let mut nodes = Vec::new();
    while *pos < tokens.len() {
        match &tokens[*pos] {
            Token::Text(t) => {
                nodes.push(Node::Text(t.clone()));
                *pos += 1;
            }
            Token::Action(a) => {
                let word = a.split_whitespace().next().unwrap_or("");
                if stop.contains(&word) {
                    return Ok(nodes);
                }
                *pos += 1;
                match word {
                    "if" => nodes.push(parse_if(tokens, pos, a[2..].trim())?),
                    "range" => {
                        let list = parse_expr(a[5..].trim())?;
                        let body = parse_nodes(tokens, pos, &["else", "end"])?;
                        let mut otherwise = Vec::new();
                        if is_action(tokens, *pos, "else") {
                            *pos += 1;
                            otherwise = parse_nodes(tokens, pos, &["end"])?;
                        }
                        expect_end(tokens, pos)?;
                        nodes.push(Node::Range { list, body, otherwise });
                    }
                    "" => {} // `{{ }}` or a comment-like empty action
                    _ if a.starts_with("/*") => {}
                    _ => nodes.push(Node::Out(parse_expr(a)?)),
                }
            }
        }
    }
    if stop.is_empty() { Ok(nodes) } else { anyhow::bail!("template: missing {{{{ end }}}}") }
}

fn is_action(tokens: &[Token], pos: usize, word: &str) -> bool {
    matches!(tokens.get(pos), Some(Token::Action(a)) if a.split_whitespace().next() == Some(word))
}

fn expect_end(tokens: &[Token], pos: &mut usize) -> anyhow::Result<()> {
    if is_action(tokens, *pos, "end") {
        *pos += 1;
        Ok(())
    } else {
        anyhow::bail!("template: missing {{{{ end }}}}")
    }
}

fn parse_if(tokens: &[Token], pos: &mut usize, cond: &str) -> anyhow::Result<Node> {
    let mut branches = vec![(parse_expr(cond)?, parse_nodes(tokens, pos, &["else", "end"])?)];
    let mut otherwise = Vec::new();
    loop {
        if is_action(tokens, *pos, "end") {
            *pos += 1;
            break;
        }
        let Some(Token::Action(a)) = tokens.get(*pos) else { anyhow::bail!("template: missing {{{{ end }}}}") };
        *pos += 1;
        let rest = a[4..].trim(); // after "else"
        if let Some(c) = rest.strip_prefix("if ") {
            branches.push((parse_expr(c.trim())?, parse_nodes(tokens, pos, &["else", "end"])?));
        } else {
            otherwise = parse_nodes(tokens, pos, &["end"])?;
            expect_end(tokens, pos)?;
            break;
        }
    }
    Ok(Node::If { branches, otherwise })
}

#[derive(Debug, Clone, PartialEq)]
enum Lex {
    Ident(String),
    Var(String),
    Dot,
    Str(String),
    Open,
    Close,
}

fn lex_expr(s: &str) -> anyhow::Result<Vec<Lex>> {
    let mut out = Vec::new();
    let c: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() || ch == ',' {
            i += 1;
        } else if ch == '(' {
            out.push(Lex::Open);
            i += 1;
        } else if ch == ')' {
            out.push(Lex::Close);
            i += 1;
        } else if ch == '"' {
            let mut v = String::new();
            i += 1;
            while i < c.len() && c[i] != '"' {
                if c[i] == '\\' && i + 1 < c.len() {
                    i += 1;
                    v.push(match c[i] {
                        'n' => '\n',
                        't' => '\t',
                        'r' => '\r',
                        other => other,
                    });
                } else {
                    v.push(c[i]);
                }
                i += 1;
            }
            i += 1;
            out.push(Lex::Str(v));
        } else if ch == '`' {
            let start = i + 1;
            i = start;
            while i < c.len() && c[i] != '`' {
                i += 1;
            }
            out.push(Lex::Str(c[start..i].iter().collect()));
            i += 1;
        } else if ch == '.' {
            let start = i;
            i += 1;
            while i < c.len() && !c[i].is_whitespace() && !matches!(c[i], '(' | ')' | ',') {
                i += 1;
            }
            let name: String = c[start..i].iter().collect();
            out.push(if name == "." { Lex::Dot } else { Lex::Var(name) });
        } else {
            let start = i;
            while i < c.len() && !c[i].is_whitespace() && !matches!(c[i], '(' | ')' | ',') {
                i += 1;
            }
            let word: String = c[start..i].iter().collect();
            // numbers and true/false become strings; everything else is a function name
            if word.chars().all(|c| c.is_ascii_digit() || c == '-' || c == '.') || word == "true" || word == "false" {
                out.push(Lex::Str(word));
            } else {
                out.push(Lex::Ident(word));
            }
        }
    }
    Ok(out)
}

fn parse_expr(s: &str) -> anyhow::Result<Expr> {
    let toks = lex_expr(s)?;
    let mut pos = 0;
    let e = parse_command(&toks, &mut pos)?;
    if pos != toks.len() {
        anyhow::bail!("template: cannot parse {s:?}");
    }
    Ok(e)
}

/// command := operand+   (a leading identifier with arguments is a function call)
fn parse_command(toks: &[Lex], pos: &mut usize) -> anyhow::Result<Expr> {
    let mut operands = Vec::new();
    while *pos < toks.len() && toks[*pos] != Lex::Close {
        operands.push(parse_operand(toks, pos)?);
    }
    match operands.len() {
        0 => anyhow::bail!("template: empty expression"),
        1 => Ok(operands.pop().unwrap()),
        _ => match operands.remove(0) {
            Expr::Call(name, args) if args.is_empty() => Ok(Expr::Call(name, operands)),
            _ => anyhow::bail!("template: can't call a non-function"),
        },
    }
}

fn parse_operand(toks: &[Lex], pos: &mut usize) -> anyhow::Result<Expr> {
    let t = toks[*pos].clone();
    *pos += 1;
    Ok(match t {
        Lex::Var(v) => Expr::Var(v),
        Lex::Dot => Expr::Dot,
        Lex::Str(s) => Expr::Str(s),
        Lex::Ident(f) => Expr::Call(f, vec![]),
        Lex::Open => {
            let e = parse_command(toks, pos)?;
            if toks.get(*pos) != Some(&Lex::Close) {
                anyhow::bail!("template: missing )");
            }
            *pos += 1;
            e
        }
        Lex::Close => anyhow::bail!("template: unexpected )"),
    })
}

// ---------------------------------------------------------------- execution

fn exec(nodes: &[Node], vars: &Vars, dot: &Val, out: &mut String) -> anyhow::Result<()> {
    for n in nodes {
        match n {
            Node::Text(t) => out.push_str(t),
            Node::Out(e) => out.push_str(&eval(e, vars, dot)?.as_string()),
            Node::If { branches, otherwise } => {
                let mut done = false;
                for (cond, body) in branches {
                    if eval(cond, vars, dot)?.truthy() {
                        exec(body, vars, dot, out)?;
                        done = true;
                        break;
                    }
                }
                if !done {
                    exec(otherwise, vars, dot, out)?;
                }
            }
            Node::Range { list, body, otherwise } => {
                let items = match eval(list, vars, dot)? {
                    Val::List(l) => l,
                    Val::Str(s) if !s.is_empty() => vec![s],
                    _ => vec![],
                };
                if items.is_empty() {
                    exec(otherwise, vars, dot, out)?;
                }
                for item in items {
                    exec(body, vars, &Val::Str(item), out)?;
                }
            }
        }
    }
    Ok(())
}

fn eval(e: &Expr, vars: &Vars, dot: &Val) -> anyhow::Result<Val> {
    Ok(match e {
        Expr::Var(v) => vars.get(v),
        Expr::Dot => dot.clone(),
        Expr::Str(s) => Val::Str(s.clone()),
        Expr::Call(name, args) => {
            let a = args.iter().map(|x| eval(x, vars, dot)).collect::<anyhow::Result<Vec<_>>>()?;
            call(name, a)?
        }
    })
}

fn call(name: &str, mut a: Vec<Val>) -> anyhow::Result<Val> {
    Ok(match name {
        // Go semantics: `and` returns the first falsy argument (or the last), `or` the first truthy one.
        "and" => {
            let idx = a.iter().position(|v| !v.truthy()).unwrap_or(a.len().saturating_sub(1));
            if a.is_empty() { Val::Null } else { a.swap_remove(idx) }
        }
        "or" => {
            let idx = a.iter().position(|v| v.truthy()).unwrap_or(a.len().saturating_sub(1));
            if a.is_empty() { Val::Null } else { a.swap_remove(idx) }
        }
        "not" => bool_val(!a.first().is_some_and(|v| v.truthy())),
        "eq" => {
            let first = a.first().cloned().unwrap_or(Val::Null);
            bool_val(a.iter().skip(1).any(|v| same(&first, v)))
        }
        "ne" => bool_val(!same(a.first().unwrap_or(&Val::Null), a.get(1).unwrap_or(&Val::Null))),
        "len" => Val::Str(
            match a.first() {
                Some(Val::List(l)) => l.len(),
                Some(Val::Str(s)) => s.chars().count(),
                _ => 0,
            }
            .to_string(),
        ),
        "join" => {
            let sep = a.get(1).map(Val::as_string).unwrap_or_default();
            match a.first() {
                Some(Val::List(l)) => Val::Str(l.join(&sep)),
                Some(v) => Val::Str(v.as_string()),
                None => Val::Null,
            }
        }
        "re_replace" => {
            let input = a.first().map(Val::as_string).unwrap_or_default();
            let pat = a.get(1).map(Val::as_string).unwrap_or_default();
            let rep = a.get(2).map(Val::as_string).unwrap_or_default();
            Val::Str(super::filters::re_replace(&input, &pat, &rep)?)
        }
        // ignore unknown helpers rather than failing a whole search
        _ => Val::Null,
    })
}

fn same(a: &Val, b: &Val) -> bool {
    match (a, b) {
        (Val::Null, Val::Null) => true,
        (Val::Null, Val::Str(s)) | (Val::Str(s), Val::Null) => s.is_empty(),
        _ => a.as_string() == b.as_string(),
    }
}

fn bool_val(b: bool) -> Val {
    if b { Val::Str("true".into()) } else { Val::Null }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars() -> Vars {
        let mut v = Vars::default();
        v.set(".Keywords", "the matrix");
        v.set(".Config.sort", "seeders");
        v.set(".Config.disablesort", Val::Null);
        v.set(".False", Val::Null);
        v.set(".True", ".True");
        v.set(".Categories", Val::List(vec!["1".into(), "2".into()]));
        v
    }

    #[test]
    fn renders_templates() {
        let v = vars();
        assert_eq!(render("s/{{ .Keywords }}/", &v).unwrap(), "s/the matrix/");
        assert_eq!(render("{{ if .Keywords }}search{{ else }}latest{{ end }}.html", &v).unwrap(), "search.html");
        assert_eq!(render("{{ if .Missing }}a{{ else if .Config.sort }}b{{ else }}c{{ end }}", &v).unwrap(), "b");
        assert_eq!(render("{{ if and (.Keywords) (eq .Config.disablesort .False) }}y{{ else }}n{{ end }}", &v).unwrap(), "y");
        assert_eq!(render("{{ join .Categories \",\" }}", &v).unwrap(), "1,2");
        assert_eq!(render("{{ range .Categories }}cat[]={{ . }}&{{ end }}", &v).unwrap(), "cat[]=1&cat[]=2&");
        assert_eq!(render("{{ re_replace .Keywords \"\\\\s+\" \"-\" }}", &v).unwrap(), "the-matrix");
        assert_eq!(render("{{ or .Missing .Config.sort }}", &v).unwrap(), "seeders");
        // `{{-` trims the space before it, `-}}` the space after it
        assert_eq!(render("a {{- if .Keywords }} b {{ end -}} c", &v).unwrap(), "a b c");
        assert_eq!(render("{{ if .Keywords }}{{ if .Missing }}x{{ else }}nested{{ end }}{{ end }}", &v).unwrap(), "nested");
    }
}
