use std::collections::{HashMap, HashSet};

use blitz_dom::{CopyStyleGetters, NodeId, local_name};
use style::computed_values::overflow_x::T as Overflow;
use style::computed_values::position::T as Position;
use style::computed_values::visibility::T as Visibility;
use style::properties::{ComputedValues, LonghandId, PropertyDeclarationId};
use style::values::computed::Image;

use crate::config::{Constraints, DEFAULT_COMPOSITE};
use crate::layout::{Detail, Hit, Options, Rule, Severity, in_code, normalize};
use crate::lines::{Block, is_cjk};
use crate::page::{Page, Size};

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }

    pub fn intersect(&self, other: &Rect) -> Option<Rect> {
        let (x, y) = (self.x.max(other.x), self.y.max(other.y));
        let (right, bottom) = (
            self.right().min(other.right()),
            self.bottom().min(other.bottom()),
        );
        (right > x && bottom > y).then_some(Rect {
            x,
            y,
            width: right - x,
            height: bottom - y,
        })
    }

    pub(crate) fn union(&self, other: &Rect) -> Rect {
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        Rect {
            x,
            y,
            width: self.right().max(other.right()) - x,
            height: self.bottom().max(other.bottom()) - y,
        }
    }

    fn overlaps_x(&self, other: &Rect) -> bool {
        self.x < other.right() && other.x < self.right()
    }

    fn center(&self) -> (f32, f32) {
        (self.x + self.width / 2.0, self.y + self.height / 2.0)
    }

    fn distance_to(&self, (x, y): (f32, f32)) -> f32 {
        let dx = (self.x - x).max(0.0).max(x - self.right());
        let dy = (self.y - y).max(0.0).max(y - self.bottom());
        dx.hypot(dy)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Target,
    Media,
    Other,
}

pub(crate) struct Element {
    pub(crate) node: NodeId,
    pub(crate) key: String,
    pub(crate) label: String,
    pub(crate) tag: String,
    pub(crate) rect: Rect,
    /// Where a pointer lands on the element: its border box and the visible
    /// parts of `::before`/`::after` boxes that take pointer events.
    pub(crate) hit: Rect,
    pub(crate) kind: Kind,
    /// `pointer-events` other than `none` and not inert: a pointer can land on it.
    pub(crate) pointer: bool,
    pub(crate) inert: bool,
    /// Has a background, border or shadow: its edges are seen.
    pub(crate) panel: bool,
    pub(crate) visible: bool,
    /// Visible, or scrolled out of sight inside a scroll container.
    pub(crate) reachable: bool,
    /// Not `visibility: hidden` or transparent.
    pub(crate) painted: bool,
    /// `position: absolute | fixed`, itself or an ancestor: drawn over the flow on purpose.
    pub(crate) layered: bool,
    /// `position: absolute | fixed` itself: out of its parent's flow.
    pub(crate) positioned: bool,
    /// `position` other than `static`: absolute descendants are placed in it.
    pub(crate) placed: bool,
    /// Where the element can be seen through the scroll containers and clips around it.
    pub(crate) frame: Option<Rect>,
    pub(crate) in_table: bool,
    pub(crate) inline: bool,
    pub(crate) content_clip: Option<Rect>,
    /// Where `overflow: hidden | clip`, `clip` and `clip-path` cut the content,
    /// and the innermost box doing it.
    pub(crate) hard_clip: Option<(Rect, usize)>,
    pub(crate) parent: Option<usize>,
    pub(crate) padding: [f32; 4],
    /// `overflow` other than `visible`: a scroll container.
    pub(crate) scrolls: bool,
}

impl Element {
    /// The part of the hit area a pointer can reach: not scrolled or clipped away.
    fn seen_hit(&self) -> Option<Rect> {
        match self.frame {
            Some(f) => self.hit.intersect(&f),
            None => Some(self.hit),
        }
    }

    fn is_button_like(&self) -> bool {
        self.kind == Kind::Target
            && !self.inline
            && match self.tag.as_str() {
                "button" | "select" | "input" => true,
                "textarea" => false,
                _ => self.panel,
            }
    }
}

