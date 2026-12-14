use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

use anyhow::Result;
use serde::Serialize;

use crate::lines::Block;
use crate::page::{Page, Size, Source, State};
use crate::property::{Mode, Property};
use blitz_dom::NodeId;
use parley::FontContext;
use style::properties::{ComputedValues, PropertyDeclarationId};
use style::servo_arc::Arc as ServoArc;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Change {
    pub element: String,
    pub path: String,
    /// Document order of the element, for sorting the report.
    #[serde(skip)]
    pub order: usize,
    pub property: String,
    pub before: String,
    pub after: String,
    pub viewport: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Before,
    After,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Unmatched {
    pub element: String,
    pub path: String,
    pub only_in: Side,
    pub viewport: String,
}

#[derive(Debug, Default, Serialize)]
pub struct PageDiff {
    /// `(before, after)` HTTP status, when it changed.
    pub status: Option<(u16, u16)>,
    pub changes: Vec<Change>,
    pub unmatched: Vec<Unmatched>,
    pub warnings: Vec<String>,
    pub elements: usize,
}

impl PageDiff {
    pub fn is_empty(&self) -> bool {
        self.status.is_none() && self.changes.is_empty() && self.unmatched.is_empty()
    }
}

pub struct Sources<'a> {
    pub before: &'a Source,
    pub after: &'a Source,
    pub fonts: Option<&'a FontContext>,
}

pub struct Options<'a> {
    pub viewports: &'a [Size],
    pub properties: &'a [Property],
    pub mode: Mode,
    pub states: &'a [State],
    /// Also compare where text wraps.
    pub lines: bool,
    pub a11y: bool,
}

