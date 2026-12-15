use std::collections::HashMap;

use blitz_dom::node::TextBrush;
use blitz_dom::{BaseDocument, CopyStyleGetters, Node, NodeId};
use parley::{BreakReason, PositionedLayoutItem};
use serde::Serialize;
use style::values::specified::box_::{DisplayInside, DisplayOutside};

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
    /// Some characters have no glyph in the fonts loaded.
    #[serde(skip)]
    pub missing_glyphs: bool,
    /// Wrapping the layout engine does not implement, which it lays out greedily.
    #[serde(skip)]
    pub wrap: Option<Wrap>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WrapStyle {
    Balance,
    Pretty,
}

/// `text-wrap: balance | pretty`, `hyphens: auto` and `line-clamp` on a block.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Wrap {
    pub style: Option<WrapStyle>,
    pub hyphens: bool,
    /// The lines `line-clamp` shows; 1 when its value is not a number.
    pub clamp: Option<usize>,
    /// Lines past the clamp were dropped.
    pub clamped: bool,
}

impl Wrap {
    pub fn is_set(&self) -> bool {
        self.style.is_some() || self.hyphens || self.clamp.is_some()
    }

    /// Chrome breaks the lines elsewhere than greedily.
    pub fn moves_breaks(&self) -> bool {
        self.style.is_some() || self.hyphens
    }

    pub fn reason(&self) -> String {
        let mut out = Vec::new();
        match self.style {
            Some(WrapStyle::Balance) => out.push("text-wrap: balance"),
            Some(WrapStyle::Pretty) => out.push("text-wrap: pretty"),
            None => {}
        }
        if self.hyphens {
            out.push("hyphens: auto");
        }
        if self.clamp.is_some() {
            out.push("line-clamp");
        }
        out.join(", ")
    }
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
    let exact = node.unrounded_layout();
    let rounded = box_.content_box_width();
    // The unrounded box is in its placer's writing mode: trusted only when it agrees.
    let content_width = match exact.content_box_width() {
        w if (w - rounded).abs() <= 1.0 => w,
        _ => rounded,
    };
    let origin = doc
        .get_client_bounding_rect(node.id)
        .map_or((0.0, 0.0), |r| (r.x as f32, r.y as f32));
    let origin = (
        origin.0 + box_.border.left + box_.padding.left,
        origin.1 + box_.border.top + box_.padding.top + layout.block_offset,
    );

    let contents = contents_text(doc, node, layout);
    let mut parts = Vec::new();
    let mut chain = Vec::new();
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
                    let range = run.run().text_range();
                    let text = layout.text.get(range.clone()).unwrap_or("");
                    let (start, end) = (run.offset(), run.offset() + run.advance());
                    split_run(
                        layout,
                        range,
                        (start, end),
                        run.style().brush.id,
                        &contents,
                        &mut parts,
                    );
                    if !text.trim().is_empty() {
                        let font = run.run().font_metrics();
                        for &(brush, (a, b)) in &parts {
                            pieces.push((
                                brush,
                                Rect {
                                    x: origin.0 + a,
                                    y: origin.1 + run.baseline() - font.ascent,
                                    width: b - a,
                                    height: font.ascent + font.descent,
                                },
                            ));
                        }
                        left = left.min(start);
                        right = right.max(end);
                        top = top.min(run.baseline() - font.ascent);
                        bottom = bottom.max(run.baseline() + font.descent);
                    }
                    for &(brush, _) in &parts {
                        ancestors(doc, brush, node.id, &mut chain);
                        for &owner in chain.iter().rev() {
                            if !owners.contains(&owner) {
                                owners.push(owner);
                            }
                        }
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
            text: without_boxes(layout, line.text_range()),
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
        text: without_boxes(layout, 0..layout.text.len()),
        lines,
        missing_glyphs,
        wrap: None,
    })
}