pub(crate) fn within(outer: &str, inner: &str) -> bool {
    inner
        .strip_prefix(outer)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

pub(crate) fn related(a: &str, b: &str) -> bool {
    within(a, b) || within(b, a)
}

pub(crate) struct Model<'a> {
    pub(crate) elements: Vec<Element>,
    pub(crate) index: HashMap<NodeId, usize>,
    blocks: Vec<(&'a Block, usize)>,
}

/// Where a block's text can be seen.
pub(crate) struct View {
    /// Right edge of the innermost `overflow: hidden | clip` box: text past it is cut.
    pub cut: Option<f32>,
}

const TARGET_ROLES: [&str; 9] = [
    "button", "link", "tab", "checkbox", "radio", "switch", "menuitem", "option", "slider",
];

fn value(styles: &ComputedValues, id: LonghandId) -> String {
    styles.computed_value_to_string(PropertyDeclarationId::Longhand(id))
}

fn is_target(page: &Page, id: NodeId, tag: &str) -> bool {
    let Some(node) = page.doc.get_node(id) else {
        return false;
    };
    let attr = |name| node.attr(name);
    match tag {
        "a" => attr(local_name!("href")).is_some(),
        "button" | "select" | "textarea" | "summary" => true,
        "input" => attr(local_name!("type")).is_none_or(|t| !t.eq_ignore_ascii_case("hidden")),
        _ => attr(local_name!("role")).is_some_and(|r| TARGET_ROLES.contains(&r)),
    }
}

const FAR: f32 = 1.0e7;

fn hit_area(page: &Page, id: NodeId, rect: Rect, clip: Option<Rect>) -> Rect {
    let Some(node) = page.doc.get_node(id) else {
        return rect;
    };
    [node.before(), node.after()]
        .into_iter()
        .flatten()
        .filter_map(|pseudo| {
            let styles = page.doc.get_node(pseudo)?.primary_styles()?;
            if styles.get_box().display.is_none()
                || styles.clone_visibility() != Visibility::Visible
                || value(&styles, LonghandId::PointerEvents) == "none"
            {
                return None;
            }
            let r = page.doc.get_client_bounding_rect(pseudo)?;
            let r = Rect {
                x: r.x as f32,
                y: r.y as f32,
                width: r.width as f32,
                height: r.height as f32,
            };
            let r = match clip {
                Some(c) => r.intersect(&c)?,
                None => r,
            };
            (r.width >= 1.0 && r.height >= 1.0).then_some(r)
        })
        .fold(rect, |area, r| area.union(&r))
}

fn narrow(clip: Option<(Rect, usize)>, cut: Rect) -> Rect {
    match clip {
        Some((c, _)) => c.intersect(&cut).unwrap_or_default(),
        None => cut,
    }
}

/// What `clip` (on positioned boxes) and `clip-path` leave of the border box.
/// Shapes other than `inset()` are taken as the whole box.
fn clip_region(styles: &ComputedValues, rect: Rect) -> Option<Rect> {
    let mut region: Option<Rect> = None;
    let mut cut = |r: Rect| {
        region = Some(match region {
            Some(c) => c.intersect(&r).unwrap_or_default(),
            None => r,
        });
    };
    if matches!(
        *styles.get_box().get_position(),
        Position::Absolute | Position::Fixed
    ) {
        let clip = value(styles, LonghandId::Clip);
        if let Some(args) = clip.strip_prefix("rect(").and_then(|r| r.strip_suffix(')')) {
            let sides: Vec<Option<f32>> = args
                .split([',', ' '])
                .filter(|a| !a.is_empty())
                .map(|a| a.strip_suffix("px").and_then(|n| n.parse().ok()))
                .collect();
            if let [top, right, bottom, left] = sides[..] {
                let (x, y) = (rect.x + left.unwrap_or(0.0), rect.y + top.unwrap_or(0.0));
                cut(Rect {
                    x,
                    y,
                    width: (rect.x + right.unwrap_or(rect.width) - x).max(0.0),
                    height: (rect.y + bottom.unwrap_or(rect.height) - y).max(0.0),
                });
            }
        }
    }
    let path = value(styles, LonghandId::ClipPath);
    if path != "none" {
        cut(inset(&path, rect).unwrap_or(rect));
    }
    region
}

fn inset(path: &str, rect: Rect) -> Option<Rect> {
    let args = path.strip_prefix("inset(")?.strip_suffix(')')?;
    let args = args.split(" round ").next()?;
    let lengths: Vec<&str> = args.split_whitespace().collect();
    let resolve = |v: &str, base: f32| -> Option<f32> {
        match v.strip_suffix('%') {
            Some(p) => p.parse::<f32>().ok().map(|p| p / 100.0 * base),
            None => v.strip_suffix("px").unwrap_or(v).parse().ok(),
        }
    };
    let [top, right, bottom, left] = match lengths[..] {
        [a] => [a, a, a, a],
        [a, b] => [a, b, a, b],
        [a, b, c] => [a, b, c, b],
        [a, b, c, d] => [a, b, c, d],
        _ => return None,
    };
    let (top, bottom) = (resolve(top, rect.height)?, resolve(bottom, rect.height)?);
    let (left, right) = (resolve(left, rect.width)?, resolve(right, rect.width)?);
    Some(Rect {
        x: rect.x + left,
        y: rect.y + top,
        width: (rect.width - left - right).max(0.0),
        height: (rect.height - top - bottom).max(0.0),
    })
}

pub(crate) fn has_panel(styles: &ComputedValues) -> bool {
    let background = styles.get_background();
    let border = styles.get_border();
    styles.resolve_color(&background.background_color).alpha > 0.0
        || background
            .background_image
            .0
            .iter()
            .any(|i| !matches!(i, Image::None))
        || !styles.get_effects().box_shadow.0.is_empty()
        || [
            (border.border_top_style, &border.border_top_width),
            (border.border_right_style, &border.border_right_width),
            (border.border_bottom_style, &border.border_bottom_width),
            (border.border_left_style, &border.border_left_width),
        ]
        .into_iter()
        .any(|(style, width)| !style.none_or_hidden() && width.0.0 != 0)
}

#[derive(Clone, Copy)]
struct Inherited {
    clip: Option<Rect>,
    hard_clip: Option<(Rect, usize)>,
    transparent: bool,
    layered: bool,
    in_table: bool,
    inert: bool,
    parent: Option<usize>,
}

impl<'a> Model<'a> {
    pub(crate) fn new(page: &Page, size: Size, blocks: &[&'a Block]) -> Model<'a> {
        let names = page.names();
        let mut model = Model {
            elements: Vec::new(),
            index: HashMap::new(),
            blocks: Vec::new(),
        };
        let root = Inherited {
            clip: None,
            hard_clip: None,
            transparent: false,
            layered: false,
            in_table: false,
            inert: false,
            parent: None,
        };
        model.walk(page, size, names, page.doc.root_node().id, root);
        for &block in blocks {
            let mut current = Some(block.node);
            while let Some(id) = current {
                if let Some(&i) = model.index.get(&id) {
                    model.blocks.push((block, i));
                    break;
                }
                current = page.doc.get_node(id).and_then(|n| n.parent);
            }
        }
        model
    }

    fn walk(
        &mut self,
        page: &Page,
        size: Size,
        names: &HashMap<NodeId, (String, String)>,
        id: NodeId,
        state: Inherited,
    ) {
        let doc = &page.doc;
        let Some(node) = doc.get_node(id) else {
            return;
        };
        let mut state = state;
        if let (Some(data), Some((key, label))) = (node.element_data(), names.get(&id)) {
            let Some(styles) = node.primary_styles() else {
                return;
            };
            if styles.get_box().display.is_none() {
                return;
            }
            let tag = data.name.local.to_string();
            let inert = state.inert || node.attr(local_name!("inert")).is_some();
            let rect = doc
                .get_client_bounding_rect(id)
                .map_or(Rect::default(), |r| Rect {
                    x: r.x as f32,
                    y: r.y as f32,
                    width: r.width as f32,
                    height: r.height as f32,
                });
            let transparent = state.transparent || styles.get_effects().opacity == 0.0;
            let positioned = matches!(
                *styles.get_box().get_position(),
                Position::Absolute | Position::Fixed
            );
            let placed = *styles.get_box().get_position() != Position::Static;
            let layered = state.layered || positioned;
            let own_clip = clip_region(&styles, rect);
            let clip = match (state.clip, own_clip) {
                (Some(a), Some(b)) => Some(a.intersect(&b).unwrap_or_default()),
                (a, b) => a.or(b),
            };
            let shown = clip.map_or(Some(rect), |c| rect.intersect(&c));
            let hard = match (state.hard_clip, own_clip) {
                (Some((c, _)), Some(o)) => Some(c.intersect(&o).unwrap_or_default()),
                (c, o) => c.map(|(c, _)| c).or(o),
            };
            let drawn = styles.clone_visibility() == Visibility::Visible
                && !transparent
                && rect.width >= 1.0
                && rect.height >= 1.0;
            let reachable = drawn
                && hard
                    .map_or(Some(rect), |c| rect.intersect(&c))
                    .is_some_and(|r| r.right() > 0.0 && r.bottom() > 0.0);
            let visible = drawn
                && shown.is_some_and(|r| {
                    r.right() > 0.0 && r.x < size.width as f32 && r.bottom() > 0.0
                });
            let layout = node.final_layout();
            let kind = if is_target(page, id, &tag) {
                Kind::Target
            } else if matches!(
                tag.as_str(),
                "img" | "svg" | "video" | "canvas" | "iframe" | "object" | "embed"
            ) {
                Kind::Media
            } else {
                Kind::Other
            };
            let index = self.elements.len();
            let mut content_clip = clip;
            let mut hard_clip = state.hard_clip;
            let mut inner_clip = state.hard_clip;
            let (ox, oy) = (styles.clone_overflow_x(), styles.clone_overflow_y());
            if (ox != Overflow::Visible || oy != Overflow::Visible)
                && !matches!(tag.as_str(), "html" | "body")
            {
                let scrolls = |o| matches!(o, Overflow::Auto | Overflow::Scroll);
                if let Some((c, _)) = inner_clip.as_mut() {
                    if scrolls(ox) {
                        (c.x, c.width) = (-FAR, 2.0 * FAR);
                    }
                    if scrolls(oy) {
                        (c.y, c.height) = (-FAR, 2.0 * FAR);
                    }
                }
                let padding_box = Rect {
                    x: rect.x + layout.border.left,
                    y: rect.y + layout.border.top,
                    width: rect.width - layout.border.left - layout.border.right,
                    height: rect.height - layout.border.top - layout.border.bottom,
                };
                content_clip = Some(match content_clip {
                    Some(c) => c.intersect(&padding_box).unwrap_or_default(),
                    None => padding_box,
                });
                let hard = |o| matches!(o, Overflow::Hidden | Overflow::Clip);
                if hard(ox) || hard(oy) {
                    let mut cut = padding_box;
                    if !hard(ox) {
                        (cut.x, cut.width) = (-FAR, 2.0 * FAR);
                    }
                    if !hard(oy) {
                        (cut.y, cut.height) = (-FAR, 2.0 * FAR);
                    }
                    hard_clip = Some((narrow(hard_clip, cut), index));
                    inner_clip = Some((narrow(inner_clip, cut), index));
                }
            }
            if let Some(c) = own_clip {
                hard_clip = Some((narrow(hard_clip, c), index));
                inner_clip = Some((narrow(inner_clip, c), index));
            }
            let hit = if kind == Kind::Target {
                hit_area(page, id, rect, content_clip)
            } else {
                rect
            };
            self.elements.push(Element {
                node: id,
                key: key.clone(),
                label: label.clone(),
                rect,
                hit,
                kind,
                pointer: !inert && value(&styles, LonghandId::PointerEvents) != "none",
                inert,
                panel: has_panel(&styles),
                visible,
                reachable,
                painted: styles.clone_visibility() == Visibility::Visible && !transparent,
                layered,
                positioned,
                placed,
                frame: clip,
                in_table: state.in_table,
                inline: node.inline_fragment_boxes().is_some(),
                content_clip,
                hard_clip,
                parent: state.parent,
                padding: [
                    layout.padding.top,
                    layout.padding.right,
                    layout.padding.bottom,
                    layout.padding.left,
                ],
                scrolls: ox != Overflow::Visible || oy != Overflow::Visible,
                tag,
            });
            self.index.insert(id, index);
            state = Inherited {
                clip: content_clip,
                hard_clip: inner_clip,
                transparent,
                layered,
                in_table: state.in_table || self.elements[index].tag == "table",
                inert,
                parent: Some(index),
            };
        }
        for &child in node.children.iter() {
            self.walk(page, size, names, child, state);
        }
    }

    fn element(&self, i: usize) -> &Element {
        &self.elements[i]
    }

    /// `None` when none of the block's text can be seen: it is invisible, cut
    /// away by a clip, or pushed left of or above the page.
    pub(crate) fn view(&self, block: &Block) -> Option<View> {
        let &(_, i) = self.blocks.iter().find(|(b, _)| b.node == block.node)?;
        let e = self.element(i);
        if !e.painted {
            return None;
        }
        // Scrolling reaches everything right of and below the page's origin.
        let page = Rect {
            x: 0.0,
            y: 0.0,
            width: FAR,
            height: FAR,
        };
        let area = match e.hard_clip {
            Some((c, _)) => c.intersect(&page)?,
            None => page,
        };
        let inked: Vec<Rect> = block
            .lines
            .iter()
            .filter(|l| l.ink.width > 0.5)
            .map(|l| l.ink)
            .collect();
        let seen = inked.is_empty()
            || inked.iter().any(|ink| {
                ink.intersect(&area)
                    .is_some_and(|r| r.width > 1.0 && r.height > 1.0)
            });
        seen.then(|| View {
            cut: e
                .hard_clip
                .map(|(c, _)| c.right())
                .filter(|&r| r < FAR / 2.0),
        })
    }

    pub(crate) fn blocks(&self) -> &[(&'a Block, usize)] {
        &self.blocks
    }

    pub(crate) fn keep_blocks(&mut self, keep: impl Fn(&Block) -> bool) {
        self.blocks.retain(|(b, _)| keep(b));
    }

    /// Blocks drawn in the flow, with the element that holds them.
    fn flow_blocks(&self) -> impl Iterator<Item = (&'a Block, &Element)> + '_ {
        self.blocks.iter().filter_map(|&(b, i)| {
            let e = &self.elements[i];
            (e.visible && !e.layered && !e.in_table).then_some((b, e))
        })
    }

    fn flow_elements(&self) -> impl Iterator<Item = (usize, &Element)> + '_ {
        self.elements
            .iter()
            .enumerate()
            .filter(|(_, e)| e.visible && !e.layered && !e.in_table)
    }
}

struct Hits<'o> {
    options: &'o Options,
    out: Vec<Hit>,
}

impl Hits<'_> {
    /// `sensitive`: the margin depends on text metrics, so another engine may
    /// land on the other side of it.
    fn push(
        &mut self,
        rule: Rule,
        (key, label): (&str, &str),
        subject: String,
        margin: Option<f32>,
        sensitive: bool,
    ) -> Option<&mut Hit> {
        if !self.options.rules.contains(&rule) {
            return None;
        }
        let severity = if sensitive && margin.is_some_and(|m| m > -self.options.tolerance) {
            Severity::Uncertain
        } else {
            rule.severity()
        };
        self.out.push(Hit {
            rule,
            severity,
            key: key.to_string(),
            label: label.to_string(),
            subject,
            margin,
            detail: Detail::default(),
        });
        self.out.last_mut()
    }
}

/// Every visible target's hit area at the resolved `size`, for benchmarks:
/// `(path, area)`.
pub fn hit_areas(page: &Page, size: Size) -> Vec<(String, Rect)> {
    Model::new(page, size, &[])
        .elements
        .into_iter()
        .filter(|e| e.kind == Kind::Target && e.visible)
        .filter_map(|e| {
            let hit = e.seen_hit()?;
            Some((e.key, hit))
        })
        .collect()
}

/// A box with `position: absolute | fixed` between `inner` and `outer`, or
/// `inner` itself: it takes no room in `outer`'s flow.
pub(crate) fn out_of_flow(model: &Model, outer: usize, inner: usize) -> bool {
    let mut current = Some(inner);
    while let Some(i) = current.filter(|&i| i != outer) {
        if model.elements[i].positioned {
            return true;
        }
        current = model.elements[i].parent;
    }
    false
}

pub(crate) fn hits(page: &Page, model: &Model, options: &Options) -> Vec<Hit> {
    if !options.rules.iter().any(|r| r.is_geometric()) {
        return Vec::new();
    }
    let mut hits = Hits {
        options,
        out: Vec::new(),
    };
    overlap(page, model, &mut hits);
    clipped(page, model, &mut hits);
    tap_targets(page, model, &mut hits);
    rows(page, model, &mut hits);
    near_align(page, model, &mut hits);
    uneven_gaps(page, model, &mut hits);
    asym_padding(model, &mut hits);
    group_spacing(model, &mut hits);
    line_length(page, model, &mut hits);
    hits.out
        .extend(crate::constraints::hits(page, model, options));
    hits.out
}

/// Something drawn: a line of text, a control, a picture or a panel.
struct Shape<'m> {
    rect: Rect,
    /// The part of `rect` drawn whichever break opportunities the line's
    /// wrapping takes; `None` when that is unknown.
    certain: Option<Rect>,
    key: &'m str,
    label: &'m str,
    order: usize,
}

fn shapes<'m>(page: &Page, model: &'m Model) -> Vec<Shape<'m>> {
    let mut out = Vec::new();
    for &(block, i) in &model.blocks {
        let e = model.element(i);
        if !e.visible || e.layered || e.in_table || e.inert {
            continue;
        }
        let anchor = block
            .wrap
            .filter(|w| w.moves_breaks())
            .map(|w| (!w.hyphens).then(|| anchor(page, block.node)).flatten());
        for line in &block.lines {
            if line.ink.width < 0.5 {
                continue;
            }
            let rect = match e.content_clip {
                Some(c) => match line.ink.intersect(&c) {
                    Some(r) => r,
                    None => continue,
                },
                None => line.ink,
            };
            let certain = match anchor {
                None => Some(rect),
                Some(None) => None,
                Some(Some(at)) => rect.intersect(&Rect {
                    x: (line.ink.x + at * line.ink.width - 0.5)
                        .clamp(line.ink.x, line.ink.right() - 1.0),
                    y: rect.y,
                    width: 1.0,
                    height: rect.height,
                }),
            };
            out.push(Shape {
                rect,
                certain,
                key: &block.key,
                label: &block.label,
                order: i,
            });
        }
    }
    for (i, e) in model.flow_elements() {
        if e.inline || e.inert || !(e.kind != Kind::Other || e.panel) {
            continue;
        }
        let rect = match e.parent.and_then(|p| model.element(p).content_clip) {
            Some(c) => match e.rect.intersect(&c) {
                Some(r) => r,
                None => continue,
            },
            None => e.rect,
        };
        out.push(Shape {
            rect,
            certain: Some(rect),
            key: &e.key,
            label: &e.label,
            order: i,
        });
    }
    out
}