pub fn diff_page(
    sources: &Sources,
    before_rel: &Path,
    after_rel: &Path,
    options: &Options,
) -> Result<PageDiff> {
    let Options {
        viewports,
        properties,
        mode,
        states,
        lines,
        a11y,
    } = *options;
    let mut before = Page::load(sources.before, before_rel, sources.fonts)?;
    let mut after = Page::load(sources.after, after_rel, sources.fonts)?;
    let mut fontless = std::collections::BTreeSet::new();
    let mut out = PageDiff {
        status: match (before.status, after.status) {
            (Some(b), Some(a)) if b != a => Some((b, a)),
            _ => None,
        },
        ..Default::default()
    };

    let passes: Vec<(Size, Option<State>)> = viewports
        .iter()
        .flat_map(|&s| {
            std::iter::once((s, None)).chain(states.iter().map(move |&st| (s, Some(st))))
        })
        .collect();
    // Changes already seen without a forced state are not repeated under one.
    let mut base: std::collections::HashSet<(String, String, String, String)> = Default::default();
    for (size, state) in passes {
        let forced = state.is_some();
        if !forced {
            base.clear();
        }
        before.resolve_at(size);
        after.resolve_at(size);
        if let Some(state) = state {
            before.force_state(state, true);
            after.force_state(state, true);
        }
        let mut before_cache = ValueCache::default();
        let mut after_cache = ValueCache::default();
        let viewport = match state {
            Some(state) => format!("{size}{}", state.name()),
            None => size.to_string(),
        };
        let before_entries = before.entries();
        let after_entries = after.entries();
        out.elements = out.elements.max(before_entries.len());

        let mut after_by_key: HashMap<&str, &crate::page::Entry> =
            after_entries.iter().map(|e| (e.key.as_str(), e)).collect();

        for (order, b) in before_entries.iter().enumerate() {
            let Some(a) = after_by_key.remove(b.key.as_str()) else {
                if forced {
                    continue;
                }
                out.unmatched.push(Unmatched {
                    element: b.label.clone(),
                    path: b.key.clone(),
                    only_in: Side::Before,
                    viewport: viewport.clone(),
                });
                continue;
            };
            let mut push = |property: Property, before: String, after: String| {
                let id = (
                    a.key.clone(),
                    property.name.to_string(),
                    before.clone(),
                    after.clone(),
                );
                if forced {
                    if base.contains(&id) {
                        return;
                    }
                } else {
                    base.insert(id);
                }
                out.changes.push(Change {
                    element: a.label.clone(),
                    path: a.key.clone(),
                    order,
                    property: property.name.to_string(),
                    before,
                    after,
                    viewport: viewport.clone(),
                })
            };
            match mode {
                Mode::Computed => {
                    let bv = before_cache.values(&before, b.node, properties);
                    let av = after_cache.values(&after, a.node, properties);
                    if Rc::ptr_eq(&bv, &av) || bv == av {
                        continue;
                    }
                    for (i, &property) in properties.iter().enumerate() {
                        if bv[i] != av[i] {
                            push(property, bv[i].clone(), av[i].clone());
                        }
                    }
                }
                Mode::Used => {
                    for &property in properties {
                        let bv = before.used(b.node, property);
                        let av = after.used(a.node, property);
                        if bv != av {
                            push(property, bv, av);
                        }
                    }
                }
            }
        }
        if lines && !forced {
            let order: HashMap<&str, usize> = before_entries
                .iter()
                .enumerate()
                .map(|(i, e)| (e.key.as_str(), i))
                .collect();
            let mut before_blocks = crate::lines::blocks(&before);
            let mut after_blocks = crate::lines::blocks(&after);
            for (page, blocks) in [(&before, &mut before_blocks), (&after, &mut after_blocks)] {
                let marked = crate::layout::unemulated_nodes(page);
                crate::layout::mark_blocks(page, blocks, &marked);
            }
            let after_blocks: HashMap<&str, &Block> =
                after_blocks.iter().map(|b| (b.key.as_str(), b)).collect();
            for b in &before_blocks {
                let Some(a) = after_blocks.get(b.key.as_str()) else {
                    continue;
                };
                for block in [b, *a] {
                    if block.has_no_font() {
                        fontless.insert(block.label.clone());
                    }
                }
                let position = order
                    .get(b.key.split("/(anonymous)").next().unwrap_or(&b.key))
                    .copied()
                    .unwrap_or(usize::MAX);
                let (bt, at) = (normalize(&b.text), normalize(&a.text));
                let greedy = b.wrap.is_some() || a.wrap.is_some();
                let (property, before_value, after_value) = if bt != at {
                    ("text", bt, at)
                } else if !greedy && breaks(b) != breaks(a) {
                    ("lines", describe(b), describe(a))
                } else {
                    continue;
                };
                out.changes.push(Change {
                    element: a.label.clone(),
                    path: a.key.clone(),
                    order: position,
                    property: property.to_string(),
                    before: before_value,
                    after: after_value,
                    viewport: viewport.clone(),
                });
            }
        }
        if a11y && !forced {
            let order: HashMap<&str, usize> = before_entries
                .iter()
                .enumerate()
                .map(|(i, e)| (e.key.as_str(), i))
                .collect();
            let labels: HashMap<&str, &str> = after_entries
                .iter()
                .map(|e| (e.key.as_str(), e.label.as_str()))
                .collect();
            let tree = |page: &Page| -> HashMap<String, [String; 3]> {
                crate::a11y::tree(page)
                    .into_iter()
                    .map(|n| (n.path, [n.role, n.name, n.states.join(", ")]))
                    .collect()
            };
            let (bt, at) = (tree(&before), tree(&after));
            let none = || {
                [
                    String::from("(not announced)"),
                    String::new(),
                    String::new(),
                ]
            };
            let mut paths: Vec<&String> = bt.keys().chain(at.keys()).collect();
            paths.sort();
            paths.dedup();
            for path in paths {
                let (Some(&position), Some(&label)) =
                    (order.get(path.as_str()), labels.get(path.as_str()))
                else {
                    continue;
                };
                let (b, a) = (
                    bt.get(path).cloned().unwrap_or_else(none),
                    at.get(path).cloned().unwrap_or_else(none),
                );
                for (i, property) in ["a11y role", "a11y name", "a11y states"].iter().enumerate() {
                    if b[i] != a[i]
                        && !(i > 0 && (b[0] == "(not announced)" || a[0] == "(not announced)"))
                    {
                        out.changes.push(Change {
                            element: label.to_string(),
                            path: path.clone(),
                            order: position,
                            property: property.to_string(),
                            before: b[i].clone(),
                            after: a[i].clone(),
                            viewport: viewport.clone(),
                        });
                    }
                }
            }
        }
        for a in &after_entries {
            if !forced && after_by_key.contains_key(a.key.as_str()) {
                out.unmatched.push(Unmatched {
                    element: a.label.clone(),
                    path: a.key.clone(),
                    only_in: Side::After,
                    viewport: viewport.clone(),
                });
            }
        }
        if let Some(state) = state {
            before.force_state(state, false);
            after.force_state(state, false);
        }
    }

    if lines || mode == Mode::Used {
        for (side, page) in [("before", &mut before), ("after", &mut after)] {
            out.warnings.extend(
                page.font_warnings
                    .drain(..)
                    .map(|w| format!("{side}: font: {w}")),
            );
        }
    }
    if !fontless.is_empty() {
        out.warnings.push(format!(
            "{} text block(s) have no font, so their line breaks were not compared; load the site's fonts with @font-face or pass --font-dir",
            fontless.len()
        ));
    }
    out.warnings
        .extend(before.warnings.drain(..).map(|w| format!("before: {w}")));
    out.warnings
        .extend(after.warnings.drain(..).map(|w| format!("after: {w}")));
    out.warnings.sort();
    out.warnings.dedup();
    Ok(out)
}

