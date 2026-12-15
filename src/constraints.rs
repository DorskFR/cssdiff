use std::collections::{BTreeMap, HashMap, HashSet};

use blitz_dom::{LocalName, NodeId};
use style::properties::{LonghandId, PropertyDeclarationId};

use crate::a11y::Tree;
use crate::config::{Side, Target};
use crate::geometry::{Element, Kind, Model, Rect, intentional_cut, out_of_flow, related, within};
use crate::layout::{Detail, Hit, Options, Rule, Severity, normalize};
use crate::page::Page;

struct Out<'o> {
    options: &'o Options,
    hits: Vec<Hit>,
}

struct Found<'a> {
    subject: String,
    fingerprint: String,
    measured: f32,
    allowed: f32,
    excess: f32,
    /// Depends on text metrics: within `--tolerance` it is `uncertain`.
    sensitive: bool,
    selector: &'a str,
}

impl Out<'_> {
    fn push(&mut self, rule: Rule, e: &Element, target: &Target, f: Found) {
        if !self.options.on(rule) {
            return;
        }
        let severity = if f.sensitive && f.excess < self.options.tolerance {
            Severity::Uncertain
        } else {
            rule.severity()
        };
        self.hits.push(Hit {
            rule,
            severity,
            key: e.key.clone(),
            label: e.label.clone(),
            subject: f.subject,
            margin: None,
            detail: Detail {
                role: target.name.clone(),
                selector: Some(f.selector.to_string()),
                measured: Some(round(f.measured)),
                allowed: Some(f.allowed),
                reason: None,
                excess: Some(f.excess),
                fingerprint: Some(f.fingerprint),
            },
        });
    }
}

fn round(v: f32) -> f32 {
    (v * 10.0).round() / 10.0
}

pub(crate) fn hits(page: &Page, model: &Model, options: &Options) -> Vec<Hit> {
    let c = &options.constraints;
    let mut out = Out {
        options,
        hits: Vec::new(),
    };
    if !Rule::ALL.iter().any(|r| r.from_config() && options.on(*r)) {
        return out.hits;
    }
    let mut cache: HashMap<String, Vec<usize>> = HashMap::new();
    let mut matched = |selector: &str| -> Vec<usize> {
        cache
            .entry(selector.to_string())
            .or_insert_with(|| select(page, model, selector))
            .clone()
    };
    if options.on(Rule::ActionRows) {
        for rows in &c.action_rows {
            let chosen = rows.controls.as_deref().map(&mut matched);
            let ignored = rows.ignore.as_deref().map(&mut matched).unwrap_or_default();
            for scope in matched(&rows.target.scope) {
                let picked = Picked {
                    controls: chosen.as_deref(),
                    ignored: &ignored,
                };
                action_rows(page, model, scope, rows, &picked, &mut out);
            }
        }
    }
    if options.on(Rule::RepeatedAction) && !c.repeated_actions.is_empty() {
        let tree = Tree::new(page);
        for repeated in &c.repeated_actions {
            let items: HashSet<NodeId> = matched(&repeated.item)
                .into_iter()
                .map(|i| model.elements[i].node)
                .collect();
            for scope in matched(&repeated.target.scope) {
                repeated_actions(page, model, &tree, scope, repeated, &items, &mut out);
            }
        }
    }
    if options.on(Rule::Inset) {
        for insets in &c.insets {
            let roots: HashSet<NodeId> = matched(&insets.target.scope)
                .into_iter()
                .map(|i| model.elements[i].node)
                .collect();
            for i in matched(&insets.selector) {
                inset(page, model, i, &roots, insets, &mut out);
            }
        }
    }
    if options.on(Rule::SingleLine) {
        for single in &c.single_line {
            let scopes = matched(&single.target.scope);
            let icons = matched(&single.icon);
            for i in matched(&single.selector) {
                let e = &model.elements[i];
                if scopes
                    .iter()
                    .any(|&s| within(&model.elements[s].key, &e.key))
                {
                    single_line(page, model, i, &icons, single, &mut out);
                }
            }
        }
    }
    if options.on(Rule::UniqueText) {
        for unique in &c.unique_text {
            let members = matched(&unique.selector);
            for scope in matched(&unique.target.scope) {
                unique_text(page, model, scope, &members, unique, &mut out);
            }
        }
    }
    out.hits
}

