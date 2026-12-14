use std::collections::HashMap;

use blitz_dom::node::TextBrush;
use blitz_dom::{BaseDocument, Node, NodeId};
use parley::{
    Alignment, AlignmentOptions, BreakReason, InlineBoxKind, PositionedLayoutItem, YieldData,
};
use serde::Serialize;

use style::computed_values::text_wrap_mode::T as TextWrapMode;
use style::properties::ComputedValues;
use style::values::specified::text::{TextAlignKeyword, TextAlignLast};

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
    let rebroken = if block_wraps {
        rebreak_nowrap_boxes(doc, node, &layout.layout)
    } else {
        Rebreak::Unneeded
    };
    let parley_layout = match &rebroken {
        Rebreak::Unneeded => &layout.layout,
        Rebreak::Done(fixed) if fixed.len() == layout.layout.len() => fixed,
        Rebreak::Done(fixed) => {
            unemulated = Some(
                "white-space: nowrap around an inline box, one line more than the layout engine's",
            );
            fixed
        }
        Rebreak::Failed => {
            unemulated = Some("white-space: nowrap around an inline box");
            &layout.layout
        }
    };

    let mut lines: Vec<Line> = Vec::new();
    let mut previous_full_advance = None;
    for line in parley_layout.lines() {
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

type TextLayout = parley::Layout<TextBrush>;

enum Rebreak {
    Unneeded,
    Done(Box<TextLayout>),
    Failed,
}

/// Parley gives an inline box the wrap mode of the text before it, so it
/// breaks inside a `nowrap` run holding a box, or lets the run overflow
/// instead of moving it to the next line. Breaks the lines again with the
/// widths Blitz used, ending each such line before the run.
fn rebreak_nowrap_boxes(doc: &BaseDocument, block: &Node, layout: &TextLayout) -> Rebreak {
    let mut roots: HashMap<NodeId, Option<NodeId>> = HashMap::new();
    let mut root_of = |id: NodeId| {
        *roots
            .entry(id)
            .or_insert_with(|| nowrap_root(doc, id, block.id))
    };
    let parent = |id: u64| doc.get_node(NodeId::from_u64(id)).and_then(|n| n.parent);
    let boxed: Vec<NodeId> = layout
        .inline_boxes()
        .filter(|b| b.kind == InlineBoxKind::InFlow)
        .filter_map(|b| root_of(parent(b.id)?))
        .collect();
    if boxed.is_empty() {
        return Rebreak::Unneeded;
    }
    if layout
        .inline_boxes()
        .any(|b| b.kind == InlineBoxKind::CustomOutOfFlow)
    {
        return Rebreak::Failed;
    }
    let mut item_root = |item: &PositionedLayoutItem<'_, TextBrush>| match item {
        PositionedLayoutItem::GlyphRun(run) => (root_of(run.style().brush.id), run.advance()),
        PositionedLayoutItem::InlineBox(b) => (parent(b.id).and_then(&mut root_of), b.width),
    };
    let mut misbroken = |layout: &TextLayout| -> Option<(usize, f32)> {
        let lines: Vec<Vec<(Option<NodeId>, f32)>> = layout
            .lines()
            .map(|line| {
                line.items()
                    .filter(|i| {
                        !matches!(i, PositionedLayoutItem::InlineBox(b) if b.kind != InlineBoxKind::InFlow)
                    })
                    .map(|i| item_root(&i))
                    .collect()
            })
            .collect();
        for (i, (line, items)) in layout.lines().zip(&lines).enumerate() {
            let m = line.metrics();
            let room = m.inline_max_coord - m.inline_min_coord - m.indent;
            let mut hanging = m.hanging_advance + 0.01;
            let mut ink = items.as_slice();
            while let Some((item, rest)) = ink.split_last()
                && item.1 <= hanging
            {
                hanging -= item.1;
                ink = rest;
            }
            let last = ink.last().and_then(|item| item.0);
            let Some(root) = last.filter(|r| boxed.contains(r)) else {
                continue;
            };
            let split = lines
                .get(i + 1)
                .and_then(|next| next.first())
                .map(|item| item.0)
                == Some(last);
            let overflows = m.advance - m.hanging_advance > room + 0.01;
            let before: f32 = items
                .iter()
                .take_while(|item| item.0 != Some(root))
                .map(|item| item.1)
                .sum();
            if split || (overflows && before > 0.0) {
                return Some((i, before));
            }
        }
        None
    };

    let widths: Vec<(f32, f32)> = layout
        .lines()
        .map(|l| (l.metrics().inline_min_coord, l.metrics().inline_max_coord))
        .collect();
    let Some(&(_, width)) = widths.first().map(|(min, max)| (*min, max - min)).as_ref() else {
        return Rebreak::Unneeded;
    };
    if widths
        .iter()
        .any(|(min, max)| *min != 0.0 || (max - min - width).abs() > 0.01)
    {
        return Rebreak::Failed;
    }
    let top = layout
        .lines()
        .next()
        .map_or(0.0, |l| l.metrics().block_min_coord);
    let align = alignment(block);
    let mut limits: Vec<Option<f32>> = Vec::new();
    let replay = rebreak(layout, width, top, &limits, align);
    let ranges = |l: &TextLayout| l.lines().map(|l| l.text_range()).collect::<Vec<_>>();
    if ranges(&replay) != ranges(layout) {
        return Rebreak::Failed;
    }
    let mut current: Option<TextLayout> = None;
    for _ in 0..=layout.len() {
        let Some((line, before)) = misbroken(current.as_ref().unwrap_or(layout)) else {
            return current.map_or(Rebreak::Unneeded, |l| Rebreak::Done(Box::new(l)));
        };
        if before <= 0.0 || limits.get(line).copied().flatten().is_some() {
            return Rebreak::Failed;
        }
        if limits.len() <= line {
            limits.resize(line + 1, None);
        }
        let indent = current
            .as_ref()
            .unwrap_or(layout)
            .get(line)
            .map_or(0.0, |l| l.metrics().indent);
        limits[line] = Some(indent + before + 0.01);
        current = Some(rebreak(layout, width, top, &limits, align));
    }
    Rebreak::Failed
}

