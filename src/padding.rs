//! Stylo drops `scroll-padding`: its declared value is resolved here, `var()`
//! from the root's computed custom properties, `%` and viewport units against
//! the viewport, the root's scroll container.

use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Padding {
    None,
    Px(f32),
    Unknown,
}

pub struct Env<'a> {
    pub rem: f32,
    pub width: f32,
    pub height: f32,
    pub vars: &'a HashMap<String, String>,
}

pub fn resolve(declarations: &[(String, String)], env: &Env) -> [Padding; 2] {
    let mut out = [Padding::None; 2];
    for (property, value) in declarations {
        let value = value.trim().trim_end_matches("!important");
        let value = substitute(value, env.vars, 0);
        let parts = value.as_deref().map(split).unwrap_or_default();
        let at = |i: usize| parts.get(i).map_or(Padding::Unknown, |v| length(v, env));
        match property.as_str() {
            "scroll-padding" | "scroll-padding-block" => {
                let bottom = match (property.as_str(), parts.len()) {
                    ("scroll-padding", 3 | 4) => 2,
                    ("scroll-padding-block", 2) => 1,
                    _ => 0,
                };
                out = [at(0), at(bottom)];
            }
            "scroll-padding-top" | "scroll-padding-block-start" => out[0] = at(0),
            "scroll-padding-bottom" | "scroll-padding-block-end" => out[1] = at(0),
            _ => {}
        }
    }
    out
}

pub fn length(value: &str, env: &Env) -> Padding {
    let value = value.trim();
    if value.eq_ignore_ascii_case("auto") {
        return Padding::Px(0.0);
    }
    let mut p = Parser {
        s: value.as_bytes(),
        i: 0,
        env,
    };
    match p.sum() {
        Some(v) if p.end() && (v.length || v.n == 0.0) => Padding::Px(v.n.max(0.0)),
        _ => Padding::Unknown,
    }
}

fn substitute(value: &str, vars: &HashMap<String, String>, depth: usize) -> Option<String> {
    if depth > 16 {
        return None;
    }
    let lower = value.to_ascii_lowercase();
    let Some(start) = lower.find("var(") else {
        return Some(value.to_string());
    };
    let open = start + 4;
    let close = open + closing(&value[open..])?;
    let inner = &value[open..close];
    let (name, fallback) = match top_level(inner, b',') {
        Some(comma) => (&inner[..comma], Some(&inner[comma + 1..])),
        None => (inner, None),
    };
    let name = name.trim().strip_prefix("--")?;
    let replaced = match vars.get(name) {
        Some(v) => substitute(v, vars, depth + 1)?,
        None => substitute(fallback?.trim(), vars, depth + 1)?,
    };
    let rest = substitute(&value[close + 1..], vars, depth + 1)?;
    Some(format!("{}{replaced}{rest}", &value[..start]))
}

fn closing(text: &str) -> Option<usize> {
    let mut depth = 0;
    for (i, b) in text.bytes().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' if depth == 0 => return Some(i),
            b')' => depth -= 1,
            _ => {}
        }
    }
    None
}

fn top_level(text: &str, needle: u8) -> Option<usize> {
    let mut depth = 0;
    for (i, b) in text.bytes().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' => depth -= 1,
            b if b == needle && depth == 0 => return Some(i),
            _ => {}
        }
    }
    None
}