fn select(page: &Page, model: &Model, selector: &str) -> Vec<usize> {
    let mut out: Vec<usize> = page
        .doc
        .query_selector_all(selector)
        .map(|nodes| {
            nodes
                .into_iter()
                .filter_map(|n| model.index.get(&n).copied())
                .collect()
        })
        .unwrap_or_default();
    out.sort_unstable();
    out
}

fn inside(outer: &Element, inner: &Element) -> bool {
    outer.key != inner.key && within(&outer.key, &inner.key)
}

fn controls<'m>(model: &'m Model, scope: &Element) -> Vec<&'m Element> {
    let all: Vec<&Element> = model
        .elements
        .iter()
        .filter(|e| e.visible && e.kind == Kind::Target && inside(scope, e))
        .collect();
    all.iter()
        .filter(|e| !all.iter().any(|o| inside(o, e)))
        .copied()
        .collect()
}

fn covers(outer: &Rect, inner: &Rect) -> bool {
    outer.x <= inner.x + 0.5
        && outer.y <= inner.y + 0.5
        && outer.right() >= inner.right() - 0.5
        && outer.bottom() >= inner.bottom() - 0.5
}

fn owns_text(page: &Page, node: NodeId) -> bool {
    page.doc.get_node(node).is_some_and(|n| {
        n.children.iter().any(|&c| {
            page.doc
                .get_node(c)
                .is_some_and(|c| c.is_text_node() && !c.text_content().trim().is_empty())
        })
    })
}

/// Elements an action-rows constraint counts, as indices into the model.
struct Picked<'p> {
    /// `None`: every target.
    controls: Option<&'p [usize]>,
    ignored: &'p [usize],
}

fn action_rows(
    page: &Page,
    model: &Model,
    scope: usize,
    rows: &crate::config::ActionRows,
    picked: &Picked,
    out: &mut Out,
) {
    let (max, target) = (rows.max, &rows.target);
    let s = &model.elements[scope];
    if !s.visible {
        return;
    }
    let ignored = |e: &Element| {
        picked
            .ignored
            .iter()
            .any(|&i| within(&model.elements[i].key, &e.key))
    };
    let mut controls: Vec<&Element> = match picked.controls {
        None => controls(model, s),
        Some(chosen) => {
            let all: Vec<&Element> = chosen
                .iter()
                .map(|&i| &model.elements[i])
                .filter(|e| e.visible && inside(s, e))
                .collect();
            all.iter()
                .filter(|e| !all.iter().any(|o| inside(o, e)))
                .copied()
                .collect()
        }
    };
    controls.retain(|c| !ignored(c));
    let backdrops: Vec<&Element> = model
        .elements
        .iter()
        .filter(|e| e.visible && (e.panel || e.kind == Kind::Media))
        .collect();
    controls.retain(|c| {
        !(c.layered
            && backdrops
                .iter()
                .any(|b| !related(&b.key, &c.key) && covers(&b.rect, &c.rect)))
    });
    if controls.len() <= max {
        return;
    }
    let content: Vec<Rect> = model
        .elements
        .iter()
        .filter(|e| {
            e.visible
                && inside(s, e)
                && !ignored(e)
                && (e.kind == Kind::Media || owns_text(page, e.node))
                && !controls.iter().any(|c| within(&c.key, &e.key))
        })
        .map(|e| e.rect)
        .collect();
    controls.sort_by(|a, b| a.rect.y.total_cmp(&b.rect.y));
    let mut rows: Vec<(f32, f32)> = Vec::new();
    for c in controls {
        let (top, bottom) = (c.rect.y, c.rect.bottom());
        match rows.last_mut() {
            Some(row)
                if row.1.min(bottom) - row.0.max(top)
                    >= 0.5 * (bottom - top).min(row.1 - row.0) =>
            {
                *row = (row.0.min(top), row.1.max(bottom));
            }
            _ => rows.push((top, bottom)),
        }
    }
    let actions = rows
        .iter()
        .filter(|(top, bottom)| {
            !content
                .iter()
                .any(|r| r.y < bottom - 0.5 && r.bottom() > top + 0.5)
        })
        .count();
    if actions > max {
        out.push(
            Rule::ActionRows,
            s,
            target,
            Found {
                subject: format!("{actions} rows of actions, max {max}"),
                fingerprint: "rows of actions".into(),
                measured: actions as f32,
                allowed: max as f32,
                excess: (actions - max) as f32,
                sensitive: false,
                selector: &target.scope,
            },
        );
    }
}

