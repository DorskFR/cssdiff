use std::collections::HashMap;

use blitz_dom::{BaseDocument, Node, NodeId};
use parley::{BreakReason, InlineBoxKind, PositionedLayoutItem};
use serde::Serialize;

use style::computed_values::text_wrap_mode::T as TextWrapMode;
use style::properties::ComputedValues;

use crate::geometry::Rect;
use crate::page::Page;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Break {
    None,
    Regular,
    Explicit,
    /// Inside a word: no break opportunity was narrow enough.
    Emergency,
}

#[derive(Debug, Clone, Serialize)]
pub struct Line {
    pub text: String,
    /// Without trailing whitespace, which hangs.
    pub advance: f32,
    pub slack: f32,
    #[serde(skip)]
    pub hanging: f32,
    /// By how much this line's first word failed to fit on the previous line
    /// (negative). Near zero, another engine may keep it there.
    pub pull_margin: Option<f32>,
    pub break_reason: Break,
    #[serde(skip)]
    pub owners: Vec<NodeId>,
    /// Page coordinates of the text's glyphs, advances across and ascent to
    /// descent; inline boxes are left to their own element.
    #[serde(skip)]
    pub ink: Rect,
    #[serde(skip)]
    pub baseline: f32,
    /// The node styling each run of text, and its ink.
    #[serde(skip)]
    pub pieces: Vec<(NodeId, Rect)>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Block {
    #[serde(skip)]
    pub node: NodeId,
    pub key: String,
    pub label: String,
    pub content_width: f32,
    pub text: String,
    pub lines: Vec<Line>,
    /// Why the engine's breaks differ from Chrome's here.
    #[serde(skip)]
    pub unemulated: Option<&'static str>,
    /// Some characters have no glyph in the fonts loaded.
    #[serde(skip)]
    pub missing_glyphs: bool,
}

impl Block {
    /// Parley lays out text with no font as zero-width lines.
    pub fn has_no_font(&self) -> bool {
        !self.text.trim().is_empty() && self.lines.iter().all(|l| l.advance == 0.0)
    }
}

pub fn blocks(page: &Page) -> Vec<Block> {
    let names = page.names();
    let doc = &page.doc;
    let mut out = Vec::new();
    let mut stack = vec![doc.root_node().id];
    while let Some(id) = stack.pop() {
        let Some(node) = doc.get_node(id) else {
            continue;
        };
        let children: Vec<NodeId> = match &*node.layout_children.borrow() {
            Some(children) => children.to_vec(),
            None => node.children.to_vec(),
        };
        if node.element_data().is_some_and(|d| &*d.name.local == "svg") {
            continue;
        }
        stack.extend(children.iter().rev());
        if let Some(block) = block(doc, node, names) {
            out.push(block);
        }
    }
    out
}

fn block(
    doc: &BaseDocument,
    node: &Node,
    names: &HashMap<NodeId, (String, String)>,
) -> Option<Block> {
    let layout = node.element_data()?.inline_layout_data.as_ref()?;
    let (key, label) = name(doc, node, names)?;
    let box_ = node.final_layout();
    let content_width = box_.size.width
        - box_.padding.left
        - box_.padding.right
        - box_.border.left
        - box_.border.right;
    let origin = doc
        .get_client_bounding_rect(node.id)
        .map_or((0.0, 0.0), |r| (r.x as f32, r.y as f32));
    let origin = (
        origin.0 + box_.border.left + box_.padding.left,
        origin.1 + box_.border.top + box_.padding.top,
    );

    let wraps = |s: &ComputedValues| s.clone_text_wrap_mode() == TextWrapMode::Wrap;
    let styles = node.primary_styles();
    let block_wraps = styles.as_ref().is_none_or(|s| wraps(s));
    drop(styles);
    let mut unemulated = None;
    let mut missing_glyphs = false;

    let mut lines: Vec<Line> = Vec::new();
    let mut previous_full_advance = None;
    for line in layout.layout.lines() {
        let metrics = line.metrics();
        let indent = metrics.indent;
        let advance = metrics.advance - metrics.hanging_advance;
        let mut owners = Vec::new();
        let mut pieces = Vec::new();
        let (mut left, mut right) = (f32::INFINITY, f32::NEG_INFINITY);
        let (mut top, mut bottom) = (f32::INFINITY, f32::NEG_INFINITY);
        for item in line.items() {
            match item {
                PositionedLayoutItem::GlyphRun(run) => {
                    missing_glyphs |= run.glyphs().any(|g| g.id == 0);
                    let text = layout.text.get(run.run().text_range()).unwrap_or("");
                    if !text.trim().is_empty() {
                        let font = run.run().font_metrics();
                        let (start, end) = (run.offset(), run.offset() + run.advance());
                        pieces.push((
                            run.style().brush.id,
                            Rect {
                                x: origin.0 + start,
                                y: origin.1 + run.baseline() - font.ascent,
                                width: end - start,
                                height: font.ascent + font.descent,
                            },
                        ));
                        left = left.min(start);
                        right = right.max(end);
                        top = top.min(run.baseline() - font.ascent);
                        bottom = bottom.max(run.baseline() + font.descent);
                    }
                    for owner in ancestors(doc, run.style().brush.id, node.id) {
                        if !owners.contains(&owner) {
                            owners.push(owner);
                        }
                    }
                }
                // Parley takes an inline box's wrap mode from the text before
                // it, so a `nowrap` inline around the box breaks next to it.
                PositionedLayoutItem::InlineBox(b) if b.kind == InlineBoxKind::InFlow => {
                    let parent = doc
                        .get_node(NodeId::from_u64(b.id))
                        .and_then(|n| n.parent)
                        .filter(|&p| p != node.id)
                        .and_then(|p| doc.get_node(p))
                        .and_then(|p| p.primary_styles());
                    if block_wraps && parent.is_some_and(|s| !wraps(&s)) {
                        unemulated = Some("white-space: nowrap around an inline box");
                    }
                }
                PositionedLayoutItem::InlineBox(_) => {}
            }
        }
        if left > right {
            (left, right) = (metrics.offset, metrics.offset);
            (top, bottom) = (metrics.baseline, metrics.baseline);
        } else if metrics.hanging_advance > 0.0 {
            let hangs = right - metrics.hanging_advance;
            right = hangs.max(left);
            for piece in &mut pieces {
                let end = piece.1.right().min(origin.0 + right);
                piece.1.width = (end - piece.1.x).max(0.0);
            }
        }
        let first_segment = first_segment(&layout.text, &line);
        lines.push(Line {
            text: layout.text.get(line.text_range()).unwrap_or("").to_string(),
            advance,
            slack: content_width - indent - advance,
            hanging: metrics.hanging_advance,
            pull_margin: previous_full_advance.map(|(full, previous_indent)| {
                content_width - previous_indent - full - first_segment
            }),
            break_reason: match line.break_reason() {
                BreakReason::None => Break::None,
                BreakReason::Regular => Break::Regular,
                BreakReason::Explicit => Break::Explicit,
                BreakReason::Emergency => Break::Emergency,
            },
            owners,
            ink: Rect {
                x: origin.0 + left,
                y: origin.1 + top,
                width: right - left,
                height: bottom - top,
            },
            baseline: origin.1 + metrics.baseline,
            pieces,
        });
        previous_full_advance = Some((metrics.advance, indent));
    }
    Some(Block {
        node: node.id,
        key,
        label,
        content_width,
        text: layout.text.clone(),
        lines,
        unemulated,
        missing_glyphs,
    })
}

fn name(
    doc: &BaseDocument,
    node: &Node,
    names: &HashMap<NodeId, (String, String)>,
) -> Option<(String, String)> {
    if let Some(name) = names.get(&node.id) {
        return Some(name.clone());
    }
    let parent = doc.get_node(node.layout_parent.get().or(node.parent)?)?;
    let (key, label) = name(doc, parent, names)?;
    let index = parent
        .layout_children
        .borrow()
        .as_ref()?
        .iter()
        .filter(|&&id| doc.get_node(id).is_some_and(Node::is_anonymous))
        .position(|&id| id == node.id)?
        + 1;
    Some((
        format!("{key}/(anonymous)[{index}]"),
        format!("{label} > (anonymous)[{index}]"),
    ))
}

fn ancestors(doc: &BaseDocument, id: NodeId, block: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut current = Some(id);
    while let Some(id) = current {
        if id == block {
            break;
        }
        let Some(node) = doc.get_node(id) else {
            break;
        };
        if node.is_element() {
            out.push(id);
        }
        current = node.parent;
    }
    out.reverse();
    out
}

/// Width of the line's content up to its first break opportunity.
fn first_segment(text: &str, line: &parley::Line<'_, blitz_dom::node::TextBrush>) -> f32 {
    let mut width = 0.0;
    for run in line.runs() {
        for cluster in run.clusters() {
            let Some(c) = text
                .get(cluster.text_range())
                .and_then(|t| t.chars().next())
            else {
                continue;
            };
            if c.is_whitespace() && !matches!(c, '\u{a0}' | '\u{202f}' | '\u{2007}') {
                return width;
            }
            width += cluster.advance();
            if is_cjk(c) {
                return width;
            }
        }
    }
    width
}

pub fn is_cjk(c: char) -> bool {
    matches!(c,
        '\u{1100}'..='\u{11ff}'
        | '\u{2e80}'..='\u{9fff}'
        | '\u{a960}'..='\u{a97f}'
        | '\u{ac00}'..='\u{d7ff}'
        | '\u{f900}'..='\u{faff}'
        | '\u{fe30}'..='\u{fe4f}'
        | '\u{ff00}'..='\u{ffef}'
        | '\u{20000}'..='\u{3134f}')
}