/// The parts of a glyph run each node draws, from `start` to `end` along the
/// line: the engine runs the text of a `display: contents` element into the
/// text around it.
fn split_run(
    layout: &blitz_dom::node::TextLayout,
    range: std::ops::Range<usize>,
    (start, end): (f32, f32),
    brush: NodeId,
    contents: &[(std::ops::Range<usize>, NodeId)],
    out: &mut Vec<(NodeId, (f32, f32))>,
) {
    out.clear();
    if contents.is_empty() {
        out.push((brush, (start, end)));
        return;
    }
    let mut cuts = Vec::new();
    let mut at = range.start;
    for (r, owner) in contents {
        let (s, e) = (r.start.max(range.start), r.end.min(range.end));
        if s >= e {
            continue;
        }
        if s > at {
            cuts.push((at..s, brush));
        }
        cuts.push((s..e, *owner));
        at = e;
    }
    if cuts.is_empty() {
        out.push((brush, (start, end)));
        return;
    }
    if at < range.end {
        cuts.push((at..range.end, brush));
    }
    let edge = |byte: usize, after: bool| {
        let c = parley::Cluster::from_byte_index(&layout.layout, byte)?;
        let x = c.visual_offset()?;
        Some(if after == c.is_rtl() {
            x
        } else {
            x + c.advance()
        })
    };
    out.extend(cuts.into_iter().filter_map(|(r, owner)| {
        let text = layout.text.get(r.clone())?;
        let (last, _) = text.char_indices().last()?;
        let a = edge(r.start, false).unwrap_or(start);
        let b = edge(r.start + last, true).unwrap_or(end);
        let (a, b) = (a.min(b).clamp(start, end), a.max(b).clamp(start, end));
        (!text.trim().is_empty()).then_some((owner, (a, b)))
    }));
}

/// The layout text of each text node whose parent is `display: contents`,
/// with that parent: the engine draws it with the style of the box around
/// it, Chrome with its parent's.
fn contents_text(
    doc: &BaseDocument,
    root: &Node,
    layout: &blitz_dom::node::TextLayout,
) -> Vec<(std::ops::Range<usize>, NodeId)> {
    fn visit(
        doc: &BaseDocument,
        root: NodeId,
        layout: &blitz_dom::node::TextLayout,
        children: &[NodeId],
        out: &mut Vec<(std::ops::Range<usize>, NodeId)>,
    ) {
        for &id in children.iter().rev() {
            let Some(node) = doc.get_node(id) else {
                continue;
            };
            if node.is_text_node() {
                if let Some(parent) = node.parent.filter(|&p| p != root)
                    && doc
                        .get_node(parent)
                        .and_then(|p| p.display_style())
                        .is_some_and(|d| d.is_contents())
                    && let Some(range) = layout.offset_map.layout_range(id)
                {
                    out.push((range, parent));
                }
                continue;
            }
            let Some(display) = node.display_style() else {
                continue;
            };
            if display.is_contents()
                || (display.outside() == DisplayOutside::Inline
                    && display.inside() == DisplayInside::Flow)
            {
                visit(doc, root, layout, &node.children, out);
            }
        }
    }
    let mut out = Vec::new();
    visit(doc, root.id, layout, &root.children, &mut out);
    out.sort_by_key(|(r, _)| r.start);
    out
}

