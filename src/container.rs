//! Container queries. Blitz gives Stylo no container size, so no `@container`
//! rule ever matches. Each one is unwrapped when the CSS loads: its selectors
//! take `:where([ATTR~="cHASH"])`, of the same specificity (`pHASH` before a
//! pseudo-element, whose own element can be its container), and a comment keeps
//! its prelude. After layout each element gets the tokens of the queries its
//! query container meets, and the page is laid out again until none changes.
//!
//! Blitz applies none of the containment `container-type` implies. Layout
//! containment is a user-agent `contain: layout`. A container whose size comes
//! from its content is laid out empty, as size containment sizes it, and pinned
//! at that size.
//!
//! Stylo parses container units only in Gecko. Each `Ncq*` length becomes
//! `calc(N * var(--cssdiff-cq*, 1sv*))`, and the children of every size
//! container get those variables from its laid-out content box. `cqi` and
//! `cqb` follow each element's own writing mode. A `var()` in a custom
//! property resolves where it is declared, so a custom property holding
//! container units gets a string twin, and the children of every size
//! container declare it again from that twin, where it is used.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::ops::Range;

use blitz_dom::{LocalName, Namespace, NodeId, QualName, UserAgentStylesheet};
use style::properties::ComputedValues;
use style::values::computed::{ContainerType, Float};
use style::values::specified::box_::{DisplayInside, DisplayOutside};

use crate::page::Page;

pub const ATTR: &str = "data-cssdiff-container";
const BOX: &str = "data-cssdiff-container-box";
const PROBE: &str = "data-cssdiff-container-probe";
const PIN: &str = "data-cssdiff-container-pin";
const UNIT: &str = "data-cssdiff-container-unit";
const VERTICAL: &str = "data-cssdiff-vertical";
const VAR: &str = "--cssdiff-cq";
const TWIN: &str = "cssdiff-at-";
const MARK: &str = "/*cssdiff-container ";
const MAX_PASSES: usize = 16;

const SHEET: &str = "[data-cssdiff-container-box] { contain: layout; }
[data-cssdiff-container-probe] > *, [data-cssdiff-container-probe]::before, [data-cssdiff-container-probe]::after { display: none !important; }";

const UNIT_SHEET: &str = "*, *::before, *::after { --cssdiff-cqi: var(--cssdiff-cqw, 1svi); --cssdiff-cqb: var(--cssdiff-cqh, 1svb); }
[data-cssdiff-vertical], [data-cssdiff-vertical]::before, [data-cssdiff-vertical]::after { --cssdiff-cqi: var(--cssdiff-cqh, 1svi); --cssdiff-cqb: var(--cssdiff-cqw, 1svb); }";

/// Also expands the `container` shorthand, which Stylo only parses in Gecko.
pub fn rewrite(css: &str) -> Cow<'_, str> {
    let css = if needs_rewrite(css) {
        let mut out = String::with_capacity(css.len() + 256);
        block(css, &[], false, false, &mut out);
        Cow::Owned(out)
    } else {
        Cow::Borrowed(css)
    };
    match units(&css) {
        Some(out) => Cow::Owned(out),
        None => css,
    }
}

fn ident_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'-' || c == b'\\' || c >= 0x80
}

/// Where the declaration whose value follows `i` ends: before its `;` or the
/// `}` closing its block.
fn declaration_end(b: &[u8], mut i: usize) -> usize {
    let mut depth = 0usize;
    while i < b.len() {
        let next = skip(b, i);
        if next != i {
            i = next;
            continue;
        }
        match b[i] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' => depth = depth.saturating_sub(1),
            b'}' if depth == 0 => return i,
            b'}' => depth -= 1,
            b';' if depth == 0 => return i,
            _ => {}
        }
        i += 1;
    }
    i
}

fn unit_value(unit: &str) -> Option<String> {
    let var = |axis: &str, fallback: &str| format!("var({VAR}{axis}, 1sv{fallback})");
    Some(match unit {
        "cqw" => var("w", "w"),
        "cqh" => var("h", "h"),
        "cqi" => var("i", "i"),
        "cqb" => var("b", "b"),
        "cqmin" => format!("min({}, {})", var("i", "i"), var("b", "b")),
        "cqmax" => format!("max({}, {})", var("i", "i"), var("b", "b")),
        _ => return None,
    })
}

/// Container-relative lengths as `calc()` of the variables, or `None` when
/// there are none.
pub(crate) fn units(css: &str) -> Option<String> {
    let lower = css.to_ascii_lowercase();
    if !lower.contains("cq") {
        return None;
    }
    let customs = custom_declarations(css);
    let mut deferred: Vec<&str> = Vec::new();
    loop {
        let before = deferred.len();
        for (name, value) in &customs {
            let value = &css[value.clone()];
            if !deferred.contains(&&css[name.clone()])
                && (lengths(value).is_some() || deferred.iter().any(|d| references(value, d)))
            {
                deferred.push(&css[name.clone()]);
            }
        }
        if deferred.len() == before {
            break;
        }
    }
    let mut out = String::new();
    let mut copied = 0;
    for (name, value) in &customs {
        if !deferred.contains(&&css[name.clone()]) {
            continue;
        }
        let raw = css[value.clone()].trim();
        let (raw, important) = match raw.to_ascii_lowercase().rfind("!important") {
            Some(at) if raw[at..].len() == "!important".len() => {
                (raw[..at].trim_end(), " !important")
            }
            _ => (raw, ""),
        };
        let resolved = lengths(raw).unwrap_or_else(|| raw.to_string());
        out.push_str(&css[copied..value.start]);
        let escaped = resolved
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace(['\n', '\r'], " ");
        write!(
            out,
            " {resolved}{important}; --{TWIN}{}: \"{escaped}\"{important}",
            &css[name.start + 2..name.end]
        )
        .unwrap();
        copied = value.end;
    }
    out.push_str(&css[copied..]);
    match lengths(&out) {
        Some(done) => Some(done),
        None if copied > 0 => Some(out),
        None => None,
    }
}

fn references(value: &str, name: &str) -> bool {
    value.match_indices(name).any(|(at, _)| {
        value[..at].trim_end().ends_with("var(")
            && !value[at + name.len()..]
                .bytes()
                .next()
                .is_some_and(ident_char)
    })
}

/// `(name, value)` of every custom property declaration.
fn custom_declarations(css: &str) -> Vec<(Range<usize>, Range<usize>)> {
    let b = css.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let next = skip(b, i);
        if next != i {
            i = next;
            continue;
        }
        if !ident_char(b[i]) {
            i += 1;
            continue;
        }
        let word = i;
        while i < b.len() && ident_char(b[i]) {
            i += 1;
        }
        if css[word..].starts_with("--") && css[i..].trim_start().starts_with(':') {
            let colon = i + css[i..].find(':').unwrap();
            let end = declaration_end(b, colon + 1);
            out.push((word..i, colon + 1..end));
            i = end;
        }
    }
    out
}