/// Where along a line of `node` its ink is whichever breaks are taken: 0 at
/// its start edge, 0.5 in its middle, 1 at its end edge.
fn anchor(page: &Page, node: NodeId) -> Option<f32> {
    let styles = page.doc.get_node(node)?.primary_styles()?;
    let rtl = value(&styles, LonghandId::Direction) == "rtl";
    let start = if rtl { 1.0 } else { 0.0 };
    match value(&styles, LonghandId::TextAlign).as_str() {
        "left" | "-webkit-left" => Some(0.0),
        "right" | "-webkit-right" => Some(1.0),
        "center" | "-webkit-center" => Some(0.5),
        "start" | "justify" => Some(start),
        "end" => Some(1.0 - start),
        _ => None,
    }
}

fn overlap(page: &Page, model: &Model, hits: &mut Hits) {
    let mut shapes = shapes(page, model);
    shapes.sort_by(|a, b| a.rect.x.total_cmp(&b.rect.x));
    let mut seen: HashSet<(&str, &str)> = HashSet::new();
    for (i, a) in shapes.iter().enumerate() {
        for b in &shapes[i + 1..] {
            if b.rect.x >= a.rect.right() {
                break;
            }
            if related(a.key, b.key) {
                continue;
            }
            let Some(common) = a.rect.intersect(&b.rect) else {
                continue;
            };
            if common.width <= 0.5 || common.height <= 0.5 {
                continue;
            }
            let (first, later) = if a.order <= b.order { (a, b) } else { (b, a) };
            if !seen.insert((later.key, first.key)) {
                continue;
            }
            let certain = a
                .certain
                .zip(b.certain)
                .and_then(|(x, y)| x.intersect(&y))
                .is_some_and(|r| r.width > 0.0 && r.height > 0.5);
            if let Some(h) = hits.push(
                Rule::Overlap,
                (later.key, later.label),
                format!("overlaps {}", first.label),
                Some(-common.width.min(common.height)),
                true,
            ) && !certain
            {
                h.severity = Severity::Uncertain;
            }
        }
    }
}