/// The text of `range`, without the characters standing in for inline boxes.
fn without_boxes(layout: &blitz_dom::node::TextLayout, range: std::ops::Range<usize>) -> String {
    let text = layout.text.get(range.clone()).unwrap_or("");
    let mut out = String::with_capacity(text.len());
    out.extend(
        text.char_indices()
            .filter(|&(i, _)| !layout.is_inline_box_char(range.start + i))
            .map(|(_, c)| c),
    );
    out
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

/// The elements from `id` up to `block`, excluded, innermost first.
fn ancestors(doc: &BaseDocument, id: NodeId, block: NodeId, out: &mut Vec<NodeId>) {
    out.clear();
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
}

/// Width of the line's content up to its first break opportunity.
fn first_segment(text: &str, line: &parley::Line<'_, TextBrush>) -> f32 {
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

const FIELD_WIDTH: &str = "--cssdiff-field-width";
const FIELD_LINE: &str = "--cssdiff-field-line-height";
const CARET: f32 = 1.0;

/// The input types Blitz lays out as a single line of editable text.
pub(crate) fn is_text_input(node: &Node) -> bool {
    node.element_data()
        .is_some_and(|d| &*d.name.local == "input")
        && node.attr(blitz_dom::local_name!("type")).is_none_or(|t| {
            ["text", "search", "email", "url", "tel", "password"]
                .iter()
                .any(|k| t.eq_ignore_ascii_case(k))
        })
}

/// Gives text inputs the intrinsic width Chrome does and Blitz lacks: the
/// value (or placeholder) under `field-sizing: content`, else `size` average
/// characters; and Chrome's `line-height: normal`, which Blitz takes as 1.2.
/// Written to custom properties the UA sheet reads, so an author `width` or
/// `line-height` still wins. Returns whether one changed.
pub fn size_fields(page: &mut Page) -> bool {
    let sizing = crate::layout::field_sizing(page);
    let doc = &mut page.doc;
    let mut inputs = Vec::new();
    let mut stack = vec![doc.root_node().id];
    while let Some(id) = stack.pop() {
        let Some(node) = doc.get_node(id) else {
            continue;
        };
        stack.extend(node.children.iter().copied());
        if is_text_input(node) && node.primary_styles().is_some() {
            inputs.push(id);
        }
    }
    let mut changes: Vec<(NodeId, String)> = Vec::new();
    for id in inputs {
        let Some(node) = doc.get_node(id) else {
            continue;
        };
        let attr = |name| node.attr(name).unwrap_or("").to_string();
        let content = sizing.get(&id).is_some_and(|v| v.contains("content"));
        let mut text = attr(blitz_dom::local_name!("value"));
        if text.is_empty() {
            text = attr(blitz_dom::local_name!("placeholder"));
        } else if node
            .attr(blitz_dom::local_name!("type"))
            .is_some_and(|t| t.eq_ignore_ascii_case("password"))
        {
            text = "\u{2022}".repeat(text.chars().count());
        }
        let size = node
            .attr(blitz_dom::local_name!("size"))
            .and_then(|s| s.trim().parse::<u32>().ok())
            .filter(|&s| s > 0)
            .unwrap_or(20) as f32;
        let border_box = node.primary_styles().is_some_and(|s| {
            s.clone_box_sizing() == style::computed_values::box_sizing::T::BorderBox
        });
        let b = node.final_layout();
        let insets = b.padding.left + b.padding.right + b.border.left + b.border.right;
        let style = attr(blitz_dom::local_name!("style"));
        let normal_line = node.primary_styles().is_some_and(|s| {
            use style::values::computed::font::LineHeight;
            match s.clone_line_height() {
                LineHeight::Normal => true,
                LineHeight::Length(v) => written(&style, FIELD_LINE) == Some(v.px()),
                LineHeight::Number(_) => false,
            }
        });
        let mut width = None;
        let mut line = None;
        doc.with_text_input(id, |driver| {
            let styles: Vec<_> = driver
                .editor
                .edit_styles()
                .inner()
                .values()
                .cloned()
                .collect();
            let mut measure = |text: &str| {
                let mut builder = driver
                    .layout_cx
                    .ranged_builder(driver.font_cx, text, 1.0, true);
                for style in &styles {
                    builder.push_default(style.clone());
                }
                let mut layout = builder.build(text);
                layout.break_all_lines(None);
                layout
            };
            let zero = measure("0");
            let run = zero
                .lines()
                .flat_map(|l| l.runs().collect::<Vec<_>>())
                .next();
            line = run
                .as_ref()
                .filter(|_| normal_line)
                .and_then(|run| normal_line_height(run.font(), run.font_size()));
            width = if content && text.is_empty() {
                Some(CARET)
            } else if content {
                Some(measure(&text).full_width())
            } else {
                run.map(|run| average_width(run.font(), run.font_size(), size, zero.full_width()))
            };
        });
        let Some(width) = width else {
            continue;
        };
        let width = width + if border_box { insets } else { 0.0 };
        let kept = style
            .find(FIELD_WIDTH)
            .map_or(style.as_str(), |at| &style[..at])
            .trim_end()
            .trim_end_matches(';');
        let mut ours = format!("{FIELD_WIDTH}: {width:.3}px");
        if let Some(line) = line {
            ours.push_str(&format!("; {FIELD_LINE}: {line}px"));
        }
        let new = if kept.is_empty() {
            ours
        } else {
            format!("{kept}; {ours}")
        };
        if new != style {
            changes.push((id, new));
        }
    }
    if changes.is_empty() {
        return false;
    }
    let qual = blitz_dom::QualName::new(
        None,
        blitz_dom::Namespace::from(""),
        blitz_dom::local_name!("style"),
    );
    let mut mutator = doc.mutate();
    for (id, style) in changes {
        mutator.set_attribute(id, qual.clone(), &style);
    }
    true
}

fn written(style: &str, property: &str) -> Option<f32> {
    let at = style.find(property)? + property.len();
    let value = style[at..].trim_start().strip_prefix(':')?;
    value
        .split(';')
        .next()?
        .trim()
        .strip_suffix("px")?
        .parse()
        .ok()
}

/// Chrome's `line-height: normal` on Linux: the `hhea` ascent, descent and
/// line gap, each rounded to whole pixels.
fn normal_line_height(font: &parley::FontData, font_size: f32) -> Option<f32> {
    let data = font.data.as_ref();
    let head = sfnt_table(data, font.index, b"head")?;
    let hhea = sfnt_table(data, font.index, b"hhea")?;
    let upem = f32::from(be_u16(head, 18)?);
    let px = |v: i16| (f32::from(v) / upem * font_size).abs().round();
    (upem > 0.0).then_some(())?;
    Some(px(be_i16(hhea, 4)?) + px(be_i16(hhea, 6)?) + px(be_i16(hhea, 8)?))
}

/// Chrome's width for `size` characters of the font: from its OS/2 average
/// width and its bounding box, measured against Chrome at 25 sizes of five
/// fonts; from the width of "0" without an OS/2 average.
fn average_width(font: &parley::FontData, font_size: f32, size: f32, zero: f32) -> f32 {
    let data = font.data.as_ref();
    let metrics = (|| {
        let head = sfnt_table(data, font.index, b"head")?;
        let os2 = sfnt_table(data, font.index, b"OS/2")?;
        let upem = f32::from(be_u16(head, 18)?);
        let range = f32::from(be_i16(head, 40)?) - f32::from(be_i16(head, 36)?);
        let avg = f32::from(be_i16(os2, 2)?);
        (avg > 0.0 && upem > 0.0).then(|| (avg / upem * font_size, range / upem * font_size))
    })();
    match metrics {
        Some((avg, range)) => {
            let char_width = avg.max(avg.round());
            (char_width * size + range.round() - char_width).ceil()
        }
        None => (zero * size).ceil(),
    }
}

fn sfnt_table<'a>(data: &'a [u8], index: u32, tag: &[u8; 4]) -> Option<&'a [u8]> {
    let base = if data.get(..4)? == b"ttcf" {
        be_u32(data, 12 + 4 * index as usize)? as usize
    } else {
        0
    };
    let tables = be_u16(data, base + 4)? as usize;
    (0..tables).find_map(|i| {
        let record = base + 12 + 16 * i;
        if data.get(record..record + 4)? != tag {
            return None;
        }
        let offset = be_u32(data, record + 8)? as usize;
        let length = be_u32(data, record + 12)? as usize;
        data.get(offset..offset + length)
    })
}

fn be_u16(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

fn be_i16(data: &[u8], at: usize) -> Option<i16> {
    Some(i16::from_be_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

fn be_u32(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?))
}