fn rebreak(
    layout: &TextLayout,
    width: f32,
    top: f32,
    limits: &[Option<f32>],
    (align, last_line): (Alignment, Option<Alignment>),
) -> TextLayout {
    let limit = |i: usize| limits.get(i).copied().flatten().unwrap_or(width);
    let mut out = layout.clone();
    let mut breaker = out.break_lines();
    let state = breaker.state_mut();
    state.set_layout_max_advance(width);
    state.set_line_max_advance(limit(0));
    state.set_line_x(0.0);
    state.set_line_y(top as f64);
    let mut line = 0;
    while let Some(event) = breaker.break_next() {
        if let YieldData::LineBreak(_) = event {
            line += 1;
            let state = breaker.state_mut();
            state.set_line_x(0.0);
            state.set_line_max_advance(limit(line));
        }
    }
    breaker.finish();
    out.align(
        align,
        AlignmentOptions {
            align_when_overflowing: false,
            last_line_alignment: last_line,
        },
    );
    out
}

fn alignment(block: &Node) -> (Alignment, Option<Alignment>) {
    let Some(styles) = block.primary_styles() else {
        return (Alignment::Start, None);
    };
    let align = match styles.clone_text_align() {
        TextAlignKeyword::Start => Alignment::Start,
        TextAlignKeyword::End => Alignment::End,
        TextAlignKeyword::Left | TextAlignKeyword::MozLeft => Alignment::Left,
        TextAlignKeyword::Right | TextAlignKeyword::MozRight => Alignment::Right,
        TextAlignKeyword::Center | TextAlignKeyword::MozCenter => Alignment::Center,
        TextAlignKeyword::Justify => Alignment::Justify,
    };
    let last = match styles.clone_text_align_last() {
        TextAlignLast::Auto => None,
        TextAlignLast::Start => Some(Alignment::Start),
        TextAlignLast::End => Some(Alignment::End),
        TextAlignLast::Left => Some(Alignment::Left),
        TextAlignLast::Right => Some(Alignment::Right),
        TextAlignLast::Center => Some(Alignment::Center),
        TextAlignLast::Justify => Some(Alignment::Justify),
    };
    (align, last)
}

/// The outermost `nowrap` inline holding `id` without a wrapping inline in
/// between, below `block`.
fn nowrap_root(doc: &BaseDocument, id: NodeId, block: NodeId) -> Option<NodeId> {
    let mut root = None;
    let mut current = id;
    while current != block {
        let node = doc.get_node(current)?;
        if node.is_element() {
            if node
                .primary_styles()
                .is_some_and(|s| s.clone_text_wrap_mode() == TextWrapMode::Wrap)
            {
                break;
            }
            root = Some(current);
        }
        current = node.parent?;
    }
    root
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
/// characters. Written to a custom property the UA sheet reads, so an author
/// `width` still wins. Returns whether a width changed.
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
        let mut width = None;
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
            width = if content && text.is_empty() {
                Some(CARET)
            } else if content {
                Some(measure(&text).full_width())
            } else {
                let zero = measure("0");
                zero.lines()
                    .flat_map(|l| l.runs().collect::<Vec<_>>())
                    .next()
                    .map(|run| average_width(run.font(), run.font_size(), size, zero.full_width()))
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
        let ours = format!("{FIELD_WIDTH}: {width:.3}px");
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
