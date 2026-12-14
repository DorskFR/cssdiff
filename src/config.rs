use std::fmt::Write;
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Map, Value};

#[derive(Debug, Clone, Default)]
pub struct Constraints {
    pub action_rows: Vec<ActionRows>,
    pub repeated_actions: Vec<RepeatedActions>,
    pub insets: Vec<Insets>,
    pub single_line: Vec<SingleLine>,
    pub unique_text: Vec<UniqueText>,
    pub contrast_exceptions: Vec<ContrastException>,
    /// Controls made of members, counted as one box by `row-mismatch`, on top of [`DEFAULT_COMPOSITE`].
    pub composites: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Target {
    pub name: Option<String>,
    pub scope: String,
}

#[derive(Debug, Clone)]
pub struct ActionRows {
    pub target: Target,
    pub max: usize,
    /// What counts as a control; `None`: links, buttons, form fields and widget roles.
    pub controls: Option<String>,
    pub ignore: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RepeatedActions {
    pub target: Target,
    pub max: usize,
    pub item: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

impl Side {
    pub fn name(self) -> &'static str {
        match self {
            Side::Left => "left",
            Side::Right => "right",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Insets {
    pub target: Target,
    pub selector: String,
    pub min: Option<f32>,
    pub max: Option<f32>,
    pub sides: Vec<Side>,
}

#[derive(Debug, Clone)]
pub struct SingleLine {
    pub target: Target,
    pub selector: String,
    pub truncate: bool,
    pub icon: String,
}

#[derive(Debug, Clone)]
pub struct UniqueText {
    pub target: Target,
    pub selector: String,
}

#[derive(Debug, Clone)]
pub struct ContrastException {
    pub selector: String,
    pub reason: String,
}

pub const DEFAULT_SCOPE: &str = "html";
pub const DEFAULT_ITEM: &str = "li, tr, [role=row], [role=listitem]";
pub const DEFAULT_ICON: &str = "svg, img, [role=img]";
pub const DEFAULT_COMPOSITE: &str =
    "[role=radiogroup], [role=listbox], [role=toolbar], [role=tablist], [role=group]";

impl Constraints {
    pub fn is_empty(&self) -> bool {
        self.action_rows.is_empty()
            && self.repeated_actions.is_empty()
            && self.insets.is_empty()
            && self.single_line.is_empty()
            && self.unique_text.is_empty()
            && self.contrast_exceptions.is_empty()
            && self.composites.is_empty()
    }

    pub fn read(path: &Path) -> Result<Constraints> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("reading config {}", path.display()))?;
        Constraints::parse(&text).with_context(|| format!("config {}", path.display()))
    }

    pub fn parse(text: &str) -> Result<Constraints> {
        let value: Value = serde_json::from_str(text).context("invalid JSON")?;
        let top = object(&value, "(top level)", &["constraints"])?;
        let mut out = Constraints::default();
        let Some(constraints) = top.get("constraints") else {
            return Ok(out);
        };
        let c = object(
            constraints,
            "constraints",
            &[
                "action-rows",
                "repeated-actions",
                "insets",
                "single-line",
                "unique-text",
                "contrast-exceptions",
                "composites",
            ],
        )?;
        for (key, list) in c {
            let path = format!("constraints.{key}");
            let items = list
                .as_array()
                .ok_or_else(|| anyhow!("{path}: expected an array of objects"))?;
            for (i, item) in items.iter().enumerate() {
                let path = format!("{path}[{i}]");
                match key.as_str() {
                    "action-rows" => {
                        let o =
                            object(item, &path, &["name", "scope", "max", "controls", "ignore"])?;
                        out.action_rows.push(ActionRows {
                            target: target(o, &path)?,
                            max: count(o, &path, "max")?
                                .ok_or_else(|| anyhow!("{path}.max: required"))?,
                            controls: selector(o, &path, "controls")?,
                            ignore: selector(o, &path, "ignore")?,
                        });
                    }
                    "repeated-actions" => {
                        let o = object(item, &path, &["name", "scope", "max", "item"])?;
                        out.repeated_actions.push(RepeatedActions {
                            target: target(o, &path)?,
                            max: count(o, &path, "max")?.unwrap_or(1),
                            item: selector(o, &path, "item")?
                                .unwrap_or_else(|| DEFAULT_ITEM.to_string()),
                        });
                    }
                    "insets" => {
                        let o = object(
                            item,
                            &path,
                            &["name", "scope", "selector", "min", "max", "sides"],
                        )?;
                        let min = pixels(o, &path, "min")?;
                        let max = pixels(o, &path, "max")?;
                        if min.is_none() && max.is_none() {
                            bail!("{path}: needs min, max or both");
                        }
                        if let (Some(a), Some(b)) = (min, max)
                            && a > b
                        {
                            bail!("{path}: min {a} is larger than max {b}");
                        }
                        out.insets.push(Insets {
                            target: target(o, &path)?,
                            selector: required_selector(o, &path)?,
                            min,
                            max,
                            sides: sides(o, &path)?,
                        });
                    }
                    "single-line" => {
                        let o = object(
                            item,
                            &path,
                            &["name", "scope", "selector", "truncate", "icon"],
                        )?;
                        let truncate = match o.get("truncate") {
                            None => false,
                            Some(Value::Bool(b)) => *b,
                            Some(_) => bail!("{path}.truncate: expected true or false"),
                        };
                        out.single_line.push(SingleLine {
                            target: target(o, &path)?,
                            selector: required_selector(o, &path)?,
                            truncate,
                            icon: selector(o, &path, "icon")?
                                .unwrap_or_else(|| DEFAULT_ICON.to_string()),
                        });
                    }
                    "unique-text" => {
                        let o = object(item, &path, &["name", "scope", "selector"])?;
                        out.unique_text.push(UniqueText {
                            target: target(o, &path)?,
                            selector: required_selector(o, &path)?,
                        });
                    }
                    "composites" => {
                        let o = object(item, &path, &["selector"])?;
                        out.composites.push(required_selector(o, &path)?);
                    }
                    _ => {
                        let o = object(item, &path, &["selector", "reason"])?;
                        let reason = string(o, &path, "reason")?
                            .filter(|r| !r.trim().is_empty())
                            .ok_or_else(|| anyhow!("{path}.reason: required"))?;
                        out.contrast_exceptions.push(ContrastException {
                            selector: required_selector(o, &path)?,
                            reason,
                        });
                    }
                }
            }
        }
        Ok(out)
    }

    pub fn ids(&self) -> Vec<String> {
        let scope = |t: &Target| format!("scope {}", t.scope);
        let mut out = Vec::new();
        for c in &self.action_rows {
            let mut id = format!("action-rows {} max {}", scope(&c.target), c.max);
            if let Some(controls) = &c.controls {
                write!(id, " controls {controls}").unwrap();
            }
            if let Some(ignore) = &c.ignore {
                write!(id, " ignore {ignore}").unwrap();
            }
            out.push(id);
        }
        for c in &self.repeated_actions {
            out.push(format!(
                "repeated-actions {} max {} item {}",
                scope(&c.target),
                c.max,
                c.item
            ));
        }
        for c in &self.insets {
            out.push(format!(
                "insets {} selector {} min {:?} max {:?}",
                scope(&c.target),
                c.selector,
                c.min,
                c.max
            ));
        }
        for c in &self.single_line {
            out.push(format!(
                "single-line {} selector {}{}",
                scope(&c.target),
                c.selector,
                if c.truncate { " truncate" } else { "" }
            ));
        }
        for c in &self.unique_text {
            out.push(format!(
                "unique-text {} selector {}",
                scope(&c.target),
                c.selector
            ));
        }
        for c in &self.composites {
            out.push(format!("composites selector {c}"));
        }
        out.sort();
        out
    }

    fn selectors(&self) -> Vec<(String, &str)> {
        let mut out: Vec<(String, &str)> = Vec::new();
        for (i, c) in self.action_rows.iter().enumerate() {
            out.push((
                format!("constraints.action-rows[{i}].scope"),
                &c.target.scope,
            ));
            for (key, value) in [("controls", &c.controls), ("ignore", &c.ignore)] {
                if let Some(v) = value {
                    out.push((format!("constraints.action-rows[{i}].{key}"), v));
                }
            }
        }
        for (i, c) in self.repeated_actions.iter().enumerate() {
            out.push((
                format!("constraints.repeated-actions[{i}].scope"),
                &c.target.scope,
            ));
            out.push((format!("constraints.repeated-actions[{i}].item"), &c.item));
        }
        for (i, c) in self.insets.iter().enumerate() {
            out.push((format!("constraints.insets[{i}].scope"), &c.target.scope));
            out.push((format!("constraints.insets[{i}].selector"), &c.selector));
        }
        for (i, c) in self.single_line.iter().enumerate() {
            out.push((
                format!("constraints.single-line[{i}].scope"),
                &c.target.scope,
            ));
            out.push((
                format!("constraints.single-line[{i}].selector"),
                &c.selector,
            ));
            out.push((format!("constraints.single-line[{i}].icon"), &c.icon));
        }
        for (i, c) in self.unique_text.iter().enumerate() {
            out.push((
                format!("constraints.unique-text[{i}].scope"),
                &c.target.scope,
            ));
            out.push((
                format!("constraints.unique-text[{i}].selector"),
                &c.selector,
            ));
        }
        for (i, c) in self.contrast_exceptions.iter().enumerate() {
            out.push((
                format!("constraints.contrast-exceptions[{i}].selector"),
                &c.selector,
            ));
        }
        for (i, c) in self.composites.iter().enumerate() {
            out.push((format!("constraints.composites[{i}].selector"), c));
        }
        out
    }

    /// Every selector must parse: an invalid one would match nothing and pass.
    pub fn check_selectors(&self) -> Result<()> {
        crate::property::prefs();
        let doc = blitz_html::HtmlDocument::from_html(
            "<!doctype html><html><body></body></html>",
            blitz_dom::DocumentConfig::default(),
        )
        .into_inner();
        for (path, selector) in self.selectors() {
            if doc.try_parse_selector_list(selector).is_err() {
                bail!("{path}: invalid CSS selector {selector:?}");
            }
        }
        Ok(())
    }
}

fn object<'v>(value: &'v Value, path: &str, keys: &[&str]) -> Result<&'v Map<String, Value>> {
    let o = value
        .as_object()
        .ok_or_else(|| anyhow!("{path}: expected an object"))?;
    for key in o.keys() {
        if !keys.contains(&key.as_str()) {
            let at = if path == "(top level)" {
                key.clone()
            } else {
                format!("{path}.{key}")
            };
            bail!("{at}: unknown key (expected one of: {})", keys.join(", "));
        }
    }
    Ok(o)
}

fn string(o: &Map<String, Value>, path: &str, key: &str) -> Result<Option<String>> {
    match o.get(key) {
        None => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => bail!("{path}.{key}: expected a string"),
    }
}

fn selector(o: &Map<String, Value>, path: &str, key: &str) -> Result<Option<String>> {
    match string(o, path, key)? {
        Some(s) if s.trim().is_empty() => bail!("{path}.{key}: empty selector"),
        other => Ok(other),
    }
}

fn required_selector(o: &Map<String, Value>, path: &str) -> Result<String> {
    selector(o, path, "selector")?.ok_or_else(|| anyhow!("{path}.selector: required"))
}

fn target(o: &Map<String, Value>, path: &str) -> Result<Target> {
    Ok(Target {
        name: string(o, path, "name")?,
        scope: selector(o, path, "scope")?.unwrap_or_else(|| DEFAULT_SCOPE.to_string()),
    })
}

fn count(o: &Map<String, Value>, path: &str, key: &str) -> Result<Option<usize>> {
    match o.get(key) {
        None => Ok(None),
        Some(v) => v
            .as_u64()
            .map(|n| Some(n as usize))
            .ok_or_else(|| anyhow!("{path}.{key}: expected a whole number")),
    }
}

fn pixels(o: &Map<String, Value>, path: &str, key: &str) -> Result<Option<f32>> {
    match o.get(key) {
        None => Ok(None),
        Some(v) => v
            .as_f64()
            .filter(|n| *n >= 0.0)
            .map(|n| Some(n as f32))
            .ok_or_else(|| anyhow!("{path}.{key}: expected a number of pixels, 0 or more")),
    }
}

fn sides(o: &Map<String, Value>, path: &str) -> Result<Vec<Side>> {
    let Some(v) = o.get("sides") else {
        return Ok(vec![Side::Left, Side::Right]);
    };
    let list = v
        .as_array()
        .filter(|l| !l.is_empty())
        .ok_or_else(|| anyhow!("{path}.sides: expected a list of \"left\" and \"right\""))?;
    let mut out = Vec::new();
    for (i, s) in list.iter().enumerate() {
        let side = match s.as_str() {
            Some("left") => Side::Left,
            Some("right") => Side::Right,
            _ => bail!("{path}.sides[{i}]: expected \"left\" or \"right\""),
        };
        if !out.contains(&side) {
            out.push(side);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error(text: &str) -> String {
        format!("{:#}", Constraints::parse(text).unwrap_err())
    }

    #[test]
    fn unknown_keys_name_their_path() {
        assert_eq!(
            error(r#"{"constraint": {}}"#),
            "constraint: unknown key (expected one of: constraints)"
        );
        assert_eq!(
            error(r#"{"constraints": {"action-rows": [{"scope": "main", "max": 2, "maxx": 1}]}}"#),
            "constraints.action-rows[0].maxx: unknown key (expected one of: name, scope, max, controls, ignore)"
        );
        assert_eq!(
            error(r#"{"constraints": {"action-rows": [{"max": 2, "ignore": " "}]}}"#),
            "constraints.action-rows[0].ignore: empty selector"
        );
        assert!(
            error(r#"{"constraints": {"insets": [{"selector": "p"}]}}"#)
                .starts_with("constraints.insets[0]: needs min, max or both")
        );
        assert_eq!(
            error(r#"{"constraints": {"action-rows": [{"max": -1}]}}"#),
            "constraints.action-rows[0].max: expected a whole number"
        );
    }

    #[test]
    fn the_documented_example_is_valid() {
        let c = Constraints::parse(include_str!("../examples/constraints.json")).unwrap();
        c.check_selectors().unwrap();
        assert_eq!(c.ids().len(), 7);
        assert_eq!(c.contrast_exceptions.len(), 1);
    }

    #[test]
    fn defaults_and_selectors() {
        let c = Constraints::parse(
            r#"{"constraints": {"repeated-actions": [{"scope": ".g"}], "single-line": [{"selector": "nav a"}]}}"#,
        )
        .unwrap();
        assert_eq!(c.repeated_actions[0].max, 1);
        assert_eq!(c.repeated_actions[0].item, DEFAULT_ITEM);
        assert_eq!(c.single_line[0].target.scope, DEFAULT_SCOPE);
        assert!(!c.single_line[0].truncate);
        c.check_selectors().unwrap();
        let bad = Constraints::parse(r#"{"constraints": {"unique-text": [{"selector": "h1[["}]}}"#)
            .unwrap();
        assert_eq!(
            format!("{:#}", bad.check_selectors().unwrap_err()),
            "constraints.unique-text[0].selector: invalid CSS selector \"h1[[\""
        );
    }

    #[test]
    fn every_selector_field_accepts_has() {
        let h = ":has(> .label)";
        let l = "button:has(.a, > .b)";
        let n = "li:not(:has(svg, img))";
        let c = Constraints::parse(&format!(
            r#"{{"constraints": {{
                "action-rows": [{{"scope": "main{h}", "max": 2, "controls": "{l}", "ignore": "{n}"}}],
                "repeated-actions": [{{"scope": "ul{h}", "item": "{n}"}}],
                "insets": [{{"scope": "section{h}", "selector": "{l}", "max": 8}}],
                "single-line": [{{"scope": "nav{h}", "selector": "{l}", "icon": "{n}"}}],
                "unique-text": [{{"scope": "main{h}", "selector": "{n}"}}],
                "contrast-exceptions": [{{"selector": "{l}", "reason": "r"}}],
                "composites": [{{"selector": "{l}"}}]
            }}}}"#
        ))
        .unwrap();
        assert_eq!(c.selectors().len(), 14);
        assert!(c.selectors().iter().all(|(_, s)| s.contains(":has(")));
        c.check_selectors().unwrap();
        let bad = Constraints::parse(
            r#"{"constraints": {"action-rows": [{"max": 2, "controls": "button:has("}]}}"#,
        )
        .unwrap();
        assert_eq!(
            format!("{:#}", bad.check_selectors().unwrap_err()),
            "constraints.action-rows[0].controls: invalid CSS selector \"button:has(\""
        );
        for bad in ["a:has(", "a:has()", ":not(:has(b[[))"] {
            let c = Constraints::parse(&format!(
                r#"{{"constraints": {{"insets": [{{"selector": "p", "scope": "{bad}", "max": 1}}]}}}}"#
            ))
            .unwrap();
            assert_eq!(
                format!("{:#}", c.check_selectors().unwrap_err()),
                format!("constraints.insets[0].scope: invalid CSS selector {bad:?}")
            );
        }
    }
}