fn clipped(page: &Page, model: &Model, hits: &mut Hits) {
    let mut done: HashSet<&str> = HashSet::new();
    for &(block, i) in &model.blocks {
        let e = model.element(i);
        if !e.visible || e.in_table || done.contains(block.key.as_str()) {
            continue;
        }
        let Some((clip, clipper)) = e.hard_clip else {
            continue;
        };
        let c = model.element(clipper);
        if c.rect.width <= 2.0 || c.rect.height <= 2.0 || intentional_cut(page, model, i, clipper) {
            continue;
        }
        let (mut cut, mut certain) = (f32::NEG_INFINITY, f32::NEG_INFINITY);
        let moved = block.wrap.is_some_and(|w| w.moves_breaks());
        let hyphens = block.wrap.is_some_and(|w| w.hyphens);
        for l in block.lines.iter().filter(|l| l.ink.width > 0.5) {
            let across = (clip.x - l.ink.x).max(l.ink.right() - clip.right());
            let down = (clip.y - l.ink.y).max(l.ink.bottom() - clip.bottom());
            cut = cut.max(across).max(down);
            if !hyphens {
                certain = certain.max(down);
                if !moved || l.slack < -0.5 {
                    certain = certain.max(across);
                }
            }
        }
        if cut > 0.5 {
            done.insert(&block.key);
            if let Some(h) = hits.push(
                Rule::Clipped,
                (&block.key, &block.label),
                format!("cut off by {}", c.label),
                Some(-cut),
                true,
            ) && certain <= 0.5
            {
                h.severity = Severity::Uncertain;
            }
        }
    }
}