fn split(value: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0;
    let mut start = None;
    for (i, b) in value.bytes().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' => depth -= 1,
            _ => {}
        }
        if b.is_ascii_whitespace() && depth == 0 {
            if let Some(s) = start.take() {
                out.push(&value[s..i]);
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    if let Some(s) = start {
        out.push(&value[s..]);
    }
    out
}

#[derive(Clone, Copy)]
struct Value {
    n: f32,
    length: bool,
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
    env: &'a Env<'a>,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    fn skip(&mut self) {
        while self.peek().is_some_and(|b| b.is_ascii_whitespace()) {
            self.i += 1;
        }
    }

    fn end(&mut self) -> bool {
        self.skip();
        self.i == self.s.len()
    }

    fn eat(&mut self, b: u8) -> Option<()> {
        self.skip();
        (self.peek() == Some(b)).then(|| self.i += 1)
    }

    fn sum(&mut self) -> Option<Value> {
        let mut a = self.product()?;
        loop {
            self.skip();
            let op = self.peek();
            let spaced = self
                .s
                .get(self.i + 1)
                .is_some_and(|b| b.is_ascii_whitespace());
            if !matches!(op, Some(b'+' | b'-')) || !spaced {
                return Some(a);
            }
            self.i += 1;
            let b = self.product()?;
            if a.length != b.length {
                return None;
            }
            a.n = if op == Some(b'+') {
                a.n + b.n
            } else {
                a.n - b.n
            };
        }
    }

    fn product(&mut self) -> Option<Value> {
        let mut a = self.unary()?;
        loop {
            self.skip();
            match self.peek() {
                Some(b'*') => {
                    self.i += 1;
                    let b = self.unary()?;
                    if a.length && b.length {
                        return None;
                    }
                    a = Value {
                        n: a.n * b.n,
                        length: a.length || b.length,
                    };
                }
                Some(b'/') => {
                    self.i += 1;
                    let b = self.unary()?;
                    if b.length || b.n == 0.0 {
                        return None;
                    }
                    a.n /= b.n;
                }
                _ => return Some(a),
            }
        }
    }

    fn unary(&mut self) -> Option<Value> {
        self.skip();
        match self.peek()? {
            b'(' => {
                self.i += 1;
                let v = self.sum()?;
                self.eat(b')')?;
                Some(v)
            }
            b if b.is_ascii_alphabetic() => {
                let name = self.word().to_ascii_lowercase();
                self.eat(b'(')?;
                let mut args = vec![self.sum()?];
                while self.eat(b',').is_some() {
                    args.push(self.sum()?);
                }
                self.eat(b')')?;
                let length = args[0].length;
                if args.iter().any(|a| a.length != length) {
                    return None;
                }
                let n = |i: usize| args[i].n;
                let n = match (name.as_str(), args.len()) {
                    ("calc", 1) => n(0),
                    ("min", _) => args.iter().map(|a| a.n).fold(f32::INFINITY, f32::min),
                    ("max", _) => args.iter().map(|a| a.n).fold(f32::NEG_INFINITY, f32::max),
                    ("clamp", 3) => n(0).max(n(1).min(n(2))),
                    _ => return None,
                };
                Some(Value { n, length })
            }
            _ => self.number(),
        }
    }

    fn word(&mut self) -> &str {
        let start = self.i;
        while self
            .peek()
            .is_some_and(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'%')
        {
            self.i += 1;
        }
        std::str::from_utf8(&self.s[start..self.i]).unwrap_or("")
    }

    fn number(&mut self) -> Option<Value> {
        let start = self.i;
        if matches!(self.peek(), Some(b'+' | b'-')) {
            self.i += 1;
        }
        while self.peek().is_some_and(|b| b.is_ascii_digit() || b == b'.') {
            self.i += 1;
        }
        let n: f32 = std::str::from_utf8(&self.s[start..self.i])
            .ok()?
            .parse()
            .ok()?;
        let unit = self.word().to_ascii_lowercase();
        let env = self.env;
        let scale = match unit.as_str() {
            "" => return Some(Value { n, length: false }),
            "px" => 1.0,
            "rem" | "em" => env.rem,
            "%" | "vh" | "svh" | "lvh" | "dvh" | "vb" | "svb" | "lvb" | "dvb" => env.height / 100.0,
            "vw" | "svw" | "lvw" | "dvw" | "vi" | "svi" | "lvi" | "dvi" => env.width / 100.0,
            "vmin" => env.width.min(env.height) / 100.0,
            "vmax" => env.width.max(env.height) / 100.0,
            "in" => 96.0,
            "cm" => 96.0 / 2.54,
            "mm" => 96.0 / 25.4,
            "q" => 96.0 / 101.6,
            "pt" => 96.0 / 72.0,
            "pc" => 16.0,
            _ => return None,
        };
        Some(Value {
            n: n * scale,
            length: true,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(value: &str, vars: &[(&str, &str)]) -> Padding {
        let vars: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let env = Env {
            rem: 16.0,
            width: 800.0,
            height: 600.0,
            vars: &vars,
        };
        resolve(&[("scroll-padding-top".into(), value.into())], &env)[0]
    }

    #[test]
    fn plain_lengths() {
        assert_eq!(at("80px", &[]), Padding::Px(80.0));
        assert_eq!(at("5rem !important", &[]), Padding::Px(80.0));
        assert_eq!(at("0", &[]), Padding::Px(0.0));
        assert_eq!(at("auto", &[]), Padding::Px(0.0));
        assert_eq!(at("10%", &[]), Padding::Px(60.0));
        assert_eq!(at("10vh", &[]), Padding::Px(60.0));
        assert_eq!(at("1in", &[]), Padding::Px(96.0));
    }

    #[test]
    fn variables_and_calc() {
        let vars = [("h", "64px"), ("gap", "1rem"), ("alias", "var(--h)")];
        assert_eq!(at("var(--h)", &vars), Padding::Px(64.0));
        assert_eq!(at("var(--alias)", &vars), Padding::Px(64.0));
        assert_eq!(at("var(--missing, 40px)", &vars), Padding::Px(40.0));
        assert_eq!(at("var(--missing, var(--h))", &vars), Padding::Px(64.0));
        assert_eq!(at("calc(var(--h) + var(--gap))", &vars), Padding::Px(80.0));
        assert_eq!(at("calc(var(--h) * 2 - 8px)", &vars), Padding::Px(120.0));
        assert_eq!(at("calc((var(--h) + 16px) / 2)", &vars), Padding::Px(40.0));
        assert_eq!(
            at("calc(calc(var(--h)) + 0.5rem)", &vars),
            Padding::Px(72.0)
        );
        assert_eq!(at("max(var(--h), 10vh)", &vars), Padding::Px(64.0));
        assert_eq!(at("clamp(1rem, 20%, 100px)", &vars), Padding::Px(100.0));
        assert_eq!(at("min(10vw, 50px)", &vars), Padding::Px(50.0));
        assert_eq!(at("calc(8px - var(--h))", &vars), Padding::Px(0.0));
    }

    #[test]
    fn unresolvable_values_are_unknown() {
        let vars = [("h", "64px"), ("word", "big")];
        assert_eq!(at("var(--missing)", &vars), Padding::Unknown);
        assert_eq!(at("var(--word)", &vars), Padding::Unknown);
        assert_eq!(at("calc(var(--h) + 2)", &vars), Padding::Unknown);
        assert_eq!(at("calc(var(--h) * 1px)", &vars), Padding::Unknown);
        assert_eq!(at("calc(var(--h) / 0)", &vars), Padding::Unknown);
        assert_eq!(at("calc(var(--h)+1px)", &vars), Padding::Unknown);
        assert_eq!(at("env(safe-area-inset-top)", &vars), Padding::Unknown);
        assert_eq!(at("10furlongs", &vars), Padding::Unknown);
    }

    #[test]
    fn shorthands_split_outside_functions() {
        let vars: HashMap<String, String> =
            [("pad".to_string(), "calc(10px + 2px) 0 3rem".to_string())].into();
        let env = Env {
            rem: 16.0,
            width: 800.0,
            height: 600.0,
            vars: &vars,
        };
        let one = |property: &str, value: &str| {
            resolve(&[(property.to_string(), value.to_string())], &env)
        };
        assert_eq!(
            one("scroll-padding", "var(--pad)"),
            [Padding::Px(12.0), Padding::Px(48.0)]
        );
        assert_eq!(
            one("scroll-padding", "calc(1px + 1px) 4px"),
            [Padding::Px(2.0), Padding::Px(2.0)]
        );
        assert_eq!(
            one("scroll-padding-block", "min(5px, 1rem) 2vh"),
            [Padding::Px(5.0), Padding::Px(12.0)]
        );
        assert_eq!(
            one("scroll-padding-bottom", "1rem"),
            [Padding::None, Padding::Px(16.0)]
        );
    }
}