fn normalize(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Normalized text length before each line break.
fn breaks(block: &Block) -> Vec<usize> {
    let mut out = Vec::new();
    let mut seen = String::new();
    for line in &block.lines[..block.lines.len().saturating_sub(1)] {
        seen.push_str(&line.text);
        seen.push(' ');
        out.push(normalize(&seen).len());
    }
    out
}

/// `3 lines: "crypto : | simplifiés", "en | charge"`
fn describe(block: &Block) -> String {
    let n = block.lines.len();
    let breaks: Vec<String> = block
        .lines
        .windows(2)
        .map(|w| {
            let end = w[0].text.split_whitespace().last().unwrap_or("");
            let start = w[1].text.split_whitespace().next().unwrap_or("");
            format!("\"{end} | {start}\"")
        })
        .collect();
    if breaks.is_empty() {
        format!("{n} line")
    } else {
        format!("{n} lines: {}", breaks.join(", "))
    }
}

/// Serialized computed values, memoized per `ComputedValues`: Stylo shares one
/// `ComputedValues` between elements that style identically, so most elements
/// are a cache hit. Each entry keeps its `Arc` alive, so a pointer cannot be
/// freed and reused for another style while the cache exists.
#[derive(Default)]
struct ValueCache {
    by_style: HashMap<*const ComputedValues, (ServoArc<ComputedValues>, Rc<Vec<String>>)>,
    unstyled: Option<Rc<Vec<String>>>,
}

impl ValueCache {
    fn values(&mut self, page: &Page, node: NodeId, properties: &[Property]) -> Rc<Vec<String>> {
        let Some(styles) = page.computed(node) else {
            return self
                .unstyled
                .get_or_insert_with(|| Rc::new(vec![String::new(); properties.len()]))
                .clone();
        };
        let key: *const ComputedValues = &*styles;
        if let Some((_, values)) = self.by_style.get(&key) {
            return values.clone();
        }
        let values: Rc<Vec<String>> = Rc::new(
            properties
                .iter()
                .map(|p| {
                    page.strip_origin(
                        styles.computed_value_to_string(PropertyDeclarationId::Longhand(p.id)),
                    )
                })
                .collect(),
        );
        self.by_style.insert(key, (styles, values.clone()));
        values
    }
}