/// Truncation the author asked for: an ellipsis, or a clip that hides on purpose.
pub(crate) fn intentional_cut(page: &Page, model: &Model, element: usize, clipper: usize) -> bool {
    let mut current = Some(element);
    while let Some(i) = current {
        let e = model.element(i);
        if let Some(styles) = page.doc.get_node(e.node).and_then(|n| n.primary_styles())
            && (value(&styles, LonghandId::TextOverflow) != "clip"
                || value(&styles, LonghandId::Clip) != "auto"
                || value(&styles, LonghandId::ClipPath) != "none")
        {
            return true;
        }
        if i == clipper {
            break;
        }
        current = e.parent;
    }
    false
}

/// WCAG 2.5.8; larger sizes (2.5.5, platform guidelines) are advice.
const WCAG_MINIMUM: f32 = 24.0;

fn small_for(e: &Element, size: f32) -> bool {
    e.hit.width < size || e.hit.height < size
}

fn tap_targets(page: &Page, model: &Model, hits: &mut Hits) {
    let size = hits.options.tap_size;
    let targets: Vec<&Element> = model
        .elements
        .iter()
        .filter(|e| e.kind == Kind::Target && e.visible && e.pointer)
        .collect();
    let small = |e: &Element| small_for(e, size);
    let mut ambiguous: HashSet<&str> = HashSet::new();
    for (i, t) in targets.iter().enumerate() {
        for u in &targets[i + 1..] {
            if (t.hit == t.rect && u.hit == u.rect) || related(&t.key, &u.key) {
                continue;
            }
            let Some(common) = t
                .seen_hit()
                .zip(u.seen_hit())
                .and_then(|(a, b)| a.intersect(&b))
            else {
                continue;
            };
            if common.width <= 0.5 || common.height <= 0.5 {
                continue;
            }
            ambiguous.insert(&u.key);
            hits.push(
                Rule::TapTarget,
                (&u.key, &u.label),
                format!("hit area overlaps {}", t.label),
                Some(-common.width.min(common.height)),
                true,
            );
        }
    }
    for t in &targets {
        if !small(t) || ambiguous.contains(t.key.as_str()) || in_sentence(page, model, t) {
            continue;
        }
        let center = t.hit.center();
        let crowded = targets.iter().any(|u| {
            !related(&t.key, &u.key)
                && (u.hit.distance_to(center) < size / 2.0
                    || (small(u) && {
                        let (x, y) = u.hit.center();
                        (x - center.0).hypot(y - center.1) < size
                    }))
        });
        if crowded
            && let Some(last) = hits.push(
                Rule::TapTarget,
                (&t.key, &t.label),
                format!("smaller than {size}px"),
                Some(t.hit.width.min(t.hit.height) - size),
                true,
            )
            && !small_for(t, WCAG_MINIMUM)
            && last.severity == Severity::Error
        {
            last.severity = Severity::Warning;
        }
    }
}