fn action_target(page: &Page, node: NodeId) -> String {
    let Some(n) = page.doc.get_node(node) else {
        return String::new();
    };
    [
        "data-target",
        "aria-controls",
        "href",
        "formaction",
        "value",
    ]
    .iter()
    .find_map(|a| n.attr(LocalName::from(*a)).map(|v| format!("{a}={v}")))
    .unwrap_or_default()
}

fn repeated_actions(
    page: &Page,
    model: &Model,
    tree: &Tree,
    scope: usize,
    repeated: &crate::config::RepeatedActions,
    items: &HashSet<NodeId>,
    out: &mut Out,
) {
    let s = &model.elements[scope];
    if !s.visible {
        return;
    }
    let mut groups: BTreeMap<(String, String, Option<NodeId>), usize> = BTreeMap::new();
    for c in controls(model, s) {
        let name = tree.name(c.node);
        if name.is_empty() {
            continue;
        }
        let mut item = None;
        let mut current = page.doc.get_node(c.node).and_then(|n| n.parent);
        while let Some(id) = current.filter(|&id| id != s.node) {
            if items.contains(&id) {
                item = Some(id);
                break;
            }
            current = page.doc.get_node(id).and_then(|n| n.parent);
        }
        *groups
            .entry((name, action_target(page, c.node), item))
            .or_default() += 1;
    }
    let max = repeated.max;
    for ((name, _, _), count) in groups {
        if count > max {
            out.push(
                Rule::RepeatedAction,
                s,
                &repeated.target,
                Found {
                    subject: format!("{name:?} {count} times, max {max}"),
                    fingerprint: format!("{name:?}"),
                    measured: count as f32,
                    allowed: max as f32,
                    excess: (count - max) as f32,
                    sensitive: false,
                    selector: &repeated.target.scope,
                },
            );
        }
    }
}

fn side_inset(page: &Page, node: NodeId, side: Side, root: bool) -> f32 {
    let Some(n) = page.doc.get_node(node) else {
        return 0.0;
    };
    let l = n.final_layout();
    let (padding, border, margin, property) = match side {
        Side::Left => (
            l.padding.left,
            l.border.left,
            l.margin.left,
            LonghandId::MarginLeft,
        ),
        Side::Right => (
            l.padding.right,
            l.border.right,
            l.margin.right,
            LonghandId::MarginRight,
        ),
    };
    let auto = page.computed(node).is_some_and(|s| {
        s.computed_value_to_string(PropertyDeclarationId::Longhand(property)) == "auto"
    });
    padding + border + if root || auto { 0.0 } else { margin }
}

fn inset(
    page: &Page,
    model: &Model,
    element: usize,
    roots: &HashSet<NodeId>,
    insets: &crate::config::Insets,
    out: &mut Out,
) {
    let e = &model.elements[element];
    if !e.visible {
        return;
    }
    let mut chain = vec![e.node];
    let mut current = page.doc.get_node(e.node).and_then(|n| n.parent);
    let root = loop {
        let Some(id) = current else {
            return;
        };
        if roots.contains(&id) {
            break id;
        }
        chain.push(id);
        current = page.doc.get_node(id).and_then(|n| n.parent);
    };
    for &side in &insets.sides {
        let sum: f32 = chain
            .iter()
            .map(|&n| side_inset(page, n, side, false))
            .sum::<f32>()
            + side_inset(page, root, side, true);
        let name = side.name();
        let (excess, allowed, bound) = match (insets.max, insets.min) {
            (Some(max), _) if sum > max + 0.5 => (sum - max, max, "max"),
            (_, Some(min)) if sum < min - 0.5 => (min - sum, min, "min"),
            _ => continue,
        };
        out.push(
            Rule::Inset,
            e,
            &insets.target,
            Found {
                subject: format!("{name} inset {}px, {bound} {allowed}px", round(sum)),
                fingerprint: format!("{name} inset {bound}"),
                measured: sum,
                allowed,
                excess,
                sensitive: false,
                selector: &insets.selector,
            },
        );
    }
}