/// Container-relative lengths outside custom property values, as `calc()`.
fn lengths(css: &str) -> Option<String> {
    let lower = css.to_ascii_lowercase();
    if !lower.contains("cq") {
        return None;
    }
    let b = css.as_bytes();
    let mut out = String::new();
    let (mut copied, mut i) = (0, 0);
    while i < b.len() {
        let next = skip(b, i);
        if next != i {
            i = next;
            continue;
        }
        if lower[i..].starts_with("url(") {
            i = css[i..].find(')').map_or(b.len(), |e| i + e + 1);
            continue;
        }
        let signed = matches!(b[i], b'+' | b'-') && i + 1 < b.len();
        let digit = |j: usize| j < b.len() && b[j].is_ascii_digit();
        let starts_number = digit(i)
            || (b[i] == b'.' && digit(i + 1))
            || (signed && (digit(i + 1) || (b[i + 1] == b'.' && digit(i + 2))));
        if !starts_number {
            if ident_char(b[i]) || b[i] == b'#' {
                let word = i;
                i += 1;
                while i < b.len() && ident_char(b[i]) {
                    i += 1;
                }
                if css[word..].starts_with("--") && css[i..].trim_start().starts_with(':') {
                    i = declaration_end(b, i);
                }
            } else {
                i += 1;
            }
            continue;
        }
        let start = i;
        i += usize::from(signed);
        while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
            i += 1;
        }
        let unit_start = i;
        while i < b.len() && b[i].is_ascii_alphabetic() {
            i += 1;
        }
        if i < b.len() && (ident_char(b[i]) || b[i] == b'%') {
            while i < b.len() && ident_char(b[i]) {
                i += 1;
            }
            continue;
        }
        if let Some(value) = unit_value(&lower[unit_start..i]) {
            out.push_str(&css[copied..start]);
            write!(out, "calc({} * {value})", &css[start..unit_start]).unwrap();
            copied = i;
        }
    }
    if copied == 0 {
        return None;
    }
    out.push_str(&css[copied..]);
    Some(out)
}

enum Item {
    Plain(Range<usize>),
    Block {
        prelude: Range<usize>,
        body: Range<usize>,
        end: usize,
    },
}

/// Skips a comment or a string starting at `i`, else returns `i`.
fn skip(b: &[u8], i: usize) -> usize {
    match b[i] {
        b'/' if b.get(i + 1) == Some(&b'*') => {
            let mut j = i + 2;
            while j + 1 < b.len() && !(b[j] == b'*' && b[j + 1] == b'/') {
                j += 1;
            }
            (j + 2).min(b.len())
        }
        q @ (b'"' | b'\'') => {
            let mut j = i + 1;
            while j < b.len() && b[j] != q {
                j += if b[j] == b'\\' { 2 } else { 1 };
            }
            (j + 1).min(b.len())
        }
        _ => i,
    }
}