/// WCAG 2.5.8 exempts a link inside a sentence: its size is the text's.
fn in_sentence(page: &Page, model: &Model, target: &Element) -> bool {
    if !target.inline {
        return false;
    }
    let own = page
        .doc
        .get_node(target.node)
        .map(|n| normalize(&n.text_content()))
        .unwrap_or_default();
    model
        .blocks
        .iter()
        .any(|(b, _)| within(&b.key, &target.key) && normalize(&b.text).len() > own.len())
}

/// First baseline of the element's own text, leaving out badges and other
/// boxes taken out of its flow.
fn baseline(model: &Model, element: usize) -> Option<f32> {
    let e = model.element(element);
    model
        .blocks
        .iter()
        .find(|&&(b, i)| within(&e.key, &b.key) && !out_of_flow(model, element, i))
        .and_then(|(b, _)| b.lines.iter().find(|l| l.ink.width > 0.5))
        .map(|l| l.baseline)
}

/// `parent` lays `child` out beside its siblings: a flex row, a grid, or an
/// inline-level box in a line of text.
fn side_by_side(page: &Page, parent: NodeId, child: NodeId) -> bool {
    let display = |n| page.computed(n).map(|s| value(&s, LonghandId::Display));
    match display(parent).as_deref() {
        Some("flex" | "inline-flex") => page
            .computed(parent)
            .is_some_and(|s| value(&s, LonghandId::FlexDirection).starts_with("row")),
        Some("grid" | "inline-grid" | "contents") => true,
        _ => display(child).is_some_and(|d| d.starts_with("inline")),
    }
}

/// `parent` stacks `child` under its siblings: block flow, a flex column, or a grid.
fn stacked(page: &Page, parent: NodeId, child: NodeId) -> bool {
    let display = |n| page.computed(n).map(|s| value(&s, LonghandId::Display));
    match display(parent).as_deref() {
        Some("flex" | "inline-flex") => page
            .computed(parent)
            .is_some_and(|s| value(&s, LonghandId::FlexDirection).starts_with("column")),
        Some("grid" | "inline-grid" | "contents") => true,
        Some(d) if d.contains("table") => false,
        _ => display(child).is_none_or(|d| !d.starts_with("inline")),
    }
}

fn in_flow_children(model: &Model) -> Vec<usize> {
    let mut children = vec![0usize; model.elements.len()];
    for e in &model.elements {
        if let Some(p) = e.parent.filter(|_| !e.positioned) {
            children[p] += 1;
        }
    }
    children
}

/// Paths from `a` and `b` up to their common ancestor, which lays both out in
/// one line, through boxes that are wrappers or lines themselves.
fn one_line(page: &Page, model: &Model, children: &[usize], a: usize, b: usize) -> bool {
    joined(page, model, children, a, b, side_by_side)
}

/// Paths from `a` and `b` up to their common ancestor, which stacks both in
/// one column, through boxes that are wrappers or columns themselves.
fn one_column(page: &Page, model: &Model, children: &[usize], a: usize, b: usize) -> bool {
    joined(page, model, children, a, b, stacked)
}

fn joined(
    page: &Page,
    model: &Model,
    children: &[usize],
    a: usize,
    b: usize,
    along: fn(&Page, NodeId, NodeId) -> bool,
) -> bool {
    let up = |mut i: usize| {
        let mut chain = vec![i];
        while let Some(p) = model.element(i).parent {
            chain.push(p);
            i = p;
        }
        chain
    };
    let (ua, ub) = (up(a), up(b));
    let Some(&common) = ua.iter().find(|i| ub.contains(i)) else {
        return false;
    };
    [ua, ub].iter().all(|chain| {
        chain.iter().take_while(|&&i| i != common).all(|&i| {
            let e = model.element(i);
            let Some(p) = e.parent else {
                return false;
            };
            !e.positioned
                && ((p != common && children[p] == 1) || along(page, model.element(p).node, e.node))
        })
    })
}