/// The element drawing `node`: itself or its nearest ancestor in the model.
fn holder(page: &Page, model: &Model, mut node: NodeId) -> Option<usize> {
    loop {
        if let Some(&i) = model.index.get(&node) {
            return Some(i);
        }
        node = page.doc.get_node(node)?.parent?;
    }
}

fn holds(page: &Page, ancestor: NodeId, mut node: NodeId) -> bool {
    loop {
        if node == ancestor {
            return true;
        }
        match page.doc.get_node(node).and_then(|n| n.parent) {
            Some(parent) => node = parent,
            None => return false,
        }
    }
}

/// Visual rows: lines of different blocks share one when their ink overlaps
/// vertically by at least half the shorter; lines of one block never do.
fn rows(mut lines: Vec<(usize, Rect)>) -> usize {
    lines.sort_by(|a, b| a.1.y.total_cmp(&b.1.y));
    let mut rows: Vec<(Rect, Vec<usize>)> = Vec::new();
    for (block, ink) in lines {
        let row = rows.iter_mut().find(|(extent, blocks)| {
            let shared = extent.bottom().min(ink.bottom()) - extent.y.max(ink.y);
            !blocks.contains(&block) && shared >= 0.5 * extent.height.min(ink.height)
        });
        match row {
            Some((extent, blocks)) => {
                *extent = extent.union(&ink);
                blocks.push(block);
            }
            None => rows.push((ink, vec![block])),
        }
    }
    rows.len()
}