fn items(css: &str) -> Vec<Item> {
    let b = css.as_bytes();
    let mut out = Vec::new();
    let (mut start, mut i, mut depth) = (0, 0, 0usize);
    while i < b.len() {
        let next = skip(b, i);
        if next != i {
            i = next;
            continue;
        }
        match b[i] {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth = depth.saturating_sub(1),
            b';' | b'}' if depth == 0 => {
                out.push(Item::Plain(start..i + 1));
                start = i + 1;
            }
            b'{' if depth == 0 => {
                let close = closing(b, i);
                out.push(Item::Block {
                    prelude: start..i,
                    body: i + 1..close,
                    end: (close + 1).min(b.len()),
                });
                start = (close + 1).min(b.len());
                i = start;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    if start < b.len() {
        out.push(Item::Plain(start..b.len()));
    }
    out
}

fn closing(b: &[u8], open: usize) -> usize {
    let (mut i, mut depth) = (open, 0usize);
    while i < b.len() {
        let next = skip(b, i);
        if next != i {
            i = next;
            continue;
        }
        match b[i] {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
            _ => {}
        }
        i += 1;
    }
    b.len()
}

fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(i) = rest.find("/*") {
        out.push_str(&rest[..i]);
        rest = rest[i + 2..]
            .split_once("*/")
            .map_or("", |(_, after)| after);
    }
    out.push_str(rest);
    out
}

/// `wrap`: declarations sit directly in a nested `@container`, so they go in
/// `&GUARD { }`.
fn block(css: &str, guards: &[String], nested: bool, wrap: bool, out: &mut String) {
    let mut pending = String::new();
    let flush = |pending: &mut String, out: &mut String| {
        if pending.trim().is_empty() {
            out.push_str(pending);
        } else {
            write!(out, "&{} {{{pending}}}", guard(guards, false)).unwrap();
        }
        pending.clear();
    };
    for item in items(css) {
        match item {
            Item::Plain(r) => {
                let text = if nested {
                    expand_shorthand(&css[r])
                } else {
                    Cow::Borrowed(&css[r])
                };
                let text = text.as_ref();
                if wrap && !strip_comments(text).trim_start().starts_with('@') {
                    pending.push_str(text);
                } else {
                    flush(&mut pending, out);
                    out.push_str(text);
                }
            }
            Item::Block { prelude, body, end } => {
                flush(&mut pending, out);
                let raw = &css[prelude.clone()];
                let head = strip_comments(raw);
                let head = head.trim();
                if let Some(rest) = head.strip_prefix('@') {
                    let name: String = rest
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
                        .collect();
                    match name.to_ascii_lowercase().as_str() {
                        "container" => {
                            let prelude = collapse(&rest[name.len()..]);
                            let token = hash(&prelude);
                            write!(out, "{MARK}{token} {prelude}*/").unwrap();
                            let mut inner = guards.to_vec();
                            inner.push(token);
                            block(&css[body], &inner, nested, nested, out);
                        }
                        "media" | "supports" | "layer" | "scope" | "starting-style"
                        | "document" | "-moz-document" => {
                            out.push_str(raw);
                            out.push('{');
                            block(&css[body], guards, nested, wrap, out);
                            out.push('}');
                        }
                        _ => out.push_str(&css[prelude.start..end]),
                    }
                } else if !guards.is_empty() {
                    out.push_str(&guarded(head, guards));
                    out.push_str(" {");
                    block(&css[body], guards, true, false, out);
                    out.push('}');
                } else if needs_rewrite(&css[body.clone()]) {
                    out.push_str(raw);
                    out.push('{');
                    block(&css[body], guards, true, false, out);
                    out.push('}');
                } else {
                    out.push_str(&css[prelude.start..end]);
                }
            }
        }
    }
    flush(&mut pending, out);
}

fn needs_rewrite(css: &str) -> bool {
    let lower = css.to_ascii_lowercase();
    lower.match_indices("container").any(|(i, _)| {
        let before = lower[..i].chars().next_back();
        let after = lower[i + 9..].trim_start();
        before == Some('@')
            || (after.starts_with(':')
                && !before.is_some_and(|c| c.is_alphanumeric() || "-_.#:".contains(c)))
    })
}

/// `container: NAME [/ TYPE]` as `container-name` and `container-type`.
fn expand_shorthand(declaration: &str) -> Cow<'_, str> {
    let Some((property, value)) = declaration.split_once(':') else {
        return Cow::Borrowed(declaration);
    };
    if !strip_comments(property)
        .trim()
        .eq_ignore_ascii_case("container")
    {
        return Cow::Borrowed(declaration);
    }
    let lead = &property[..property.len() - property.trim_start().len()];
    let (value, end) = match value.trim_end().strip_suffix(';') {
        Some(v) => (v, ";"),
        None => (value, ""),
    };
    let lower = value.to_ascii_lowercase();
    let (value, important) = match lower.find("!important") {
        Some(i) => (&value[..i], " !important"),
        None => (value, ""),
    };
    let (names, kind) = value.split_once('/').unwrap_or((value, "normal"));
    Cow::Owned(format!(
        "{lead}container-name: {}{important}; container-type: {}{important}{end}",
        names.trim(),
        kind.trim()
    ))
}

fn collapse(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn hash(s: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{:012x}", h & 0xffff_ffff_ffff)
}

fn guard(guards: &[String], pseudo: bool) -> String {
    let kind = if pseudo { 'p' } else { 'c' };
    guards
        .iter()
        .map(|t| format!(":where([{ATTR}~=\"{kind}{t}\"])"))
        .collect()
}

fn guarded(list: &str, guards: &[String]) -> String {
    split_top_level(list, b',')
        .into_iter()
        .map(|s| {
            let s = s.trim();
            let at = pseudo_element_at(s).unwrap_or(s.len());
            let (head, tail) = s.split_at(at);
            let head = head.trim_end();
            let head = if head.is_empty() || head.ends_with(['>', '+', '~']) {
                format!("{head}*")
            } else {
                head.to_string()
            };
            format!("{head}{}{tail}", guard(guards, !tail.is_empty()))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn split_top_level(s: &str, at: u8) -> Vec<&str> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let (mut start, mut i, mut depth) = (0, 0, 0usize);
    while i < b.len() {
        let next = skip(b, i);
        if next != i {
            i = next;
            continue;
        }
        match b[i] {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth = depth.saturating_sub(1),
            c if c == at && depth == 0 => {
                out.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    out.push(&s[start..]);
    out
}

fn pseudo_element_at(s: &str) -> Option<usize> {
    const LEGACY: [&str; 4] = ["before", "after", "first-line", "first-letter"];
    let b = s.as_bytes();
    let (mut i, mut depth) = (0, 0usize);
    while i < b.len() {
        let next = skip(b, i);
        if next != i {
            i = next;
            continue;
        }
        match b[i] {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth = depth.saturating_sub(1),
            b':' if depth == 0 => {
                if b.get(i + 1) == Some(&b':') {
                    return Some(i);
                }
                let rest = s[i + 1..].to_ascii_lowercase();
                let legacy = LEGACY.iter().any(|p| {
                    rest.starts_with(p)
                        && !rest[p.len()..]
                            .chars()
                            .next()
                            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                });
                if legacy {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Op {
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
}

impl Op {
    fn flip(self) -> Op {
        match self {
            Op::Lt => Op::Gt,
            Op::Le => Op::Ge,
            Op::Gt => Op::Lt,
            Op::Ge => Op::Le,
            Op::Eq => Op::Eq,
        }
    }

    fn test(self, a: f32, b: f32) -> bool {
        match self {
            Op::Lt => a < b,
            Op::Le => a <= b,
            Op::Gt => a > b,
            Op::Ge => a >= b,
            Op::Eq => a == b,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Feature {
    Width,
    Height,
    InlineSize,
    BlockSize,
    AspectRatio,
    Orientation,
}

#[derive(Debug, Clone, PartialEq)]
enum Value {
    Length(f32, Unit),
    Ratio(f32),
    Portrait,
    Landscape,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Unit {
    Px,
    Em,
    Rem,
    Vw,
    Vh,
    Vmin,
    Vmax,
}

#[derive(Debug, Clone, PartialEq)]
enum Cond {
    Not(Box<Cond>),
    And(Vec<Cond>),
    Or(Vec<Cond>),
    Test(Feature, Vec<(Op, Value)>),
}

type Parsed<T> = Result<T, &'static str>;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Axes {
    width: bool,
    height: bool,
    inline: bool,
    block: bool,
}

/// One `@container` prelude, the same wherever it appears.
#[derive(Debug, Clone)]
pub(crate) struct Query {
    token: String,
    prelude: String,
    name: Option<String>,
    condition: Option<Cond>,
    axes: Axes,
    unsupported: Option<&'static str>,
    pseudo: bool,
}

fn parse_query(token: &str, prelude: &str) -> Query {
    let mut query = Query {
        token: token.to_string(),
        prelude: prelude.to_string(),
        name: None,
        condition: None,
        axes: Axes::default(),
        unsupported: None,
        pseudo: false,
    };
    let mut rest = prelude.trim();
    let ident: String = rest
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    let after = &rest[ident.len()..];
    let keyword = matches!(
        ident.to_ascii_lowercase().as_str(),
        "not" | "and" | "or" | "none"
    );
    if !ident.is_empty() && !keyword && !after.starts_with('(') {
        query.name = Some(ident.clone());
        rest = after.trim();
    }
    if split_top_level(rest, b',').len() > 1 {
        query.unsupported = Some("container-list");
        return query;
    }
    if rest.is_empty() {
        return query;
    }
    let mut parser = Parser { s: rest, i: 0 };
    match parser.condition().and_then(|c| {
        parser.ws();
        if parser.i < parser.s.len() {
            Err("unsupported-condition")
        } else {
            Ok(c)
        }
    }) {
        Ok(c) => {
            axes_of(&c, &mut query.axes);
            query.condition = Some(c);
        }
        Err(reason) => query.unsupported = Some(reason),
    }
    query
}

fn axes_of(c: &Cond, axes: &mut Axes) {
    match c {
        Cond::Not(c) => axes_of(c, axes),
        Cond::And(cs) | Cond::Or(cs) => cs.iter().for_each(|c| axes_of(c, axes)),
        Cond::Test(f, _) => match f {
            Feature::Width => axes.width = true,
            Feature::Height => axes.height = true,
            Feature::InlineSize => axes.inline = true,
            Feature::BlockSize => axes.block = true,
            Feature::AspectRatio | Feature::Orientation => {
                axes.width = true;
                axes.height = true;
            }
        },
    }
}

struct Parser<'a> {
    s: &'a str,
    i: usize,
}

impl Parser<'_> {
    fn ws(&mut self) {
        while self.s[self.i..].starts_with(char::is_whitespace) {
            self.i += self.s[self.i..].chars().next().map_or(1, char::len_utf8);
        }
    }

    fn keyword(&mut self, word: &str) -> bool {
        self.ws();
        let rest = &self.s[self.i..];
        let matches = rest.len() >= word.len()
            && rest[..word.len()].eq_ignore_ascii_case(word)
            && rest[word.len()..].starts_with(|c: char| c.is_whitespace() || c == '(');
        if matches {
            self.i += word.len();
        }
        matches
    }

    fn condition(&mut self) -> Parsed<Cond> {
        if self.keyword("not") {
            return Ok(Cond::Not(Box::new(self.in_parens()?)));
        }
        let first = self.in_parens()?;
        let joiner = if self.keyword("and") {
            "and"
        } else if self.keyword("or") {
            "or"
        } else {
            return Ok(first);
        };
        let mut all = vec![first, self.in_parens()?];
        while self.keyword(joiner) {
            all.push(self.in_parens()?);
        }
        if self.keyword(if joiner == "and" { "or" } else { "and" }) {
            return Err("unsupported-condition");
        }
        Ok(if joiner == "and" {
            Cond::And(all)
        } else {
            Cond::Or(all)
        })
    }

    fn in_parens(&mut self) -> Parsed<Cond> {
        self.ws();
        let rest = &self.s[self.i..];
        if !rest.starts_with('(') {
            let name: String = rest
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '-')
                .collect::<String>()
                .to_ascii_lowercase();
            return Err(match name.as_str() {
                "style" => "style-query",
                "scroll-state" => "scroll-state-query",
                _ => "unsupported-condition",
            });
        }
        let close = closing_paren(rest).ok_or("unsupported-condition")?;
        let inner = rest[1..close].trim();
        self.i += close + 1;
        let lower = inner.to_ascii_lowercase();
        if inner.starts_with('(')
            || (lower.starts_with("not")
                && lower[3..].starts_with(|c: char| c.is_whitespace() || c == '('))
        {
            let mut inner_parser = Parser { s: inner, i: 0 };
            let c = inner_parser.condition()?;
            inner_parser.ws();
            if inner_parser.i < inner.len() {
                return Err("unsupported-condition");
            }
            return Ok(c);
        }
        test(inner)
    }
}

fn closing_paren(s: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

fn feature(name: &str) -> Parsed<Feature> {
    Ok(match name.trim().to_ascii_lowercase().as_str() {
        "width" => Feature::Width,
        "height" => Feature::Height,
        "inline-size" => Feature::InlineSize,
        "block-size" => Feature::BlockSize,
        "aspect-ratio" => Feature::AspectRatio,
        "orientation" => Feature::Orientation,
        _ => return Err("unsupported-feature"),
    })
}

fn value(f: Feature, s: &str) -> Parsed<Value> {
    let s = s.trim().to_ascii_lowercase();
    match f {
        Feature::Orientation => match s.as_str() {
            "portrait" => Ok(Value::Portrait),
            "landscape" => Ok(Value::Landscape),
            _ => Err("unsupported-condition"),
        },
        Feature::AspectRatio => {
            let number = |v: &str| v.trim().parse::<f32>().map_err(|_| "unsupported-condition");
            match s.split_once('/') {
                Some((a, b)) => Ok(Value::Ratio(number(a)? / number(b)?)),
                None => Ok(Value::Ratio(number(&s)?)),
            }
        }
        _ => {
            let split = s
                .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+'))
                .unwrap_or(s.len());
            let number: f32 = s[..split].parse().map_err(|_| "unsupported-condition")?;
            let (scale, unit) = match &s[split..] {
                "" if number == 0.0 => (1.0, Unit::Px),
                "px" => (1.0, Unit::Px),
                "em" => (1.0, Unit::Em),
                "rem" => (1.0, Unit::Rem),
                "vw" | "svw" | "lvw" | "dvw" | "vi" | "svi" | "lvi" | "dvi" => (1.0, Unit::Vw),
                "vh" | "svh" | "lvh" | "dvh" | "vb" | "svb" | "lvb" | "dvb" => (1.0, Unit::Vh),
                "vmin" | "svmin" | "lvmin" | "dvmin" => (1.0, Unit::Vmin),
                "vmax" | "svmax" | "lvmax" | "dvmax" => (1.0, Unit::Vmax),
                "cm" => (96.0 / 2.54, Unit::Px),
                "mm" => (96.0 / 25.4, Unit::Px),
                "q" => (96.0 / 101.6, Unit::Px),
                "in" => (96.0, Unit::Px),
                "pt" => (96.0 / 72.0, Unit::Px),
                "pc" => (16.0, Unit::Px),
                _ => return Err("unsupported-unit"),
            };
            Ok(Value::Length(number * scale, unit))
        }
    }
}

fn test(inner: &str) -> Parsed<Cond> {
    if let Some((name, v)) = inner.split_once(':') {
        let name = name.trim().to_ascii_lowercase();
        let (op, name) = if let Some(n) = name.strip_prefix("min-") {
            (Op::Ge, n)
        } else if let Some(n) = name.strip_prefix("max-") {
            (Op::Le, n)
        } else {
            (Op::Eq, name.as_str())
        };
        let f = feature(name)?;
        if op != Op::Eq && f == Feature::Orientation {
            return Err("unsupported-condition");
        }
        return Ok(Cond::Test(f, vec![(op, value(f, v)?)]));
    }
    let mut parts: Vec<&str> = Vec::new();
    let mut ops: Vec<Op> = Vec::new();
    let mut start = 0;
    let b = inner.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let (op, len) = match (b[i], b.get(i + 1)) {
            (b'<', Some(b'=')) => (Op::Le, 2),
            (b'>', Some(b'=')) => (Op::Ge, 2),
            (b'<', _) => (Op::Lt, 1),
            (b'>', _) => (Op::Gt, 1),
            (b'=', _) => (Op::Eq, 1),
            _ => {
                i += 1;
                continue;
            }
        };
        parts.push(&inner[start..i]);
        ops.push(op);
        i += len;
        start = i;
    }
    parts.push(&inner[start..]);
    match (parts.as_slice(), ops.as_slice()) {
        ([name], []) => Ok(Cond::Test(feature(name)?, Vec::new())),
        ([a, b], [op]) => match feature(a) {
            Ok(f) => Ok(Cond::Test(f, vec![(*op, value(f, b)?)])),
            Err(_) => {
                let f = feature(b)?;
                Ok(Cond::Test(f, vec![(op.flip(), value(f, a)?)]))
            }
        },
        ([a, name, c], [op1, op2]) => {
            let f = feature(name)?;
            let same_way = matches!(op1, Op::Lt | Op::Le) == matches!(op2, Op::Lt | Op::Le);
            if *op1 == Op::Eq || *op2 == Op::Eq || !same_way {
                return Err("unsupported-condition");
            }
            Ok(Cond::Test(
                f,
                vec![(op1.flip(), value(f, a)?), (*op2, value(f, c)?)],
            ))
        }
        _ => Err("unsupported-condition"),
    }
}

/// A query container: its content box, `None` on an axis it does not contain.
struct Container {
    node: NodeId,
    kind: ContainerType,
    names: Vec<String>,
    horizontal: bool,
    font: f32,
    width: Option<f32>,
    height: Option<f32>,
}

struct Env {
    root_font: f32,
    vw: f32,
    vh: f32,
}

impl Container {
    fn of(page: &Page, node: NodeId, styles: &ComputedValues) -> Option<Container> {
        let b = styles.get_box();
        let kind = *b.get_container_type();
        let names: Vec<String> = b
            .get_container_name()
            .0
            .iter()
            .map(|n| n.0.to_string())
            .collect();
        if kind == ContainerType::NORMAL && names.is_empty() {
            return None;
        }
        let display = b.slow_clone_display();
        let sized = kind.intersects(ContainerType::SIZE | ContainerType::INLINE_SIZE)
            && !display.is_none()
            && !display.is_contents()
            && !(display.outside() == DisplayOutside::Inline
                && display.inside() == DisplayInside::Flow);
        let (mut width, mut height) = (None, None);
        if sized && let Some(n) = page.doc.get_node(node) {
            let l = n.final_layout();
            let w = l.size.width
                - l.border.left
                - l.border.right
                - l.padding.left
                - l.padding.right
                - l.scrollbar_size.width;
            let h = l.size.height
                - l.border.top
                - l.border.bottom
                - l.padding.top
                - l.padding.bottom
                - l.scrollbar_size.height;
            let snap = |v: f32| (v.max(0.0) * 64.0).round() / 64.0;
            let horizontal = styles.writing_mode.is_horizontal();
            if kind.intersects(ContainerType::SIZE) {
                width = Some(snap(w));
                height = Some(snap(h));
            } else if horizontal {
                width = Some(snap(w));
            } else {
                height = Some(snap(h));
            }
        }
        Some(Container {
            node,
            kind,
            names,
            horizontal: styles.writing_mode.is_horizontal(),
            font: styles.slow_clone_font_size().computed_size().px(),
            width,
            height,
        })
    }

    fn valid_for(&self, q: &Query) -> bool {
        if let Some(name) = &q.name
            && !self.names.contains(name)
        {
            return false;
        }
        let size = self.kind.intersects(ContainerType::SIZE);
        let inline = size || self.kind.intersects(ContainerType::INLINE_SIZE);
        let (width, height) = if self.horizontal {
            (inline, size)
        } else {
            (size, inline)
        };
        (!q.axes.width || width)
            && (!q.axes.height || height)
            && (!q.axes.inline || inline)
            && (!q.axes.block || size)
    }

    fn eval(&self, c: &Cond, env: &Env) -> Option<bool> {
        match c {
            Cond::Not(c) => self.eval(c, env).map(|v| !v),
            Cond::And(cs) => {
                let all: Vec<Option<bool>> = cs.iter().map(|c| self.eval(c, env)).collect();
                if all.contains(&Some(false)) {
                    Some(false)
                } else if all.contains(&None) {
                    None
                } else {
                    Some(true)
                }
            }
            Cond::Or(cs) => {
                let all: Vec<Option<bool>> = cs.iter().map(|c| self.eval(c, env)).collect();
                if all.contains(&Some(true)) {
                    Some(true)
                } else if all.contains(&None) {
                    None
                } else {
                    Some(false)
                }
            }
            Cond::Test(f, tests) => {
                let (inline, block) = if self.horizontal {
                    (self.width, self.height)
                } else {
                    (self.height, self.width)
                };
                let actual = match f {
                    Feature::Width => self.width?,
                    Feature::Height => self.height?,
                    Feature::InlineSize => inline?,
                    Feature::BlockSize => block?,
                    Feature::AspectRatio => self.width? / self.height?,
                    Feature::Orientation => {
                        let portrait = self.height? >= self.width?;
                        return Some(
                            tests
                                .iter()
                                .all(|(_, v)| (*v == Value::Portrait) == portrait),
                        );
                    }
                };
                if tests.is_empty() {
                    return Some(actual != 0.0);
                }
                Some(tests.iter().all(|(op, v)| {
                    let expected = match v {
                        Value::Length(n, unit) => {
                            n * match unit {
                                Unit::Px => 1.0,
                                Unit::Em => self.font,
                                Unit::Rem => env.root_font,
                                Unit::Vw => env.vw / 100.0,
                                Unit::Vh => env.vh / 100.0,
                                Unit::Vmin => env.vw.min(env.vh) / 100.0,
                                Unit::Vmax => env.vw.max(env.vh) / 100.0,
                            }
                        }
                        Value::Ratio(r) => *r,
                        Value::Portrait | Value::Landscape => return false,
                    };
                    op.test(actual, expected)
                }))
            }
        }
    }
}

/// An element whose styles depend on a container query cssdiff could not
/// evaluate or settle.
#[derive(Debug, Clone)]
pub(crate) struct Issue {
    pub node: NodeId,
    pub reason: &'static str,
    pub subject: String,
}

#[derive(Default)]
pub(crate) struct Setup {
    queries: Vec<Query>,
    pins: BTreeMap<NodeId, Pin>,
    pin_sheet: Option<UserAgentStylesheet>,
    units: bool,
    unit_css: String,
    unit_sheet: Option<UserAgentStylesheet>,
    unsupported: Vec<Issue>,
    pub issues: Vec<Issue>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Pin {
    width: f32,
    height: Option<f32>,
    flex_none: bool,
}

fn qual(name: &str) -> QualName {
    QualName::new(None, Namespace::from(""), LocalName::from(name))
}

/// The page's queries, or `None` when its CSS neither declares a container
/// nor queries one.
pub(crate) fn setup(page: &mut Page) -> Option<Setup> {
    let sources = page.css_sources();
    let any = sources.iter().any(|(css, _)| {
        let lower = css.to_ascii_lowercase();
        lower.contains("container")
            && (lower.contains("container-") || lower.contains("container:"))
            || css.contains(MARK)
    });
    if !any {
        return None;
    }
    let mut preludes: BTreeMap<String, String> = BTreeMap::new();
    for (css, _) in &sources {
        for (at, _) in css.match_indices(MARK) {
            let rest = &css[at + MARK.len()..];
            let Some(end) = rest.find("*/") else { continue };
            if let Some((token, prelude)) = rest[..end].split_once(' ') {
                preludes.insert(token.to_string(), prelude.to_string());
            }
        }
    }
    let mut queries: Vec<Query> = preludes
        .iter()
        .map(|(token, prelude)| parse_query(token, prelude))
        .collect();
    for q in &mut queries {
        let needle = format!("~=\"p{}\"", q.token);
        q.pseudo = sources.iter().any(|(css, _)| css.contains(&needle));
    }
    let mut unsupported = Vec::new();
    for q in queries.iter().filter(|q| q.unsupported.is_some()) {
        let reason = q.unsupported.unwrap_or("unsupported-condition");
        let nodes = affected(page, &sources, q);
        page.warnings.push(format!(
            "@container {}: {reason}, its rules were not applied ({} element(s) unverified)",
            q.prelude,
            nodes.len()
        ));
        unsupported.extend(nodes.into_iter().map(|node| Issue {
            node,
            reason,
            subject: format!("@container {}", q.prelude),
        }));
    }
    page.add_ua_sheet(SHEET);
    let units = sources.iter().any(|(css, _)| css.contains(VAR));
    if units {
        page.add_ua_sheet(UNIT_SHEET);
    }
    Some(Setup {
        queries,
        units,
        unsupported,
        ..Setup::default()
    })
}

/// The elements a query's rules select, found from the rewritten selectors.
fn affected(page: &Page, sources: &[(String, Option<NodeId>)], q: &Query) -> BTreeSet<NodeId> {
    let marker = format!(":where([{ATTR}~=\"");
    let mut out = BTreeSet::new();
    for (css, _) in sources {
        if !css.contains(&q.token) {
            continue;
        }
        for (selector, _) in crate::layout::style_rules(css) {
            for part in split_top_level(&selector, b',') {
                if !part.contains(&q.token) {
                    continue;
                }
                let head = part[..part.find(&marker).unwrap_or(part.len())].trim();
                if head.contains('&') {
                    continue;
                }
                if let Ok(nodes) = page.doc.query_selector_all(head) {
                    out.extend(nodes);
                }
            }
        }
    }
    out
}

/// Lays the page out again until every container query and pinned container
/// size agrees with the layout.
pub(crate) fn settle(page: &mut Page) {
    let Some(mut setup) = page.containers.take() else {
        return;
    };
    let mut settled: BTreeSet<NodeId> = BTreeSet::new();
    let mut issues: BTreeMap<NodeId, Issue> = BTreeMap::new();
    let mut last_changed: Vec<NodeId> = Vec::new();
    let mut stable = false;
    for _ in 0..MAX_PASSES {
        let boxes = boxes(page);
        if mark_boxes(page, &boxes) {
            page.relayout();
            continue;
        }
        let probe: Vec<&Boxed> = boxes
            .iter()
            .filter(|b| b.content_sized && !settled.contains(&b.node))
            .filter(|b| b.sized_ancestors.iter().all(|a| settled.contains(a)))
            .collect();
        if !probe.is_empty() {
            let mut measured = Vec::new();
            for b in &probe {
                settled.insert(b.node);
                if b.text_children {
                    issues.entry(b.node).or_insert(Issue {
                        node: b.node,
                        reason: "size-containment",
                        subject: "container sized by its content holds bare text".into(),
                    });
                } else {
                    measured.push(*b);
                }
            }
            if !measured.is_empty() {
                let before: Vec<(f32, f32)> =
                    measured.iter().map(|b| border_box(page, b.node)).collect();
                set_attr(page, measured.iter().map(|b| (b.node, Some("on"))), PROBE);
                page.relayout();
                let empty: Vec<(f32, f32)> =
                    measured.iter().map(|b| border_box(page, b.node)).collect();
                set_attr(page, measured.iter().map(|b| (b.node, None)), PROBE);
                for ((b, before), empty) in measured.iter().zip(before).zip(empty) {
                    let pin = Pin {
                        width: empty.0,
                        height: b.size.then_some(empty.1),
                        flex_none: b.flex_none,
                    };
                    let differs = (before.0 - empty.0).abs() > 0.5
                        || (b.size && (before.1 - empty.1).abs() > 0.5);
                    if setup.pins.contains_key(&b.node) || differs {
                        setup.pins.insert(b.node, pin);
                    }
                }
                apply_pins(page, &mut setup);
                page.relayout();
            }
            continue;
        }
        let wanted = tokens(page, &setup.queries);
        let changed = apply_tokens(page, &wanted);
        if changed.is_empty() {
            if setup.units && apply_units(page, &mut setup) {
                settled.clear();
                page.relayout();
                continue;
            }
            stable = true;
            break;
        }
        last_changed = changed;
        settled.clear();
        page.relayout();
    }
    if !stable {
        for node in last_changed {
            issues.entry(node).or_insert(Issue {
                node,
                reason: "unstable",
                subject: "container queries did not settle".into(),
            });
        }
    }
    setup.issues = setup.unsupported.clone();
    setup.issues.extend(issues.into_values());
    page.containers = Some(setup);
}

fn border_box(page: &Page, node: NodeId) -> (f32, f32) {
    page.doc.get_node(node).map_or((0.0, 0.0), |n| {
        let l = n.final_layout();
        (l.size.width, l.size.height)
    })
}

struct Boxed {
    node: NodeId,
    size: bool,
    content_sized: bool,
    flex_none: bool,
    text_children: bool,
    sized_ancestors: Vec<NodeId>,
}

/// Every size container, in document order, with whether its size would come
/// from its content.
fn boxes(page: &Page) -> Vec<Boxed> {
    let mut out = Vec::new();
    let Some(root) = page.doc.try_root_element().map(|n| n.id) else {
        return out;
    };
    let mut stack: Vec<(NodeId, Vec<NodeId>)> = vec![(root, Vec::new())];
    while let Some((id, ancestors)) = stack.pop() {
        let Some(node) = page.doc.get_node(id) else {
            continue;
        };
        let mut inner = ancestors.clone();
        if let Some(styles) = node.primary_styles() {
            let b = styles.get_box();
            let kind = *b.get_container_type();
            let display = b.slow_clone_display();
            if kind.intersects(ContainerType::SIZE | ContainerType::INLINE_SIZE)
                && !display.is_none()
                && !display.is_contents()
            {
                let size = kind.intersects(ContainerType::SIZE);
                let parent = node
                    .parent
                    .and_then(|p| page.doc.get_node(p))
                    .and_then(|p| p.primary_styles());
                let parent_display = parent.as_ref().map(|p| p.get_box().slow_clone_display());
                let in_flex_or_grid = parent_display.is_some_and(|d| {
                    !matches!(d.inside(), DisplayInside::Flow | DisplayInside::FlowRoot)
                });
                let width = styles.get_position().width.clone();
                let intrinsic_width = format!("{width:?}")
                    .to_ascii_lowercase()
                    .contains("content");
                let content_sized = size
                    || in_flex_or_grid
                    || intrinsic_width
                    || display.outside() == DisplayOutside::Inline
                    || b.slow_clone_float() != Float::None
                    || b.slow_clone_position().is_absolutely_positioned();
                let row = parent.as_ref().is_some_and(|p| {
                    let column = format!("{:?}", p.get_position().flex_direction)
                        .to_ascii_lowercase()
                        .contains("column");
                    column == !styles.writing_mode.is_horizontal()
                });
                let flex = parent_display.is_some_and(|d| d.inside() == DisplayInside::Flex);
                let text_children = node.children.iter().any(|&c| {
                    page.doc
                        .get_node(c)
                        .is_some_and(|c| c.is_text_node() && !c.text_content().trim().is_empty())
                });
                out.push(Boxed {
                    node: id,
                    size,
                    content_sized,
                    flex_none: flex && (row || size),
                    text_children,
                    sized_ancestors: ancestors.clone(),
                });
                if content_sized {
                    inner.push(id);
                }
            }
        }
        for &child in node.children.iter().rev() {
            if page.doc.get_node(child).is_some_and(|c| c.is_element()) {
                stack.push((child, inner.clone()));
            }
        }
    }
    out
}

fn attr_of(page: &Page, node: NodeId, name: &str) -> Option<String> {
    page.doc
        .get_node(node)?
        .element_data()?
        .attrs()
        .iter()
        .find(|a| &*a.name.local == name)
        .map(|a| a.value.to_string())
}

fn set_attr<'a>(
    page: &mut Page,
    values: impl IntoIterator<Item = (NodeId, Option<&'a str>)>,
    name: &str,
) {
    let qual = qual(name);
    let mut mutator = page.doc.mutate();
    for (node, value) in values {
        match value {
            Some(v) => mutator.set_attribute(node, qual.clone(), v),
            None => mutator.clear_attribute(node, qual.clone()),
        }
    }
}

fn mark_boxes(page: &mut Page, boxes: &[Boxed]) -> bool {
    let wanted: HashMap<NodeId, &str> = boxes
        .iter()
        .map(|b| (b.node, if b.size { "size" } else { "inline" }))
        .collect();
    let mut changes: Vec<(NodeId, Option<&str>)> = Vec::new();
    for id in elements(page) {
        let have = attr_of(page, id, BOX);
        let want = wanted.get(&id).copied();
        if have.as_deref() != want {
            changes.push((id, want));
        }
    }
    let changed = !changes.is_empty();
    set_attr(page, changes, BOX);
    changed
}

fn elements(page: &Page) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut stack = vec![page.doc.root_node().id];
    while let Some(id) = stack.pop() {
        let Some(node) = page.doc.get_node(id) else {
            continue;
        };
        if node.is_element() {
            out.push(id);
        }
        stack.extend(node.children.iter().rev().copied());
    }
    out
}

fn apply_pins(page: &mut Page, setup: &mut Setup) {
    let mut css = String::new();
    for (node, pin) in &setup.pins {
        let id = node.as_u64();
        write!(
            css,
            "[{PIN}=\"{id}\"]:not([{PROBE}]) {{ box-sizing: border-box !important; width: {}px !important; min-width: 0px !important; max-width: none !important;",
            pin.width
        )
        .unwrap();
        if let Some(h) = pin.height {
            write!(
                css,
                " height: {h}px !important; min-height: 0px !important; max-height: none !important;"
            )
            .unwrap();
        }
        if pin.flex_none {
            css.push_str(
                " flex-grow: 0 !important; flex-shrink: 0 !important; flex-basis: auto !important;",
            );
        }
        css.push_str(" }\n");
    }
    if let Some(old) = setup.pin_sheet.take() {
        page.remove_ua_sheet(&old);
    }
    if !css.is_empty() {
        setup.pin_sheet = Some(page.add_ua_sheet(&css));
    }
    let ids: Vec<(NodeId, String)> = setup
        .pins
        .keys()
        .filter(|n| attr_of(page, **n, PIN).is_none())
        .map(|n| (*n, n.as_u64().to_string()))
        .collect();
    set_attr(page, ids.iter().map(|(n, v)| (*n, Some(v.as_str()))), PIN);
}

/// Gives the children of each size container the container unit variables
/// of its content box and the custom properties holding container units,
/// and marks vertical elements; returns whether any of it changed.
fn apply_units(page: &mut Page, setup: &mut Setup) -> bool {
    let mut css = String::new();
    let mut ids = Vec::new();
    let mut vertical = Vec::new();
    for id in elements(page) {
        let Some(styles) = page.doc.get_node(id).and_then(|n| n.primary_styles()) else {
            continue;
        };
        let is_vertical = !styles.writing_mode.is_horizontal();
        if is_vertical != attr_of(page, id, VERTICAL).is_some() {
            vertical.push((id, is_vertical.then_some("on")));
        }
        let Some(c) = Container::of(page, id, &styles) else {
            continue;
        };
        if c.width.is_none() && c.height.is_none() {
            continue;
        }
        let n = id.as_u64();
        write!(
            css,
            "[{UNIT}=\"{n}\"] > *, [{UNIT}=\"{n}\"]::before, [{UNIT}=\"{n}\"]::after {{"
        )
        .unwrap();
        for (axis, v) in [("w", c.width), ("h", c.height)] {
            if let Some(v) = v {
                write!(css, " {VAR}{axis}: {}px;", v / 100.0).unwrap();
            }
        }
        for (name, value) in twins(&styles) {
            write!(css, " --{name}: {value};").unwrap();
        }
        css.push_str(" }\n");
        if attr_of(page, id, UNIT).is_none() {
            ids.push((id, n.to_string()));
        }
    }
    let marked = !vertical.is_empty();
    set_attr(page, vertical, VERTICAL);
    set_attr(page, ids.iter().map(|(n, v)| (*n, Some(v.as_str()))), UNIT);
    if css == setup.unit_css {
        return marked || !ids.is_empty();
    }
    if let Some(old) = setup.unit_sheet.take() {
        page.remove_ua_sheet(&old);
    }
    if !css.is_empty() {
        setup.unit_sheet = Some(page.add_ua_sheet(&css));
    }
    setup.unit_css = css;
    true
}

/// `(name, value)` of the custom properties holding container units, from
/// their string twins, sorted by name.
fn twins(styles: &ComputedValues) -> Vec<(String, String)> {
    let custom = styles.custom_properties();
    let mut out: Vec<(String, String)> = custom
        .inherited
        .iter()
        .filter_map(|(name, value)| {
            let name = name.to_string();
            let name = name
                .trim_start_matches("--")
                .strip_prefix(TWIN)?
                .to_string();
            let css = &value.as_ref()?.to_variable_value().css;
            let inner = css.trim().strip_prefix('"')?.strip_suffix('"')?;
            let mut value = String::with_capacity(inner.len());
            let mut chars = inner.chars();
            while let Some(c) = chars.next() {
                value.push(if c == '\\' { chars.next()? } else { c });
            }
            Some((name, value))
        })
        .collect();
    out.sort();
    out
}

/// Each element's tokens: the queries its query container meets.
fn tokens(page: &Page, queries: &[Query]) -> BTreeMap<NodeId, String> {
    let mut out = BTreeMap::new();
    let usable: Vec<&Query> = queries.iter().filter(|q| q.unsupported.is_none()).collect();
    let (Some(root), Some(size)) = (page.doc.try_root_element(), page.size()) else {
        return out;
    };
    let env = Env {
        root_font: root
            .primary_styles()
            .map_or(16.0, |s| s.slow_clone_font_size().computed_size().px()),
        vw: size.width as f32,
        vh: size.height as f32,
    };
    let mut memo: HashMap<(NodeId, usize), bool> = HashMap::new();
    let mut matches = |c: &Container, qi: usize, q: &Query| -> bool {
        *memo
            .entry((c.node, qi))
            .or_insert_with(|| match &q.condition {
                None => true,
                Some(cond) => c.eval(cond, &env) == Some(true),
            })
    };
    let mut chain: Vec<Option<Container>> = Vec::new();
    let mut stack: Vec<(NodeId, usize)> = vec![(root.id, 0)];
    while let Some((id, depth)) = stack.pop() {
        chain.truncate(depth);
        let Some(node) = page.doc.get_node(id) else {
            continue;
        };
        let own = node
            .primary_styles()
            .and_then(|s| Container::of(page, id, &s));
        let mut list: Vec<String> = Vec::new();
        for (qi, q) in usable.iter().enumerate() {
            let nearest = chain.iter().rev().flatten().find(|c| c.valid_for(q));
            if let Some(c) = nearest
                && matches(c, qi, q)
            {
                list.push(format!("c{}", q.token));
            }
            if q.pseudo {
                let nearest = own
                    .as_ref()
                    .filter(|c| c.valid_for(q))
                    .or_else(|| chain.iter().rev().flatten().find(|c| c.valid_for(q)));
                if let Some(c) = nearest
                    && matches(c, qi, q)
                {
                    list.push(format!("p{}", q.token));
                }
            }
        }
        if !list.is_empty() {
            out.insert(id, list.join(" "));
        }
        chain.push(own);
        for &child in node.children.iter().rev() {
            if page.doc.get_node(child).is_some_and(|c| c.is_element()) {
                stack.push((child, depth + 1));
            }
        }
    }
    out
}

/// Sets the tokens that differ; returns the elements changed.
fn apply_tokens(page: &mut Page, wanted: &BTreeMap<NodeId, String>) -> Vec<NodeId> {
    let mut changes: Vec<(NodeId, Option<&str>)> = Vec::new();
    for id in elements(page) {
        let have = attr_of(page, id, ATTR);
        let want = wanted.get(&id).map(String::as_str);
        if have.as_deref() != want {
            changes.push((id, want));
        }
    }
    let changed = changes.iter().map(|(n, _)| *n).collect();
    set_attr(page, changes, ATTR);
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token(prelude: &str) -> String {
        hash(prelude)
    }

    #[test]
    fn rules_are_unwrapped_and_guarded_with_the_same_specificity() {
        let t = token("card (min-width: 30rem)");
        let out = rewrite(
            "a{color:red} @container card (min-width: 30rem) { .x .y, p::before { color: blue } }",
        );
        assert_eq!(
            out,
            format!(
                "a{{color:red}}/*cssdiff-container {t} card (min-width: 30rem)*/.x .y:where([data-cssdiff-container~=\"c{t}\"]), p:where([data-cssdiff-container~=\"p{t}\"])::before {{ color: blue }} "
            )
        );
    }

    #[test]
    fn nested_containers_and_media_keep_every_guard() {
        let a = token("(width > 400px)");
        let b = token("inner (min-width: 200px)");
        let out = rewrite(
            "@container (width > 400px) { @media screen { @container inner (min-width: 200px) { .z:after { x: 1 } } } }",
        );
        assert!(out.contains(&format!(
            ".z:where([data-cssdiff-container~=\"p{a}\"]):where([data-cssdiff-container~=\"p{b}\"]):after {{ x: 1 }}"
        )), "{out}");
        assert!(out.contains("@media screen {"), "{out}");
    }

    #[test]
    fn declarations_in_a_nested_container_rule_are_wrapped() {
        let t = token("(min-width: 1px)");
        let out = rewrite(
            ".card { color: red; @container (min-width: 1px) { color: blue; .t { x: 1 } } }",
        );
        assert_eq!(
            out,
            format!(
                ".card {{ color: red;/*cssdiff-container {t} (min-width: 1px)*/&:where([data-cssdiff-container~=\"c{t}\"]) {{ color: blue;}}.t:where([data-cssdiff-container~=\"c{t}\"]) {{ x: 1 }}  }}"
            )
        );
    }

    #[test]
    fn container_units_become_variables_with_a_viewport_fallback() {
        let css = ".p-2cqw, #a1cqh { width: -2.5CQW; margin: calc(1px + .5cqmin); \
                   background: url(x-3cqw.png); content: \"4cqw\"; height: 3cqwx; top: 5% }";
        assert_eq!(
            units(css).unwrap(),
            ".p-2cqw, #a1cqh { width: calc(-2.5 * var(--cssdiff-cqw, 1svw)); \
             margin: calc(1px + calc(.5 * min(var(--cssdiff-cqi, 1svi), var(--cssdiff-cqb, 1svb)))); \
             background: url(x-3cqw.png); content: \"4cqw\"; height: 3cqwx; top: 5% }"
        );
        assert_eq!(units("a { width: 2px }"), None);
        assert_eq!(
            units("a { --h: calc(100cqi * 9 / 16); width: 2cqw }").unwrap(),
            "a { --h: calc(calc(100 * var(--cssdiff-cqi, 1svi)) * 9 / 16); \
             --cssdiff-at-h: \"calc(calc(100 * var(--cssdiff-cqi, 1svi)) * 9 / 16)\"; \
             width: calc(2 * var(--cssdiff-cqw, 1svw)) }"
        );
    }

    #[test]
    fn custom_properties_holding_container_units_get_a_twin() {
        assert_eq!(
            units(":root{--b:calc(var(--a)/2);--a:5cqb !IMPORTANT;--c:var(--ab);--q:'x'}").unwrap(),
            ":root{--b: calc(var(--a)/2); --cssdiff-at-b: \"calc(var(--a)/2)\";\
             --a: calc(5 * var(--cssdiff-cqb, 1svb)) !important; \
             --cssdiff-at-a: \"calc(5 * var(--cssdiff-cqb, 1svb))\" !important;\
             --c:var(--ab);--q:'x'}"
        );
        assert_eq!(units(":root{--a:\"cq\";--b:var(--a)}"), None);
        let escaped = units(r#"a{--t:1cqw;--u:var(--t) "\"\\"}"#).unwrap();
        assert!(
            escaped.contains(r#"--cssdiff-at-u: "var(--t) \"\\\"\\\\\""#),
            "{escaped}"
        );
    }

    #[test]
    fn css_without_container_rules_is_untouched() {
        let css = ".a { container-type: inline-size } .container:hover, #container :is(p) { b: 1 } @media (min-width: 1px) { b {} }";
        assert!(matches!(rewrite(css), Cow::Borrowed(_)));
    }

    #[test]
    fn the_container_shorthand_becomes_its_longhands() {
        assert_eq!(
            rewrite(
                ".bar { color: red; container: bar / inline-size; } .c{container:a b!important} .d:hover { container : none }"
            ),
            ".bar { color: red; container-name: bar; container-type: inline-size; } .c{container-name: a b !important; container-type: normal !important} .d:hover { container-name: none; container-type: normal}"
        );
    }

    #[test]
    fn strings_and_comments_do_not_confuse_the_scanner() {
        let t = token("(min-width: 1px)");
        let out =
            rewrite("@container (min-width: 1px) { a[title=\"}{\"] /* } */ { content: \"}\" } }");
        assert!(
            out.contains(&format!(
                "a[title=\"}}{{\"]:where([data-cssdiff-container~=\"c{t}\"]) {{"
            )),
            "{out}"
        );
    }

    fn eval(prelude: &str, width: f32, height: Option<f32>) -> Option<bool> {
        let q = parse_query("t", prelude);
        assert_eq!(q.unsupported, None, "{prelude}");
        let c = Container {
            node: NodeId::from_u64(0),
            kind: if height.is_some() {
                ContainerType::SIZE
            } else {
                ContainerType::INLINE_SIZE
            },
            names: vec!["card".into()],
            horizontal: true,
            font: 20.0,
            width: Some(width),
            height,
        };
        let env = Env {
            root_font: 16.0,
            vw: 1000.0,
            vh: 800.0,
        };
        q.condition
            .as_ref()
            .map(|cond| c.eval(cond, &env))
            .unwrap_or(Some(true))
    }

    #[test]
    fn size_features_compare_like_chrome() {
        assert_eq!(eval("(min-width: 30rem)", 480.0, None), Some(true));
        assert_eq!(eval("(min-width: 30rem)", 479.9, None), Some(false));
        assert_eq!(eval("(max-width: 3.999rem)", 64.0, None), Some(false));
        assert_eq!(eval("card (width > 10em)", 201.0, None), Some(true));
        assert_eq!(
            eval("(400px <= inline-size < 50vw)", 450.0, None),
            Some(true)
        );
        assert_eq!(
            eval("(400px <= inline-size < 50vw)", 500.0, None),
            Some(false)
        );
        assert_eq!(eval("not (width < 100px)", 150.0, None), Some(true));
        assert_eq!(
            eval("(width > 1px) and (height > 100px)", 50.0, Some(50.0)),
            Some(false)
        );
        assert_eq!(
            eval("(width > 100px) or (height > 10px)", 50.0, Some(50.0)),
            Some(true)
        );
        assert_eq!(
            eval("(orientation: portrait)", 50.0, Some(80.0)),
            Some(true)
        );
        assert_eq!(
            eval("(aspect-ratio > 16/9)", 200.0, Some(100.0)),
            Some(true)
        );
        assert_eq!(eval("(height > 10px)", 50.0, None), None);
    }

    #[test]
    fn what_cannot_be_evaluated_says_why() {
        let reason = |p: &str| parse_query("t", p).unsupported;
        assert_eq!(reason("style(--wide: 1)"), Some("style-query"));
        assert_eq!(
            reason("scroll-state(stuck: top)"),
            Some("scroll-state-query")
        );
        assert_eq!(reason("(width > 10cqw)"), Some("unsupported-unit"));
        assert_eq!(
            reason("(width > calc(1px + 2em))"),
            Some("unsupported-condition")
        );
        assert_eq!(reason("(resolution > 1dppx)"), Some("unsupported-feature"));
        assert_eq!(
            reason("(width > 1px) and (width < 2px) or (width > 3px)"),
            Some("unsupported-condition")
        );
        assert_eq!(
            reason("a (width > 1px), b (width > 2px)"),
            Some("container-list")
        );
        assert_eq!(reason("card"), None);
    }

    #[test]
    fn names_and_axes_pick_the_query_container() {
        let q = parse_query("t", "card (height > 1px)");
        assert_eq!(q.name.as_deref(), Some("card"));
        let mut c = Container {
            node: NodeId::from_u64(0),
            kind: ContainerType::INLINE_SIZE,
            names: vec!["card".into()],
            horizontal: true,
            font: 16.0,
            width: Some(1.0),
            height: None,
        };
        assert!(
            !c.valid_for(&q),
            "inline-size containers cannot answer height"
        );
        c.kind = ContainerType::SIZE;
        assert!(c.valid_for(&q));
        c.names = vec!["other".into()];
        assert!(!c.valid_for(&q));
    }
}