fn rows(page: &Page, model: &Model, hits: &mut Hits) {
    let children = in_flow_children(model);
    let composites: HashSet<usize> = composites(page, model, &hits.options.constraints);
    let group = |mut i: usize| {
        while let Some(p) = model.element(i).parent {
            if composites.contains(&p) {
                return Some(p);
            }
            i = p;
        }
        None
    };
    let visible = |(_, e): &(usize, &Element)| e.visible && !e.in_table;
    let mut members: HashMap<usize, Rect> = HashMap::new();
    for (i, e) in model.elements.iter().enumerate().filter(visible) {
        if let Some(g) = group(i).filter(|_| e.is_button_like()) {
            members
                .entry(g)
                .and_modify(|r| *r = r.union(&e.rect))
                .or_insert(e.rect);
        }
    }
    let ancestors =
        |i: usize| std::iter::successors(model.element(i).parent, |&p| model.element(p).parent);
    let field = |i: usize| {
        let e = model.element(i);
        if e.panel || !matches!(e.tag.as_str(), "input" | "select") {
            return None;
        }
        ancestors(i)
            .map(|p| model.element(p))
            .find(|p| p.panel)
            .filter(|p| !matches!(p.tag.as_str(), "html" | "body"))
    };
    let inside = |a: usize, b: &Element| field(a).is_some_and(|f| within(&f.key, &b.key));
    let controls: Vec<(usize, &Element, Rect, Option<usize>)> = model
        .elements
        .iter()
        .enumerate()
        .filter(visible)
        .filter_map(|(i, e)| {
            let rect = if !composites.contains(&i) {
                let nested = ancestors(i).any(|p| model.element(p).kind == Kind::Target);
                (e.is_button_like() && !nested).then_some(e.rect)
            } else if e.panel {
                Some(e.rect)
            } else {
                members.get(&i).copied()
            }?;
            Some((i, e, rect, group(i)))
        })
        .collect();
    for &(ai, a, ar, ag) in &controls {
        let neighbour = controls
            .iter()
            .filter(|(bi, b, br, bg)| {
                let gap = br.x - ar.right();
                let shared = ar.bottom().min(br.bottom()) - ar.y.max(br.y);
                (-0.5..=32.0).contains(&gap)
                    && shared >= 0.5 * ar.height.min(br.height)
                    && ag == *bg
                    && !related(&a.key, &b.key)
                    && !inside(ai, b)
                    && !inside(*bi, a)
                    && one_line(page, model, &children, ai, *bi)
            })
            .min_by(|x, y| x.2.x.total_cmp(&y.2.x));
        let Some(&(bi, b, br, _)) = neighbour else {
            continue;
        };
        let height = (ar.height - br.height).abs();
        if height >= 1.0 {
            hits.push(
                Rule::RowMismatch,
                (&b.key, &b.label),
                format!("height differs from {}", a.label),
                Some(-height),
                true,
            );
        }
        if let (Some(x), Some(y)) = (baseline(model, ai), baseline(model, bi)) {
            let off = (x - y).abs();
            if off >= 1.0 {
                hits.push(
                    Rule::RowMismatch,
                    (&b.key, &b.label),
                    format!("text baseline differs from {}", a.label),
                    Some(-off),
                    true,
                );
            }
        }
    }
}

/// Controls made of members: one box towards their neighbours.
fn composites(page: &Page, model: &Model, constraints: &Constraints) -> HashSet<usize> {
    std::iter::once(DEFAULT_COMPOSITE)
        .chain(constraints.composites.iter().map(String::as_str))
        .filter_map(|selector| page.doc.query_selector_all(selector).ok())
        .flatten()
        .filter_map(|n| model.index.get(&n).copied())
        .collect()
}

fn left_aligned(page: &Page, block: &Block) -> bool {
    page.computed(block.node).is_none_or(|s| {
        matches!(
            value(&s, LonghandId::TextAlign).as_str(),
            "start" | "left" | "justify"
        ) && value(&s, LonghandId::Direction) == "ltr"
    })
}

/// Things whose edges line up with their neighbours: text columns and panels.
struct Edge<'m> {
    element: usize,
    rect: Rect,
    key: &'m str,
    label: &'m str,
    panel: bool,
}

fn near_align(page: &Page, model: &Model, hits: &mut Hits) {
    let mut edges: Vec<Edge> = Vec::new();
    for (block, e) in model.flow_blocks() {
        let Some(&element) = model.index.get(&e.node) else {
            continue;
        };
        let lines: Vec<Rect> = block
            .lines
            .iter()
            .filter(|l| l.ink.width > 0.5)
            .map(|l| l.ink)
            .collect();
        if lines.is_empty() || !left_aligned(page, block) {
            continue;
        }
        let rect = lines.iter().skip(1).fold(lines[0], |a, b| a.union(b));
        edges.push(Edge {
            element,
            rect,
            key: &block.key,
            label: &block.label,
            panel: false,
        });
    }
    for (i, e) in model.flow_elements() {
        if e.panel && !e.inline && !matches!(e.tag.as_str(), "html" | "body") {
            edges.push(Edge {
                element: i,
                rect: e.rect,
                key: &e.key,
                label: &e.label,
                panel: true,
            });
        }
    }
    let tolerance = hits.options.align_tolerance;
    let children = in_flow_children(model);
    for c in &edges {
        let above = edges
            .iter()
            .filter(|a| {
                a.panel == c.panel
                    && a.rect.bottom() <= c.rect.y + 0.5
                    && c.rect.y - a.rect.bottom() <= 96.0
                    && a.rect.overlaps_x(&c.rect)
                    && !related(a.key, c.key)
            })
            .max_by(|x, y| x.rect.bottom().total_cmp(&y.rect.bottom()))
            .filter(|a| one_column(page, model, &children, a.element, c.element));
        let Some(a) = above else {
            continue;
        };
        let mut sides = vec![("left", c.rect.x - a.rect.x)];
        if c.panel {
            sides.push(("right", c.rect.right() - a.rect.right()));
        }
        for (side, off) in sides {
            if off.abs() > 0.5 && off.abs() <= tolerance {
                hits.push(
                    Rule::NearAlign,
                    (c.key, c.label),
                    format!("{side} edge not aligned with {}", a.label),
                    Some(-off.abs()),
                    false,
                );
            }
        }
    }
}

fn uneven_gaps(page: &Page, model: &Model, hits: &mut Hits) {
    let mut children: HashMap<usize, Vec<(usize, String)>> = HashMap::new();
    for (i, e) in model.flow_elements() {
        let Some(parent) = e.parent else { continue };
        if e.inline {
            continue;
        }
        let class = page
            .doc
            .get_node(e.node)
            .and_then(|n| n.attr(local_name!("class")).map(str::to_string))
            .unwrap_or_default();
        children
            .entry(parent)
            .or_default()
            .push((i, format!("{}.{class}", e.tag)));
    }
    let mut parents: Vec<usize> = children.keys().copied().collect();
    parents.sort_unstable();
    for parent in parents {
        for run in children[&parent].chunk_by(|a, b| a.1 == b.1) {
            if run.len() >= 3 {
                let members: Vec<usize> = run.iter().map(|(i, _)| *i).collect();
                report_gaps(model, &members, hits);
            }
        }
    }
}