fn single_line(
    page: &Page,
    model: &Model,
    element: usize,
    icons: &[usize],
    single: &crate::config::SingleLine,
    out: &mut Out,
) {
    let e = &model.elements[element];
    if !e.visible {
        return;
    }
    let mut inks: Vec<(Rect, usize)> = Vec::new();
    let mut lines: Vec<(usize, Rect)> = Vec::new();
    for (b, (block, _)) in model.blocks().iter().enumerate() {
        if !related(&block.key, &e.key) {
            continue;
        }
        for line in &block.lines {
            let own: Vec<(Rect, usize)> = line
                .pieces
                .iter()
                .filter(|(brush, ink)| ink.width > 0.5 && holds(page, e.node, *brush))
                .filter_map(|&(brush, ink)| Some((ink, holder(page, model, brush)?)))
                .filter(|&(_, i)| !out_of_flow(model, element, i))
                .collect();
            if let Some(extent) = own.iter().map(|o| o.0).reduce(|a, b| a.union(&b)) {
                lines.push((b, extent));
                inks.extend(own);
            }
        }
    }
    if inks.is_empty() {
        return;
    }
    let lines = rows(lines);
    let selector = single.selector.as_str();
    let target = &single.target;
    if lines > 1 {
        out.push(
            Rule::SingleLine,
            e,
            target,
            Found {
                subject: format!("wraps onto {lines} lines"),
                fingerprint: "wraps".into(),
                measured: lines as f32,
                allowed: 1.0,
                excess: (lines - 1) as f32,
                sensitive: false,
                selector,
            },
        );
    }
    let past = |ink: &Rect, area: &Rect| {
        (area.x - ink.x)
            .max(ink.right() - area.right())
            .max(area.y - ink.y)
            .max(ink.bottom() - area.bottom())
    };
    let beyond = |area: &Rect| {
        inks.iter()
            .map(|(ink, _)| past(ink, area))
            .fold(f32::NEG_INFINITY, f32::max)
    };
    let cut = inks
        .iter()
        .filter_map(|&(ink, i)| {
            let (area, c) = model.elements[i].hard_clip?;
            let r = &model.elements[c].rect;
            (r.width > 2.0 && r.height > 2.0).then(|| (past(&ink, &area), c, i))
        })
        .max_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((cut, clipper, holder)) = cut.filter(|(cut, _, _)| *cut > 0.5) {
        let truncated = intentional_cut(page, model, holder, clipper);
        if !truncated || !single.truncate {
            let by = &model.elements[clipper].label;
            let (subject, fingerprint) = if truncated {
                (format!("truncated by {by}"), "truncated")
            } else {
                (format!("clipped by {by}"), "clipped")
            };
            out.push(
                Rule::SingleLine,
                e,
                target,
                Found {
                    subject,
                    fingerprint: fingerprint.into(),
                    measured: cut,
                    allowed: 0.0,
                    excess: cut,
                    sensitive: true,
                    selector,
                },
            );
        }
    } else {
        let horizontal = Rect {
            x: e.rect.x,
            y: f32::MIN / 4.0,
            width: e.rect.width,
            height: f32::MAX / 2.0,
        };
        let spill = beyond(&horizontal);
        if spill > 0.5 {
            out.push(
                Rule::SingleLine,
                e,
                target,
                Found {
                    subject: "spills out of its box".into(),
                    fingerprint: "spills".into(),
                    measured: spill,
                    allowed: 0.0,
                    excess: spill,
                    sensitive: true,
                    selector,
                },
            );
        }
    }
    let parent = e.parent.map(|p| &model.elements[p]);
    for &i in icons {
        let icon = &model.elements[i];
        if !icon.visible
            || within(&e.key, &icon.key)
            || parent.is_some_and(|p| !within(&p.key, &icon.key))
        {
            continue;
        }
        let over = inks
            .iter()
            .filter_map(|&(ink, i)| match model.elements[i].hard_clip {
                Some((area, _)) => ink.intersect(&area),
                None => Some(ink),
            })
            .filter_map(|ink| ink.intersect(&icon.rect))
            .filter(|r| r.width > 0.5 && r.height > 0.5)
            .map(|r| r.width.min(r.height))
            .fold(0.0, f32::max);
        if over > 0.0 {
            out.push(
                Rule::SingleLine,
                e,
                target,
                Found {
                    subject: format!("overlaps {}", icon.label),
                    fingerprint: format!("overlaps {}", icon.label),
                    measured: over,
                    allowed: 0.0,
                    excess: over,
                    sensitive: true,
                    selector,
                },
            );
        }
    }
}

fn unique_text(
    page: &Page,
    model: &Model,
    scope: usize,
    members: &[usize],
    unique: &crate::config::UniqueText,
    out: &mut Out,
) {
    let s = &model.elements[scope];
    if !s.visible {
        return;
    }
    let texts: Vec<(usize, String)> = members
        .iter()
        .filter(|&&i| {
            let e = &model.elements[i];
            e.visible && within(&s.key, &e.key)
        })
        .filter_map(|&i| {
            let text = page
                .doc
                .get_node(model.elements[i].node)
                .map(|n| normalize(&n.text_content()))?;
            (!text.is_empty()).then_some((i, text))
        })
        .collect();
    let innermost: Vec<&(usize, String)> = texts
        .iter()
        .filter(|(i, text)| {
            !texts
                .iter()
                .any(|(j, other)| other == text && inside(&model.elements[*i], &model.elements[*j]))
        })
        .collect();
    let mut first: HashMap<&str, usize> = HashMap::new();
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for (i, text) in &innermost {
        first.entry(text).or_insert(*i);
        *counts.entry(text).or_default() += 1;
    }
    for (i, text) in innermost {
        let original = first[text.as_str()];
        if original == *i {
            continue;
        }
        let count = counts[text.as_str()];
        let shown = &model.elements[original].label;
        out.push(
            Rule::UniqueText,
            &model.elements[*i],
            &unique.target,
            Found {
                subject: format!("same text as {shown}"),
                fingerprint: format!("same text as {shown}"),
                measured: count as f32,
                allowed: 1.0,
                excess: (count - 1) as f32,
                sensitive: false,
                selector: &unique.selector,
            },
        );
    }
}