fn report_gaps(model: &Model, members: &[usize], hits: &mut Hits) {
    let mut horizontal: Vec<(f32, usize)> = Vec::new();
    let mut vertical: Vec<(f32, usize)> = Vec::new();
    for pair in members.windows(2) {
        let (a, b) = (model.element(pair[0]).rect, model.element(pair[1]).rect);
        let shared_y = a.bottom().min(b.bottom()) - a.y.max(b.y);
        if shared_y > 0.0 && b.x >= a.right() - 0.5 {
            horizontal.push((b.x - a.right(), pair[1]));
        } else if a.overlaps_x(&b) && b.y >= a.bottom() - 0.5 {
            vertical.push((b.y - a.bottom(), pair[1]));
        }
    }
    for gaps in [horizontal, vertical] {
        let mut counts: Vec<(f32, usize)> = Vec::new();
        for &(g, _) in &gaps {
            match counts.iter_mut().find(|(v, _)| (*v - g).abs() <= 0.5) {
                Some((_, n)) => *n += 1,
                None => counts.push((g, 1)),
            }
        }
        let Some(&(mode, n)) = counts.iter().max_by_key(|(_, n)| *n) else {
            continue;
        };
        if n < 2 || counts.iter().filter(|(_, m)| *m == n).count() > 1 {
            continue;
        }
        for (g, i) in gaps {
            let off = (g - mode).abs();
            if off > 0.5 {
                let e = model.element(i);
                hits.push(
                    Rule::UnevenGap,
                    (&e.key, &e.label),
                    "spacing differs from its siblings".into(),
                    Some(-off),
                    false,
                );
            }
        }
    }
}

fn asym_padding(model: &Model, hits: &mut Hits) {
    for e in &model.elements {
        if !e.visible || e.in_table || !e.is_button_like() {
            continue;
        }
        let [top, right, bottom, left] = e.padding;
        for (pair, a, b) in [
            ("left and right", left, right),
            ("top and bottom", top, bottom),
        ] {
            let arrow = e.tag == "select" && pair == "left and right";
            if (a - b).abs() >= 1.0 && !arrow {
                hits.push(
                    Rule::AsymPadding,
                    (&e.key, &e.label),
                    format!("{pair} padding differ ({a}px, {b}px)"),
                    None,
                    false,
                );
            }
        }
    }
}

fn introduces(e: &Element, model: &Model) -> bool {
    match e.tag.as_str() {
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "legend" | "dt" => true,
        "label" => !model
            .elements
            .iter()
            .any(|c| c.kind == Kind::Target && within(&e.key, &c.key) && c.key != e.key),
        _ => false,
    }
}

const GROUP_REACH: f32 = 96.0;

fn group_spacing(model: &Model, hits: &mut Hits) {
    let mut neighbours: Vec<(Rect, &str, &str, bool)> = Vec::new();
    for &(block, i) in &model.blocks {
        let e = model.element(i);
        let lines: Vec<Rect> = block
            .lines
            .iter()
            .filter(|l| l.ink.width > 0.5)
            .map(|l| l.ink)
            .collect();
        if let (Some(first), true) = (lines.first(), e.visible && !e.layered) {
            let rect = lines.iter().skip(1).fold(*first, |a, b| a.union(b));
            neighbours.push((rect, &block.key, &block.label, false));
        }
    }
    for e in &model.elements {
        let solid = e.kind != Kind::Other
            || e.panel
            || matches!(e.tag.as_str(), "table" | "pre" | "hr" | "figure");
        if e.visible && !e.layered && !e.inline && solid {
            neighbours.push((e.rect, &e.key, &e.label, e.kind == Kind::Target));
        }
    }
    for (_, h) in model.flow_elements() {
        if !introduces(h, model) {
            continue;
        }
        let r = h.rect;
        let candidates = || {
            neighbours
                .iter()
                .filter(|(n, key, ..)| n.overlaps_x(&r) && !related(key, &h.key))
        };
        let above = candidates()
            .filter(|(n, ..)| n.bottom() <= r.y + 0.5)
            .max_by(|a, b| a.0.bottom().total_cmp(&b.0.bottom()));
        let below = candidates()
            .filter(|(n, ..)| n.y >= r.bottom() - 0.5)
            .min_by(|a, b| a.0.y.total_cmp(&b.0.y));
        let (Some(above), Some(below)) = (above, below) else {
            continue;
        };
        if h.tag == "label" && !below.3 {
            continue;
        }
        let (gap_above, gap_below) = (r.y - above.0.bottom(), below.0.y - r.bottom());
        if gap_above + 0.5 < gap_below && gap_below <= GROUP_REACH {
            hits.push(
                Rule::GroupSpacing,
                (&h.key, &h.label),
                format!("closer to {} than to {}", above.2, below.2),
                Some(gap_above - gap_below),
                true,
            );
        }
    }
}

fn line_length(page: &Page, model: &Model, hits: &mut Hits) {
    let max = hits.options.max_line_chars;
    for (block, _) in model.flow_blocks() {
        let lines: Vec<&str> = block
            .lines
            .iter()
            .map(|l| l.text.trim())
            .filter(|t| !t.is_empty())
            .collect();
        if lines.len() < 3
            || in_code(page, block.node)
            || block.wrap.is_some_and(|w| w.moves_breaks())
        {
            continue;
        }
        let width = |t: &str| {
            t.chars()
                .map(|c| if is_cjk(c) { 2 } else { 1 })
                .sum::<usize>()
        };
        let full = &lines[..lines.len() - 1];
        let average = full.iter().map(|t| width(t)).sum::<usize>() / full.len();
        if average > max {
            hits.push(
                Rule::LineLength,
                (&block.key, &block.label),
                format!("over {max} characters per line"),
                None,
                false,
            );
        }
    }
}
