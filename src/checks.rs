use std::collections::{HashMap, HashSet};

use blitz_dom::{CopyStyleGetters, NodeId, local_name};
use style::computed_values::mix_blend_mode::T as MixBlendMode;
use style::computed_values::position::T as Position;
use style::properties::{
    ComputedValues, LonghandId, PropertyDeclarationId, PropertyId, style_structs,
};
use style::values::computed::Image;

use crate::geometry::{Model, Rect};
use crate::layout::{Detail, Hit, Options, Rule, Severity};
use crate::lines::Block;
use crate::padding::Padding;
use crate::page::{Page, Size, Styles};
use style::servo_arc::Arc as ServoArc;

fn value(styles: &ComputedValues, id: LonghandId) -> String {
    styles.computed_value_to_string(PropertyDeclarationId::Longhand(id))
}

fn hit(
    rule: Rule,
    severity: Severity,
    key: &str,
    label: &str,
    subject: String,
    margin: Option<f32>,
) -> Hit {
    Hit {
        rule,
        severity,
        key: key.to_string(),
        label: label.to_string(),
        subject,
        margin,
        detail: Detail::default(),
    }
}

/// Premultiplied sRGB, plus the share of the pixel cssdiff cannot know.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pixel {
    rgb: [f32; 3],
    unknown: f32,
}

impl Pixel {
    const WHITE: Pixel = Pixel {
        rgb: [1.0, 1.0, 1.0],
        unknown: 0.0,
    };
    const UNKNOWN: Pixel = Pixel {
        rgb: [0.0, 0.0, 0.0],
        unknown: 1.0,
    };

    fn under(self, [r, g, b, a]: [f32; 4]) -> Pixel {
        Pixel {
            rgb: [
                r * a + self.rgb[0] * (1.0 - a),
                g * a + self.rgb[1] * (1.0 - a),
                b * a + self.rgb[2] * (1.0 - a),
            ],
            unknown: self.unknown * (1.0 - a),
        }
    }

    fn mix(self, other: Pixel, t: f32) -> Pixel {
        Pixel {
            rgb: [
                self.rgb[0] * (1.0 - t) + other.rgb[0] * t,
                self.rgb[1] * (1.0 - t) + other.rgb[1] * t,
                self.rgb[2] * (1.0 - t) + other.rgb[2] * t,
            ],
            unknown: self.unknown * (1.0 - t) + other.unknown * t,
        }
    }

    fn known(self) -> [f32; 3] {
        let k = 1.0 - self.unknown;
        if k <= 0.0 {
            return [0.0; 3];
        }
        self.rgb.map(|c| (c / k).clamp(0.0, 1.0))
    }
}

/// https://www.w3.org/TR/WCAG22/#dfn-relative-luminance
fn luminance([r, g, b]: [f32; 3]) -> f32 {
    let lin = |c: f32| {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
}

/// https://www.w3.org/TR/WCAG22/#dfn-contrast-ratio
pub fn contrast_ratio(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

fn rgba(color: style::color::AbsoluteColor) -> [f32; 4] {
    let c = color.to_color_space(style::color::ColorSpace::Srgb);
    [
        c.components.0.clamp(0.0, 1.0),
        c.components.1.clamp(0.0, 1.0),
        c.components.2.clamp(0.0, 1.0),
        c.alpha.clamp(0.0, 1.0),
    ]
}

fn hex([r, g, b]: [f32; 3]) -> String {
    let byte = |c: f32| (c * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", byte(r), byte(g), byte(b))
}

struct Layer {
    background: [f32; 4],
    /// A background image other than a gradient.
    image: bool,
    gradient: bool,
    /// The colours each gradient may show under the text, top image first.
    gradients: Vec<Vec<[f32; 4]>>,
    /// `mix-blend-mode`, `filter` or `backdrop-filter`: the colours drawn are not the ones declared.
    blend: bool,
    opacity: f32,
    /// Positioned out of the flow: what it is drawn over is unknown unless
    /// [`alone`] proves it is only its ancestors.
    layered: bool,
}

fn layers(page: &Page, element: NodeId) -> Vec<Layer> {
    let mut out = Vec::new();
    let mut current = Some(element);
    while let Some(id) = current {
        let Some(node) = page.doc.get_node(id) else {
            break;
        };
        if node.is_element()
            && let Some(styles) = node.primary_styles()
            && !styles.get_box().display.is_contents()
        {
            let background = styles.get_background();
            let images = &background.background_image.0;
            let effects = styles.get_effects();
            let mut gradients = Vec::new();
            for (i, image) in images.iter().enumerate() {
                if let Image::Gradient(g) = image
                    && let Some(colours) = gradient_colours(&styles, background, i, g)
                {
                    gradients.push(colours);
                }
            }
            out.push(Layer {
                background: rgba(styles.resolve_color(&background.background_color)),
                image: images
                    .iter()
                    .any(|i| !matches!(i, Image::None | Image::Gradient(_))),
                gradient: images.iter().any(|i| matches!(i, Image::Gradient(_))),
                gradients,
                blend: effects.mix_blend_mode != MixBlendMode::Normal
                    || !effects.filter.0.is_empty()
                    || !effects.backdrop_filter.0.is_empty(),
                opacity: effects.opacity,
                layered: matches!(
                    *styles.get_box().get_position(),
                    Position::Absolute | Position::Fixed
                ) && !matches!(&*node.element_data().unwrap().name.local, "html" | "body"),
            });
        }
        current = node.parent;
    }
    out.reverse();
    out
}

/// Points sampled inside each span between two stops, where the mix can be
/// darker or lighter than either end.
const SPAN_SAMPLES: usize = 7;

/// The colours the `index`th background image, a gradient, can paint, `None`
/// when its tile is empty. Transparent is one of them when the tile may leave
/// part of the box bare.
fn gradient_colours(
    styles: &ComputedValues,
    background: &style_structs::Background,
    index: usize,
    gradient: &style::values::computed::Gradient,
) -> Option<Vec<[f32; 4]>> {
    use style::values::computed::{LengthPercentage, NonNegativeLengthPercentage};
    use style::values::generics::background::BackgroundSize;
    use style::values::generics::image::{Gradient, GradientItem};
    use style::values::generics::length::LengthPercentageOrAuto;
    use style::values::specified::background::BackgroundRepeatKeyword as Repeat;

    fn stops<T>(
        items: &[GradientItem<style::values::computed::Color, T>],
    ) -> Vec<&style::values::computed::Color> {
        items
            .iter()
            .filter_map(|item| match item {
                GradientItem::SimpleColorStop(c)
                | GradientItem::ComplexColorStop { color: c, .. } => Some(c),
                GradientItem::InterpolationHint(_) => None,
            })
            .collect()
    }
    fn nth<T>(list: &[T], i: usize) -> Option<&T> {
        (!list.is_empty()).then(|| &list[i % list.len()])
    }
    let zero = |lp: &LengthPercentage| {
        lp.to_length().is_some_and(|l| l.px() <= 0.0)
            || lp.to_percentage().is_some_and(|p| p.0 <= 0.0)
    };
    let fills = |size: &LengthPercentageOrAuto<NonNegativeLengthPercentage>,
                 position: Option<&LengthPercentage>| {
        let full = match size {
            LengthPercentageOrAuto::Auto => true,
            LengthPercentageOrAuto::LengthPercentage(lp) => {
                let lp: &LengthPercentage = &lp.0;
                lp.to_percentage().is_some_and(|p| p.0 >= 1.0)
            }
        };
        full && position.is_none_or(|p| p.to_percentage().is_some() || zero(p))
    };

    let size = nth(&background.background_size.0, index);
    if let Some(BackgroundSize::ExplicitSize { width, height }) = size
        && [width, height]
            .into_iter()
            .any(|s| matches!(s, LengthPercentageOrAuto::LengthPercentage(lp) if zero(&lp.0)))
    {
        return None;
    }
    let repeat = nth(&background.background_repeat.0, index);
    let tiles = |k: Repeat| matches!(k, Repeat::Repeat | Repeat::Round);
    let x = nth(&background.background_position_x.0, index);
    let y = nth(&background.background_position_y.0, index);
    let covers = match size {
        Some(BackgroundSize::Contain) => repeat.is_some_and(|r| tiles(r.0) && tiles(r.1)),
        Some(BackgroundSize::Cover) => [x, y]
            .into_iter()
            .all(|p| p.is_none_or(|p| p.to_percentage().is_some() || zero(p))),
        Some(BackgroundSize::ExplicitSize { width, height }) => {
            (repeat.is_some_and(|r| tiles(r.0)) || fills(width, x))
                && (repeat.is_some_and(|r| tiles(r.1)) || fills(height, y))
        }
        None => true,
    };

    let colours: Vec<[f32; 4]> = match gradient {
        Gradient::Linear { items, .. } | Gradient::Radial { items, .. } => stops(items),
        Gradient::Conic { items, .. } => stops(items),
    }
    .into_iter()
    .map(|c| rgba(styles.resolve_color(c)))
    .collect();
    let premultiplied = |[r, g, b, a]: [f32; 4]| [r * a, g * a, b * a, a];
    let mut out: Vec<[f32; 4]> = Vec::new();
    for (i, &stop) in colours.iter().enumerate() {
        out.push(stop);
        let Some(&next) = colours.get(i + 1) else {
            break;
        };
        let (from, to) = (premultiplied(stop), premultiplied(next));
        for k in 1..=SPAN_SAMPLES {
            let t = k as f32 / (SPAN_SAMPLES + 1) as f32;
            let mixed: [f32; 4] = std::array::from_fn(|c| from[c] * (1.0 - t) + to[c] * t);
            let a = mixed[3];
            out.push(if a <= 0.0 {
                [0.0; 4]
            } else {
                [mixed[0] / a, mixed[1] / a, mixed[2] / a, a]
            });
        }
    }
    if !covers {
        out.push([0.0; 4]);
    }
    out.dedup();
    (!out.is_empty()).then_some(out)
}

/// `(background, text)` pixels, with `picks[i]` the colours layer `i`'s
/// gradients paint, top image first.
fn paint(
    layers: &[Layer],
    picks: &[Vec<[f32; 4]>],
    canvas: Pixel,
    text: [f32; 4],
) -> (Pixel, Pixel) {
    fn walk(
        layers: &[Layer],
        picks: &[Vec<[f32; 4]>],
        under: Pixel,
        text: Option<[f32; 4]>,
    ) -> Pixel {
        let Some((layer, inner)) = layers.split_first() else {
            return match text {
                Some(t) => under.under(t),
                None => under,
            };
        };
        let (picked, picks) = picks
            .split_first()
            .map_or((&[][..], picks), |(p, rest)| (&p[..], rest));
        let base = if layer.layered { Pixel::UNKNOWN } else { under };
        let own = if layer.image || layer.blend || picked.len() < layer.gradients.len() {
            Pixel::UNKNOWN
        } else {
            picked
                .iter()
                .rev()
                .fold(base.under(layer.background), |p, &c| p.under(c))
        };
        let group = walk(inner, picks, own, text);
        under.mix(group, layer.opacity)
    }
    (
        walk(layers, picks, canvas, None),
        walk(layers, picks, canvas, Some(text)),
    )
}

/// The most gradient-colour combinations painted for one text.
const MAX_COMBINATIONS: usize = 4096;

/// Every combination of the gradients' colours, `None` past [`MAX_COMBINATIONS`].
fn combinations(layers: &[Layer]) -> Option<Vec<Vec<Vec<[f32; 4]>>>> {
    let mut out = vec![vec![Vec::new(); layers.len()]];
    for (i, layer) in layers.iter().enumerate() {
        for colours in &layer.gradients {
            if out.len() * colours.len() > MAX_COMBINATIONS {
                return None;
            }
            out = out
                .into_iter()
                .flat_map(|picks| {
                    colours.iter().map(move |&c| {
                        let mut picks = picks.clone();
                        picks[i].push(c);
                        picks
                    })
                })
                .collect();
        }
    }
    Some(out)
}

fn disabled(page: &Page, element: NodeId) -> bool {
    let mut current = Some(element);
    while let Some(id) = current {
        let Some(node) = page.doc.get_node(id) else {
            break;
        };
        if let Some(data) = node.element_data() {
            let tag = &*data.name.local;
            if (matches!(
                tag,
                "button" | "input" | "select" | "textarea" | "fieldset" | "optgroup" | "option"
            ) && node.attr(local_name!("disabled")).is_some())
                || node.attr(local_name!("aria-disabled")) == Some("true")
            {
                return true;
            }
        }
        current = node.parent;
    }
    false
}

fn element_of(page: &Page, model: &Model, mut id: NodeId) -> Option<usize> {
    loop {
        if let Some(&i) = model.index.get(&id) {
            return Some(i);
        }
        id = page.doc.get_node(id)?.parent?;
    }
}

/// One finding per element whose text fails 1.4.3, keyed `(path, subject)`.
pub(crate) fn contrast(page: &Page, model: &Model, blocks: &[&Block], dark: bool) -> Vec<Hit> {
    contrast_checked(page, model, blocks, dark).0
}

/// A visible, enabled element that draws some of the text of `blocks`.
pub(crate) struct Text {
    node: NodeId,
    key: String,
    label: String,
    element: usize,
    /// Where its glyphs are drawn; without a font, its box or its nearest
    /// ancestor's when it has none (an inline span).
    ink: Vec<Rect>,
    /// The blocks whose inline flow lays out its text.
    blocks: Vec<NodeId>,
}

pub(crate) fn text_elements(page: &Page, model: &Model, blocks: &[&Block]) -> Vec<Text> {
    text_candidates(page, model, blocks)
        .into_iter()
        .filter_map(|(text, skipped)| (!skipped).then_some(text))
        .collect()
}

/// The text nodes of a block laid out with no font, which has no glyph runs to
/// tell who draws what: the block's own element when it has none (a button input).
fn unshaped_text(page: &Page, block: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut stack = vec![block];
    while let Some(id) = stack.pop() {
        let Some(node) = page.doc.get_node(id) else {
            continue;
        };
        if node.is_text_node() {
            if !node.text_content().trim().is_empty() {
                out.push(id);
            }
            continue;
        }
        if id != block
            && node.element_data().is_some_and(|d| {
                d.inline_layout_data.is_some()
                    || node
                        .primary_styles()
                        .is_none_or(|s| s.get_box().display.is_none())
            })
        {
            continue;
        }
        stack.extend(node.children.iter().rev());
    }
    if out.is_empty() {
        out.push(block);
    }
    out
}

/// Each element holding text, and whether contrast skips it: hidden or disabled.
fn text_candidates(page: &Page, model: &Model, blocks: &[&Block]) -> Vec<(Text, bool)> {
    let mut at: HashMap<usize, usize> = HashMap::new();
    let mut out: Vec<(Text, bool)> = Vec::new();
    for block in blocks {
        let shown = model.view(block).is_some();
        let fontless = block.has_no_font();
        let holder = element_of(page, model, block.node).map(|i| &model.elements[i]);
        let mut inks: HashMap<NodeId, Vec<Rect>> = HashMap::new();
        let brushes: Vec<NodeId> = if fontless {
            unshaped_text(page, block.node)
        } else {
            let mut brushes = Vec::new();
            for &(brush, ink) in block.lines.iter().flat_map(|l| &l.pieces) {
                if !brushes.contains(&brush) {
                    brushes.push(brush);
                }
                if ink.width > 0.0 && ink.height > 0.0 {
                    inks.entry(brush).or_default().push(ink);
                }
            }
            brushes
        };
        for brush in brushes {
            if page
                .doc
                .get_node(brush)
                .is_some_and(|n| blank_text(page, n) == Some(true))
            {
                continue;
            }
            let Some(i) = element_of(page, model, brush) else {
                continue;
            };
            let e = &model.elements[i];
            let boxless = page
                .doc
                .get_node(e.node)
                .and_then(|n| n.display_style())
                .is_some_and(|d| d.is_contents());
            let reachable = if fontless || boxless {
                e.painted && holder.is_some_and(|h| h.reachable)
            } else {
                e.reachable
            };
            let skipped = !shown || !reachable || disabled(page, e.node);
            let ink = match inks.remove(&brush) {
                Some(ink) if !fontless => ink,
                _ => vec![boxed(model, i)],
            };
            match at.get(&i) {
                Some(&j) => {
                    out[j].1 &= skipped;
                    out[j].0.ink.extend(ink);
                    if !out[j].0.blocks.contains(&block.node) {
                        out[j].0.blocks.push(block.node);
                    }
                }
                None => {
                    at.insert(i, out.len());
                    out.push((
                        Text {
                            node: e.node,
                            key: e.key.clone(),
                            label: e.label.clone(),
                            element: i,
                            ink,
                            blocks: vec![block.node],
                        },
                        skipped,
                    ));
                }
            }
        }
    }
    out
}

/// The border box of element `i`, or of its nearest ancestor with an area.
fn boxed(model: &Model, mut i: usize) -> Rect {
    loop {
        let e = &model.elements[i];
        if e.rect.width > 0.0 && e.rect.height > 0.0 {
            return e.rect;
        }
        match e.parent {
            Some(p) => i = p,
            None => return e.rect,
        }
    }
}

/// Whether the text of `node` is all white space, `None` when it has none.
fn blank_text(page: &Page, node: &blitz_dom::Node) -> Option<bool> {
    if let Some(text) = node.text_data() {
        return (!text.content.is_empty()).then(|| text.content.trim().is_empty());
    }
    if !node.is_element() && !node.is_anonymous() {
        return None;
    }
    let mut out = None;
    for &child in &node.children {
        match page.doc.get_node(child).and_then(|c| blank_text(page, c)) {
            Some(false) => return Some(false),
            Some(true) => out = Some(true),
            None => {}
        }
    }
    out
}

#[derive(Clone)]
struct Measure {
    ratio: f32,
    needed: f32,
    unknown: bool,
    /// Over a gradient, passing against some of its colours only: the lowest ratio.
    partial: Option<f32>,
    shadow: bool,
    over: Pixel,
    under: Pixel,
    reason: Reason,
}

/// Why a text's contrast could not be measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Reason {
    BackgroundImage,
    Gradient,
    PositionedOverlap,
    TextShadow,
    Blend,
    Unresolved,
}

impl Reason {
    pub const ALL: [Reason; 6] = [
        Reason::BackgroundImage,
        Reason::Gradient,
        Reason::PositionedOverlap,
        Reason::TextShadow,
        Reason::Blend,
        Reason::Unresolved,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Reason::BackgroundImage => "background-image",
            Reason::Gradient => "gradient",
            Reason::PositionedOverlap => "positioned-overlap",
            Reason::TextShadow => "text-shadow",
            Reason::Blend => "blend",
            Reason::Unresolved => "unresolved",
        }
    }
}

/// The innermost layer that hides the backdrop, read from the text outwards.
fn unknown_reason(layers: &[Layer]) -> Reason {
    if layers.iter().any(|l| l.blend) {
        return Reason::Blend;
    }
    for layer in layers.iter().rev() {
        if layer.image {
            return if layer.gradient {
                Reason::Gradient
            } else {
                Reason::BackgroundImage
            };
        }
        if layer.background[3] >= 0.999 && layer.opacity >= 0.999 {
            break;
        }
        if layer.layered {
            return Reason::PositionedOverlap;
        }
    }
    Reason::Unresolved
}

/// Whether nothing but its ancestors' backgrounds is drawn under `text`'s
/// glyphs, so where positioning stacks it does not change its backdrop: no
/// other text or painted box touches the glyphs, and they lie inside every
/// ancestor background they are composited over, clear of its border. A
/// positioned box that content scrolls under (fixed, or absolute across a
/// scroll container) is never alone: the page shows its backdrop at one
/// scroll offset only.
fn alone(page: &Page, model: &Model, texts: &[(Text, bool)], text: &Text) -> bool {
    let touches = |area: Rect| {
        text.ink.iter().any(|ink| {
            ink.intersect(&area)
                .is_some_and(|r| r.width > 0.5 && r.height > 0.5)
        })
    };
    let inside = |area: Rect| {
        text.ink.iter().all(|r| {
            r.x >= area.x - 0.5
                && r.y >= area.y - 0.5
                && r.right() <= area.right() + 0.5
                && r.bottom() <= area.bottom() + 0.5
        })
    };
    if text.ink.is_empty() {
        return false;
    }
    let mut chain = HashSet::new();
    let mut covered = false;
    let mut opaque_so_far = true;
    let mut current = Some(text.element);
    while let Some(i) = current {
        chain.insert(i);
        let e = &model.elements[i];
        current = e.parent;
        if covered || matches!(e.tag.as_str(), "html" | "body") {
            continue;
        }
        let Some(node) = page.doc.get_node(e.node) else {
            return false;
        };
        let Some(styles) = node.primary_styles() else {
            return false;
        };
        let background = styles.get_background();
        let colour = rgba(styles.resolve_color(&background.background_color));
        let image = background
            .background_image
            .0
            .iter()
            .any(|i| !matches!(i, Image::None));
        if (colour[3] > 0.0 || image) && !inside(e.rect) {
            return false;
        }
        let effects = styles.get_effects();
        let band = effects
            .box_shadow
            .0
            .iter()
            .filter(|s| s.inset)
            .map(|s| {
                s.base.horizontal.px().abs().max(s.base.vertical.px().abs())
                    + s.base.blur.px()
                    + s.spread.px().max(0.0)
            })
            .fold(0.0f32, f32::max);
        let border = node.final_layout().border;
        if border.left + border.top + border.right + border.bottom + band > 0.0
            && !inside(Rect {
                x: e.rect.x + border.left + band,
                y: e.rect.y + border.top + band,
                width: e.rect.width - border.left - border.right - 2.0 * band,
                height: e.rect.height - border.top - border.bottom - 2.0 * band,
            })
        {
            return false;
        }
        opaque_so_far &= effects.opacity >= 0.999;
        covered = opaque_so_far && colour[3] >= 0.999 && !image;
        if !covered && scrolled_under(model, i, *styles.get_box().get_position()) {
            return false;
        }
    }
    let pseudo_painted = |id: NodeId| {
        let Some(node) = page.doc.get_node(id) else {
            return false;
        };
        [node.before(), node.after()]
            .into_iter()
            .flatten()
            .any(|p| {
                page.doc.get_node(p).is_some_and(|n| {
                    n.primary_styles().is_some_and(|s| {
                        !s.get_box().display.is_none()
                            && crate::geometry::has_panel(&s)
                            && page.doc.get_client_bounding_rect(p).is_some_and(|r| {
                                touches(outset(
                                    &s,
                                    Rect {
                                        x: r.x as f32,
                                        y: r.y as f32,
                                        width: r.width as f32,
                                        height: r.height as f32,
                                    },
                                ))
                            })
                    })
                })
            })
    };
    for (j, e) in model.elements.iter().enumerate() {
        if pseudo_painted(e.node) {
            return false;
        }
        if chain.contains(&j) || !e.painted {
            continue;
        }
        let paints = e.panel
            || e.kind == crate::geometry::Kind::Media
            || matches!(
                e.tag.as_str(),
                "input" | "select" | "textarea" | "button" | "progress" | "meter"
            );
        let outlined = page
            .doc
            .get_node(e.node)
            .and_then(|n| n.primary_styles())
            .map(|s| {
                let area = outset(&s, e.rect);
                (area != e.rect, area)
            });
        let (decorated, area) = outlined.unwrap_or((false, e.rect));
        if (paints || decorated) && touches(area) {
            return false;
        }
    }
    texts
        .iter()
        .filter(|(t, _)| {
            t.element != text.element
                && model.elements[t.element].painted
                && !t.blocks.iter().any(|b| text.blocks.contains(b))
        })
        .all(|(t, _)| t.ink.iter().all(|&r| !touches(r)))
}

/// Whether content can scroll under element `i`: it is fixed, or absolute
/// with a scroll container between it and the positioned box it is placed in.
fn scrolled_under(model: &Model, i: usize, position: Position) -> bool {
    match position {
        Position::Fixed => true,
        Position::Absolute => {
            let mut current = model.elements[i].parent;
            while let Some(p) = current {
                let e = &model.elements[p];
                if e.placed {
                    return false;
                }
                if e.scrolls {
                    return true;
                }
                current = e.parent;
            }
            false
        }
        _ => false,
    }
}

/// The border box grown by its outer shadows and outline, where it paints.
fn outset(styles: &ComputedValues, rect: Rect) -> Rect {
    let mut grow = 0.0f32;
    for s in styles
        .get_effects()
        .box_shadow
        .0
        .iter()
        .filter(|s| !s.inset)
    {
        let reach = s.base.horizontal.px().abs().max(s.base.vertical.px().abs())
            + s.base.blur.px()
            + s.spread.px();
        grow = grow.max(reach);
    }
    let outline = styles.get_outline();
    if !outline.outline_style.none_or_hidden() {
        grow = grow
            .max(outline.outline_width.0.to_f32_px() + outline.outline_offset.to_f32_px().max(0.0));
    }
    Rect {
        x: rect.x - grow,
        y: rect.y - grow,
        width: rect.width + 2.0 * grow,
        height: rect.height + 2.0 * grow,
    }
}

/// What contrast found for one text element.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// Hidden, disabled or transparent text, which WCAG 1.4.3 does not cover.
    Skipped,
    Passed,
    Failed,
    Unverified(Reason),
}

fn canvas(page: &Page, dark: bool) -> Pixel {
    if dark && root_is_dark(page) {
        Pixel {
            rgb: [0x12 as f32 / 255.0; 3],
            unknown: 0.0,
        }
    } else {
        Pixel::WHITE
    }
}

fn measure(page: &Page, node: NodeId, canvas: Pixel) -> Option<Measure> {
    measure_over(page, node, canvas, false)
}

/// With `alone`, positioned ancestors are painted over their own ancestors:
/// [`alone`] proved nothing else is drawn under the text.
fn measure_over(page: &Page, node: NodeId, canvas: Pixel, alone: bool) -> Option<Measure> {
    let styles = page.doc.get_node(node)?.primary_styles()?;
    let text = rgba(styles.clone_color());
    if text[3] == 0.0 {
        return None;
    }
    let needed = needed(&styles);
    let shadow = !styles.slow_clone_text_shadow().0.is_empty();
    let mut layers = layers(page, node);
    if alone {
        for layer in &mut layers {
            layer.layered = false;
        }
    }
    let Some(combinations) = combinations(&layers) else {
        let (under, over) = paint(&layers, &[], canvas, text);
        return Some(Measure {
            ratio: contrast_ratio(over.known(), under.known()),
            needed,
            unknown: true,
            partial: None,
            shadow,
            over,
            under,
            reason: Reason::Gradient,
        });
    };
    let painted: Vec<(f32, Pixel, Pixel, bool)> = combinations
        .iter()
        .map(|picks| {
            let (under, over) = paint(&layers, picks, canvas, text);
            let unknown = under.unknown.max(over.unknown) > 0.01;
            (
                contrast_ratio(over.known(), under.known()),
                under,
                over,
                unknown,
            )
        })
        .collect();
    let unknown = painted.iter().any(|p| p.3);
    let passes = |r: f32| r + 0.005 >= needed;
    let all_pass = painted.iter().all(|p| passes(p.0));
    let all_fail = painted.iter().all(|p| !passes(p.0));
    let by_ratio =
        |a: &&(f32, Pixel, Pixel, bool), b: &&(f32, Pixel, Pixel, bool)| a.0.total_cmp(&b.0);
    let lowest = painted.iter().min_by(by_ratio)?;
    let (ratio, under, over, _) = if all_fail {
        *painted.iter().max_by(by_ratio)?
    } else {
        *lowest
    };
    let partial = (!unknown && !all_pass && !all_fail).then_some(lowest.0);
    Some(Measure {
        ratio: if partial.is_some() {
            painted.iter().max_by(by_ratio)?.0
        } else {
            ratio
        },
        needed,
        unknown,
        partial,
        shadow,
        over,
        under,
        reason: if unknown {
            unknown_reason(&layers)
        } else if partial.is_some() {
            Reason::Gradient
        } else {
            Reason::TextShadow
        },
    })
}

/// WCAG 1.4.3: 3:1 for large text, 4.5:1 otherwise.
fn needed(styles: &ComputedValues) -> f32 {
    let size = styles.slow_clone_font_size().computed_size().px();
    let bold = styles.slow_clone_font_weight().value() >= 700.0;
    if size >= 24.0 || (bold && size >= 18.66) {
        3.0
    } else {
        4.5
    }
}

fn outcome(m: &Measure) -> Outcome {
    if m.partial.is_some() {
        Outcome::Unverified(Reason::Gradient)
    } else if m.ratio + 0.005 >= m.needed && !m.unknown {
        Outcome::Passed
    } else if m.unknown || m.shadow {
        Outcome::Unverified(m.reason)
    } else {
        Outcome::Failed
    }
}

fn contrast_hit(e: &Text, m: &Measure) -> Option<Hit> {
    let needed = m.needed;
    let outcome = outcome(m);
    if outcome == Outcome::Passed {
        return None;
    }
    let severity = if m.unknown || m.shadow || m.partial.is_some() {
        Severity::Unverified
    } else {
        Severity::Error
    };
    let subject = if let Some(low) = m.partial {
        format!(
            "{} text over a gradient, {low:.2}:1 to {:.2}:1, needs {needed}:1",
            hex(m.over.known()),
            m.ratio
        )
    } else if m.unknown {
        format!(
            "{} text over an image or other content, needs {needed}:1",
            hex(m.over.known())
        )
    } else {
        format!(
            "{:.2}:1, needs {needed}:1 ({} on {})",
            m.ratio,
            hex(m.over.known()),
            hex(m.under.known())
        )
    };
    let mut h = hit(Rule::Contrast, severity, &e.key, &e.label, subject, None);
    match outcome {
        Outcome::Unverified(reason) => {
            h.detail.reason = Some(reason.name());
            h.detail.fingerprint = Some("unverified".into());
        }
        _ => {
            h.detail.excess = Some(needed - m.ratio);
            h.detail.fingerprint = Some(format!("needs {needed}:1"));
        }
    }
    Some(h)
}

/// Every visible text element's contrast at the resolved `size`, for
/// benchmarks: `(path, ratio, needed, unknown)`.
pub fn contrast_ratios(page: &Page, size: Size, dark: bool) -> Vec<(String, f32, f32, bool)> {
    let blocks = crate::lines::blocks(page);
    let all: Vec<&Block> = blocks.iter().collect();
    let model = Model::new(page, size, &all);
    let canvas = canvas(page, dark);
    text_elements(page, &model, &all)
        .into_iter()
        .filter_map(|e| {
            let m = measure(page, e.node, canvas)?;
            Some((e.key, m.ratio, m.needed, m.unknown || m.partial.is_some()))
        })
        .collect()
}

/// [`contrast`], with what it found for every text element: `(path, outcome)`.
pub(crate) fn contrast_checked(
    page: &Page,
    model: &Model,
    blocks: &[&Block],
    dark: bool,
) -> (Vec<Hit>, Vec<(String, Outcome)>) {
    let canvas = canvas(page, dark);
    let mut hits = Vec::new();
    let mut outcomes = Vec::new();
    let candidates = text_candidates(page, model, blocks);
    for (e, skipped) in &candidates {
        let measured = if *skipped {
            None
        } else {
            measure(page, e.node, canvas).and_then(|m| {
                if m.unknown
                    && m.reason == Reason::PositionedOverlap
                    && alone(page, model, &candidates, e)
                {
                    measure_over(page, e.node, canvas, true)
                } else {
                    Some(m)
                }
            })
        };
        let Some(m) = measured else {
            outcomes.push((e.key.clone(), Outcome::Skipped));
            continue;
        };
        outcomes.push((e.key.clone(), outcome(&m)));
        hits.extend(contrast_hit(e, &m));
    }
    (hits, outcomes)
}

/// Chrome paints the canvas dark only when the page opts in with `color-scheme`.
fn root_is_dark(page: &Page) -> bool {
    page.doc
        .try_root_element()
        .and_then(|n| n.primary_styles())
        .is_some_and(|s| value(&s, LonghandId::ColorScheme).contains("dark"))
}

pub(crate) struct Bar {
    pub(crate) element: usize,
    pub(crate) top: f32,
    pub(crate) bottom: f32,
    pub(crate) transformed: bool,
    /// A dialog, popup or closed panel: shown for a moment, not a persistent bar.
    pub(crate) overlay: bool,
}

const POPUP_ROLES: [&str; 2] = ["listbox", "menu"];

fn overlay(page: &Page, model: &Model, element: usize, controlled: &HashSet<String>) -> bool {
    let e = &model.elements[element];
    let Some(node) = page.doc.get_node(e.node) else {
        return false;
    };
    let attr = |name: &str| node.attr(name.into());
    e.inert
        || e.tag == "dialog"
        || attr("aria-modal") == Some("true")
        || attr("aria-hidden") == Some("true")
        || attr("popover").is_some()
        || attr("role").is_some_and(|r| POPUP_ROLES.contains(&r))
        || attr("id").is_some_and(|id| controlled.contains(id))
}

/// Ids of the popups that expanded controls show.
fn controlled(page: &Page) -> HashSet<String> {
    page.doc
        .query_selector_all("[aria-expanded=true]")
        .into_iter()
        .flatten()
        .filter_map(|n| page.doc.get_node(n))
        .flat_map(|n| {
            [local_name!("aria-controls"), local_name!("aria-owns")]
                .into_iter()
                .filter_map(|a| n.attr(a))
                .flat_map(str::split_ascii_whitespace)
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Fixed and sticky boxes across at least half the width, clipped to the viewport.
pub(crate) fn bars(page: &Page, model: &Model, size: Size) -> Vec<Bar> {
    let (width, height) = (size.width as f32, size.height as f32);
    let mut bars: Vec<Bar> = Vec::new();
    let controlled = controlled(page);
    for (i, e) in model.elements.iter().enumerate() {
        if !e.visible
            || bars
                .iter()
                .any(|b| within(&model.elements[b.element].key, &e.key))
        {
            continue;
        }
        let Some(styles) = page.doc.get_node(e.node).and_then(|n| n.primary_styles()) else {
            continue;
        };
        let shift = translation(&styles, &e.rect);
        let transformed = shift.is_none();
        let (dx, dy) = shift.unwrap_or_default();
        if e.rect.x + dx >= width || e.rect.right() + dx <= 0.0 {
            continue;
        }
        let position = *styles.get_box().get_position();
        let band = match position {
            Position::Fixed => Some((e.rect.y, e.rect.bottom())),
            Position::Sticky if scrolls_with_viewport(model, i) => {
                let px = |id| {
                    value(&styles, id)
                        .strip_suffix("px")
                        .and_then(|v| v.parse::<f32>().ok())
                };
                match (px(LonghandId::Top), px(LonghandId::Bottom)) {
                    (Some(top), _) => Some((top, top + e.rect.height)),
                    (None, Some(bottom)) => {
                        Some((height - bottom - e.rect.height, height - bottom))
                    }
                    _ => None,
                }
            }
            _ => None,
        };
        let Some((top, bottom)) = band.map(|(t, b)| (t + dy, b + dy)) else {
            continue;
        };
        if e.rect.width < width / 2.0 || bottom <= 0.0 || top >= height {
            continue;
        }
        if position == Position::Fixed
            && top <= 0.0
            && bottom >= height
            && scrolls_inside(page, model, i)
        {
            continue;
        }
        bars.push(Bar {
            element: i,
            top: top.max(0.0),
            bottom: bottom.min(height),
            transformed,
            overlay: overlay(page, model, i, &controlled),
        });
    }
    bars
}

/// The offset of a transform made of translations only, resolved against the element's box.
fn translation(styles: &ComputedValues, rect: &Rect) -> Option<(f32, f32)> {
    use style::values::computed::Length;
    use style::values::generics::transform::{TransformOperation as Op, Translate};
    if value(styles, LonghandId::Rotate) != "none" || value(styles, LonghandId::Scale) != "none" {
        return None;
    }
    let b = styles.get_box();
    let (w, h) = (Length::new(rect.width), Length::new(rect.height));
    let mut offset = match &b.translate {
        Translate::None => (0.0, 0.0),
        Translate::Translate(x, y, z) if z.px() == 0.0 => (x.resolve(w).px(), y.resolve(h).px()),
        Translate::Translate(..) => return None,
    };
    for op in b.transform.0.iter() {
        let (x, y) = match op {
            Op::Translate(x, y) => (x.resolve(w).px(), y.resolve(h).px()),
            Op::Translate3D(x, y, z) if z.px() == 0.0 => (x.resolve(w).px(), y.resolve(h).px()),
            Op::TranslateX(x) => (x.resolve(w).px(), 0.0),
            Op::TranslateY(y) => (0.0, y.resolve(h).px()),
            _ => return None,
        };
        offset = (offset.0 + x, offset.1 + y);
    }
    Some(offset)
}

pub(crate) fn sticky_space(bars: &[Bar], model: &Model, size: Size, options: &Options) -> Vec<Hit> {
    let height = size.height as f32;
    let cover = |keep: &dyn Fn(bool) -> bool| {
        let mut bands: Vec<(f32, f32)> = bars
            .iter()
            .filter(|b| !b.overlay && keep(b.transformed))
            .map(|b| (b.top, b.bottom))
            .collect();
        bands.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut total, mut reach) = (0.0, f32::NEG_INFINITY);
        for (top, bottom) in bands {
            let start = top.max(reach);
            if bottom > start {
                total += bottom - start;
            }
            reach = reach.max(bottom);
        }
        total / height * 100.0
    };
    let (sure, all) = (cover(&|t| !t), cover(&|_| true));
    let max = options.sticky_max;
    let severity = if sure > max {
        Severity::Warning
    } else if all > max {
        Severity::Unverified
    } else {
        return Vec::new();
    };
    let Some(largest) = bars
        .iter()
        .filter(|b| !b.overlay && (severity == Severity::Unverified || !b.transformed))
        .max_by(|a, b| (a.bottom - a.top).total_cmp(&(b.bottom - b.top)))
    else {
        return Vec::new();
    };
    let e = &model.elements[largest.element];
    vec![hit(
        Rule::StickySpace,
        severity,
        &e.key,
        &e.label,
        format!("fixed and sticky bars cover over {max}% of the viewport height"),
        Some(
            (max - if severity == Severity::Warning {
                sure
            } else {
                all
            }) / 100.0
                * height,
        ),
    )]
}

fn within(outer: &str, inner: &str) -> bool {
    inner
        .strip_prefix(outer)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// A full-height fixed box whose content scrolls inside it is the page's own viewport: an app shell.
fn scrolls_inside(page: &Page, model: &Model, element: usize) -> bool {
    use style::computed_values::overflow_y::T as Overflow;
    let key = &model.elements[element].key;
    model.elements.iter().any(|d| {
        d.scrolls
            && within(key, &d.key)
            && page
                .doc
                .get_node(d.node)
                .and_then(|n| n.primary_styles())
                .is_some_and(|s| matches!(s.clone_overflow_y(), Overflow::Auto | Overflow::Scroll))
    })
}

fn scrolls_with_viewport(model: &Model, element: usize) -> bool {
    let mut current = model.elements[element].parent;
    while let Some(i) = current {
        let e = &model.elements[i];
        if e.scrolls && !matches!(e.tag.as_str(), "html" | "body") {
            return false;
        }
        current = e.parent;
    }
    true
}

const TEXT_INPUTS: [&str; 12] = [
    "text",
    "email",
    "search",
    "tel",
    "url",
    "password",
    "number",
    "date",
    "datetime-local",
    "month",
    "time",
    "week",
];

pub(crate) fn input_zoom(page: &Page, model: &Model) -> Vec<Hit> {
    let mut out = Vec::new();
    for e in &model.elements {
        let Some(node) = page.doc.get_node(e.node) else {
            continue;
        };
        let editable = match e.tag.as_str() {
            "textarea" | "select" => true,
            "input" => node
                .attr(local_name!("type"))
                .is_none_or(|t| TEXT_INPUTS.contains(&t.to_ascii_lowercase().as_str())),
            _ => false,
        };
        if !editable || !e.visible {
            continue;
        }
        let Some(styles) = node.primary_styles() else {
            continue;
        };
        let size = styles.slow_clone_font_size().computed_size().px();
        if size < 16.0 {
            out.push(hit(
                Rule::InputZoom,
                Severity::Warning,
                &e.key,
                &e.label,
                format!("font-size {size}px, under 16px"),
                Some(size - 16.0),
            ));
        }
    }
    out
}

/// https://www.w3.org/WAI/standards-guidelines/act/rules/b4f0c3/
pub(crate) fn zoom_blocked(page: &Page) -> Vec<Hit> {
    let names = page.names();
    let mut out = Vec::new();
    for (id, (key, label)) in names {
        let Some(node) = page.doc.get_node(*id) else {
            continue;
        };
        if !node
            .element_data()
            .is_some_and(|d| &*d.name.local == "meta")
            || !node
                .attr(local_name!("name"))
                .is_some_and(|n| n.eq_ignore_ascii_case("viewport"))
        {
            continue;
        }
        let content = node
            .attr(local_name!("content"))
            .unwrap_or("")
            .to_ascii_lowercase();
        for part in content.split([',', ';']) {
            let Some((k, v)) = part.split_once('=') else {
                continue;
            };
            let (k, v) = (k.trim(), v.trim());
            let blocked = match k {
                "user-scalable" => matches!(v, "no" | "0"),
                "maximum-scale" => v.parse::<f32>().is_ok_and(|s| s < 2.0),
                _ => false,
            };
            if blocked {
                out.push(hit(
                    Rule::ZoomBlocked,
                    Severity::Error,
                    key,
                    label,
                    format!("{k}={v}"),
                    None,
                ));
            }
        }
    }
    out
}

pub(crate) fn seen(model: &Model) -> HashSet<String> {
    model
        .elements
        .iter()
        .filter(|e| e.visible)
        .map(|e| e.key.clone())
        .collect()
}

/// Outermost elements that `:hover` shows, holding text or a picture; the
/// ones focus also shows are dropped by the caller.
pub(crate) fn hover_only(
    page: &Page,
    hovered: &HashSet<String>,
    base: &HashSet<String>,
) -> Vec<Hit> {
    let mut keys: Vec<&String> = hovered.iter().filter(|k| !base.contains(*k)).collect();
    keys.sort();
    let names: std::collections::HashMap<&str, (NodeId, &str)> = page
        .names()
        .iter()
        .map(|(id, (k, l))| (k.as_str(), (*id, l.as_str())))
        .collect();
    let mut out = Vec::new();
    let mut shown: Vec<&str> = Vec::new();
    for key in keys {
        if shown.iter().any(|s| within(s, key)) {
            continue;
        }
        let Some(&(id, label)) = names.get(key.as_str()) else {
            continue;
        };
        let Some(node) = page.doc.get_node(id) else {
            continue;
        };
        let tag = node
            .element_data()
            .map(|d| d.name.local.to_string())
            .unwrap_or_default();
        if node.text_content().trim().is_empty() && !matches!(tag.as_str(), "img" | "svg") {
            continue;
        }
        shown.push(key);
        out.push(hit(
            Rule::HoverOnly,
            Severity::Warning,
            key,
            label,
            "shown on :hover, not on :focus or :focus-within".into(),
            None,
        ));
    }
    out
}

/// Each element's computed font size, for scaling: `(node, pseudo, px)`.
pub(crate) fn font_sizes(page: &Page) -> Vec<(NodeId, Option<&'static str>, f32)> {
    let mut out = Vec::new();
    for entry in page.entries() {
        let Some(node) = page.doc.get_node(entry.node) else {
            continue;
        };
        let pseudo = if entry.key.ends_with("::before") {
            Some("before")
        } else if entry.key.ends_with("::after") {
            Some("after")
        } else {
            None
        };
        let host = match pseudo {
            Some(_) => match node.parent {
                Some(p) => p,
                None => continue,
            },
            None => entry.node,
        };
        if let Some(styles) = node.primary_styles() {
            out.push((
                host,
                pseudo,
                styles.slow_clone_font_size().computed_size().px(),
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_toggles_are_replayed_while_nothing_they_read_changes() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("index.html"),
            "<!doctype html><style>a:focus { outline: 2px solid red }
             @media (min-width: 700px) { a:focus { outline-color: blue } }</style>
             <p><a href=#a>a</a></p>",
        )
        .unwrap();
        let source = crate::page::Source::Dir {
            root: dir.path().into(),
            base: String::new(),
        };
        let mut page = Page::load(&source, std::path::Path::new("index.html"), None).unwrap();
        let a = page.doc.query_selector("a").unwrap().unwrap();
        let targets = [Focusable {
            node: a,
            key: "a".into(),
            label: "a".into(),
        }];
        let mut toggled_at = |width| {
            page.resolve_at(Size { width, height: 600 });
            page.focus_only(None);
            let styles = page.styles_of(a).unwrap();
            focus_each(&mut page, &targets, &[], true, None);
            !page.unchanged(a, &styles)
        };
        assert!(toggled_at(600));
        assert!(!toggled_at(650));
        assert!(toggled_at(800));
    }

    #[test]
    fn wcag_ratios() {
        let black = [0.0; 3];
        let white = [1.0; 3];
        assert!((contrast_ratio(black, white) - 21.0).abs() < 0.01);
        assert!((contrast_ratio([0x77 as f32 / 255.0; 3], white) - 4.48).abs() < 0.01);
        assert!((contrast_ratio([0x76 as f32 / 255.0; 3], white) - 4.54).abs() < 0.01);
    }

    #[test]
    fn opacity_and_alpha_composite() {
        let layer = |bg: [f32; 4], opacity: f32| Layer {
            background: bg,
            image: false,
            gradient: false,
            gradients: Vec::new(),
            blend: false,
            opacity,
            layered: false,
        };
        let (under, over) = paint(
            &[
                layer([1.0, 1.0, 1.0, 1.0], 1.0),
                layer([0.0, 0.0, 0.0, 0.5], 1.0),
            ],
            &[],
            Pixel::WHITE,
            [1.0, 1.0, 1.0, 1.0],
        );
        assert_eq!(under.known(), [0.5; 3]);
        assert_eq!(over.known(), [1.0; 3]);
        let (_, faded) = paint(
            &[layer([1.0; 4], 1.0), layer([0.0, 0.0, 0.0, 0.0], 0.5)],
            &[],
            Pixel::WHITE,
            [0.0, 0.0, 0.0, 1.0],
        );
        assert_eq!(faded.known(), [0.5; 3]);
    }

    #[test]
    fn each_gradient_colour_is_painted_over_the_layers_beneath() {
        let layer = |background: [f32; 4], gradients: Vec<Vec<[f32; 4]>>| Layer {
            background,
            image: false,
            gradient: !gradients.is_empty(),
            gradients,
            blend: false,
            opacity: 1.0,
            layered: false,
        };
        let layers = [
            layer([0.0, 0.0, 0.0, 1.0], Vec::new()),
            layer([0.0; 4], vec![vec![[1.0, 1.0, 1.0, 0.5], [0.0; 4]]]),
        ];
        let under: Vec<[f32; 3]> = combinations(&layers)
            .unwrap()
            .iter()
            .map(|picks| paint(&layers, picks, Pixel::WHITE, [0.0; 4]).0.known())
            .collect();
        assert_eq!(under, vec![[0.5; 3], [0.0; 3]]);
        assert!(paint(&layers, &[], Pixel::WHITE, [0.0; 4]).0.unknown > 0.0);

        let many = layer([0.0; 4], vec![vec![[0.0; 4]; 17]; 3]);
        assert!(combinations(&[many]).is_none());
    }

    #[test]
    fn the_innermost_unknown_layer_gives_the_reason() {
        let layer = |background: [f32; 4], image: bool, layered: bool| Layer {
            background,
            image,
            gradient: false,
            gradients: Vec::new(),
            blend: false,
            opacity: 1.0,
            layered,
        };
        let clear = [0.0; 4];
        let white = [1.0; 4];
        assert_eq!(
            unknown_reason(&[layer(clear, true, false), layer(clear, false, true)]),
            Reason::PositionedOverlap
        );
        assert_eq!(
            unknown_reason(&[layer(clear, false, true), layer(clear, true, false)]),
            Reason::BackgroundImage
        );
        assert_eq!(
            unknown_reason(&[layer(clear, true, false), layer(white, false, false)]),
            Reason::Unresolved
        );
        let mut blended = layer(white, false, false);
        blended.blend = true;
        assert_eq!(
            unknown_reason(&[blended, layer(clear, true, false)]),
            Reason::Blend
        );
    }
}

/// WCAG F110: a bar at the viewport's edge that is taller than a focusable
/// control, with no `scroll-padding` keeping scrolled-to controls out from under it.
pub(crate) fn focus_obscured(
    page: &Page,
    model: &Model,
    bars: &[Bar],
    size: Size,
    padding: [Padding; 2],
) -> Vec<Hit> {
    let height = size.height as f32;
    let outside = |e: &crate::geometry::Element| {
        !bars
            .iter()
            .any(|b| within(&model.elements[b.element].key, &e.key))
    };
    let smallest = model
        .elements
        .iter()
        .filter(|e| e.visible && !e.layered && outside(e))
        .filter(|e| {
            page.doc.get_node(e.node).is_some_and(|n| {
                crate::a11y::focusable(n) && !crate::a11y::aria_hidden(page, e.node)
            })
        })
        .map(|e| e.rect.height)
        .fold(f32::INFINITY, f32::min);
    let mut out = Vec::new();
    for bar in bars.iter().filter(|b| !b.transformed) {
        let e = &model.elements[bar.element];
        let (edge, band, pad, property) = if bar.top <= 0.5 {
            ("top", bar.bottom, padding[0], "scroll-padding-top")
        } else if bar.bottom >= height - 0.5 {
            (
                "bottom",
                height - bar.top,
                padding[1],
                "scroll-padding-bottom",
            )
        } else {
            continue;
        };
        let (covered, severity) = match pad {
            Padding::None => (band, Severity::Warning),
            Padding::Px(px) => (band - px, Severity::Warning),
            Padding::Unknown => (band, Severity::Unverified),
        };
        if covered > 0.5 && smallest <= covered {
            out.push(hit(
                Rule::FocusObscured,
                severity,
                &e.key,
                &e.label,
                format!("can hide a focused control at the {edge} edge: set {property}"),
                Some(-covered),
            ));
        }
    }
    out
}

const PAINTED: [LonghandId; 17] = [
    LonghandId::OutlineStyle,
    LonghandId::OutlineWidth,
    LonghandId::OutlineColor,
    LonghandId::OutlineOffset,
    LonghandId::BackgroundColor,
    LonghandId::BackgroundImage,
    LonghandId::BoxShadow,
    LonghandId::Color,
    LonghandId::TextDecorationLine,
    LonghandId::TextDecorationColor,
    LonghandId::BorderTopColor,
    LonghandId::BorderRightColor,
    LonghandId::BorderBottomColor,
    LonghandId::BorderLeftColor,
    LonghandId::BorderBottomWidth,
    LonghandId::Opacity,
    LonghandId::Transform,
];

fn same(a: &Option<ServoArc<ComputedValues>>, b: &Option<ServoArc<ComputedValues>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => ServoArc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// `(struct, field)` of every field that differs in the style structs a focus
/// style can repaint. The patterns name every field, so a Stylo upgrade that
/// adds one does not build until it is listed.
fn differing(a: &ComputedValues, b: &ComputedValues) -> Vec<(&'static str, &'static str)> {
    let mut out = Vec::new();
    macro_rules! diff {
        ($get:ident, $name:literal, $S:ident { $($f:ident),* $(,)? }) => {{
            let (x, y) = (a.$get(), b.$get());
            if !std::ptr::eq(x, y) && x != y {
                let style_structs::$S { $($f),* } = x;
                $(if *$f != y.$f {
                    out.push(($name, stringify!($f)));
                })*
            }
        }};
    }
    diff!(
        get_outline,
        "the outline style struct",
        Outline {
            outline_color,
            outline_offset,
            outline_style,
            outline_width,
        }
    );
    diff!(
        get_background,
        "the background style struct",
        Background {
            background_color,
            background_image,
            background_position_x,
            background_position_y,
            background_repeat,
            background_size,
            background_attachment,
            background_clip,
            background_origin,
            background_blend_mode,
        }
    );
    diff!(
        get_border,
        "the border style struct",
        Border {
            border_image_outset,
            border_image_repeat,
            border_image_slice,
            border_image_source,
            border_image_width,
            border_top_color,
            border_right_color,
            border_bottom_color,
            border_left_color,
            border_top_style,
            border_right_style,
            border_bottom_style,
            border_left_style,
            border_top_width,
            border_right_width,
            border_bottom_width,
            border_left_width,
            border_top_left_radius,
            border_top_right_radius,
            border_bottom_right_radius,
            border_bottom_left_radius,
            corner_top_left_shape,
            corner_top_right_shape,
            corner_bottom_right_shape,
            corner_bottom_left_shape,
            box_decoration_break,
        }
    );
    diff!(
        get_effects,
        "the effects style struct",
        Effects {
            backdrop_filter,
            box_shadow,
            clip,
            filter,
            opacity,
            mix_blend_mode,
        }
    );
    diff!(
        get_inherited_text,
        "the inherited text style struct",
        InheritedText {
            color,
            letter_spacing,
            overflow_wrap,
            text_align,
            text_align_last,
            text_indent,
            text_justify,
            text_shadow,
            text_transform,
            word_break,
            word_spacing,
            _webkit_text_fill_color,
            forced_color_adjust,
            hyphenate_character,
            hyphenate_limit_chars,
            line_break,
            ruby_position,
            tab_size,
            text_autospace,
            text_box_edge,
            text_emphasis_color,
            text_emphasis_position,
            text_emphasis_style,
            text_underline_offset,
            text_underline_position,
            hyphens,
            ruby_align,
            text_combine_upright,
            text_rendering,
            _webkit_text_security,
            text_wrap_mode,
            text_wrap_style,
            white_space_collapse,
        }
    );
    diff!(
        get_text,
        "the text style struct",
        Text {
            text_box_trim,
            text_overflow,
            text_decoration_line,
            text_decoration_color,
            text_decoration_inset,
            initial_letter,
            text_decoration_thickness,
            unicode_bidi,
            text_decoration_style,
        }
    );
    diff!(
        get_box,
        "the box style struct",
        Box {
            _moz_default_appearance,
            line_clamp,
            alignment_baseline,
            anchor_name,
            anchor_scope,
            appearance,
            baseline_shift,
            baseline_source,
            clear,
            contain,
            container_name,
            container_type,
            display,
            float,
            fit_tolerance,
            offset_path,
            overflow_x,
            overflow_y,
            overscroll_behavior_x,
            overscroll_behavior_y,
            perspective,
            perspective_origin,
            position,
            rotate,
            scale,
            touch_action,
            transform,
            transform_box,
            transform_origin,
            transform_style,
            translate,
            will_change,
            zoom,
            _servo_top_layer,
            scroll_behavior,
            isolation,
            backface_visibility,
            original_display,
        }
    );
    out
}

fn longhand(field: &str) -> Option<LonghandId> {
    PropertyId::parse_enabled_for_all_content(&field.replace('_', "-"))
        .ok()?
        .longhand_id()
}

/// The longhands of `a` and `b` that differ, `PAINTED` ones compared as
/// resolved values. A difference no longhand explains is named by its struct.
fn longhands_differing(b: &ComputedValues, a: &ComputedValues) -> Vec<&'static str> {
    let fields = differing(b, a);
    if fields.is_empty() {
        return Vec::new();
    }
    let mut names: Vec<&'static str> = PAINTED
        .iter()
        .filter(|p| value(b, **p) != value(a, **p))
        .map(|p| p.name())
        .collect();
    for &(_, field) in &fields {
        if let Some(id) = longhand(field)
            && !PAINTED.contains(&id)
            && value(b, id) != value(a, id)
        {
            names.push(id.name());
        }
    }
    if names.is_empty() {
        let mut structs: Vec<&'static str> = fields.iter().map(|f| f.0).collect();
        structs.dedup();
        names.extend(structs);
    }
    names
}

/// The longhands of one element (or its `::before`/`::after`) that differ.
fn repainted(before: &Styles, after: &Styles) -> Vec<&'static str> {
    let mut out = Vec::new();
    for (slot, (b, a)) in before.iter().zip(after).enumerate() {
        if same(b, a) {
            continue;
        }
        match (b, a) {
            (Some(b), Some(a)) => out.extend(longhands_differing(b, a)),
            _ => out.push(["display", "::before", "::after"][slot]),
        }
    }
    out
}

pub(crate) struct Focusable {
    node: NodeId,
    key: String,
    label: String,
}

fn fill(page: &Page, node: NodeId) -> Pixel {
    paint(&layers(page, node), &[], Pixel::WHITE, [0.0; 4]).0
}

pub(crate) fn focusables(page: &Page, model: &Model) -> Vec<Focusable> {
    model
        .elements
        .iter()
        .filter(|e| e.reachable && !matches!(e.tag.as_str(), "html" | "body" | "iframe"))
        .filter(|e| {
            page.doc.get_node(e.node).is_some_and(|n| {
                crate::a11y::focusable(n) && !crate::a11y::aria_hidden(page, e.node)
            })
        })
        .map(|e| Focusable {
            node: e.node,
            key: e.key.clone(),
            label: e.label.clone(),
        })
        .collect()
}

#[derive(Default)]
pub(crate) struct Focused {
    pub visible: Vec<Hit>,
    pub contrast: Vec<Hit>,
}

fn root_or_body(page: &Page, node: NodeId) -> bool {
    page.doc
        .get_node(node)
        .and_then(|n| n.element_data())
        .is_some_and(|d| matches!(&*d.name.local, "html" | "body"))
}

fn within_any(page: &Page, node: NodeId, ids: &HashSet<NodeId>) -> bool {
    let mut current = Some(node);
    while let Some(id) = current {
        if ids.contains(&id) {
            return true;
        }
        current = page.doc.get_node(id).and_then(|n| n.parent);
    }
    false
}

/// One call's toggles, replayed while nothing they read has changed.
pub(crate) struct FocusMemo {
    before: Vec<(NodeId, Styles)>,
    toggles: Vec<Toggle>,
    clock: f64,
}

struct Toggle {
    node: NodeId,
    key: String,
    label: String,
    shown: Vec<Hit>,
    changed: HashSet<NodeId>,
    measured: HashMap<NodeId, Option<Measure>>,
}

/// Focuses each control alone, as Tab does: `:focus` on it, `:focus-within` on
/// its ancestors. Restyles without layout, so a focus style that moves things
/// is judged with the unfocused boxes. `contrast` rechecks the text whose
/// colours or backgrounds changed (`Some(dark)`).
///
/// What a toggle finds reads styles only, so another viewport with the same
/// styles, media results and attributes reuses the toggles of the last one.
pub(crate) fn focus_each(
    page: &mut Page,
    targets: &[Focusable],
    text: &[Text],
    visible: bool,
    contrast: Option<bool>,
) -> Focused {
    page.focus_only(None);
    let before = page.styles();
    let reachable: std::collections::HashMap<NodeId, &Text> =
        text.iter().map(|e| (e.node, e)).collect();
    let key = memo_key(page, visible, contrast);
    if let Some(key) = key
        && let Some(out) = replay(
            page,
            key,
            &before,
            targets,
            contrast.map(|_| text),
            &reachable,
        )
    {
        return out;
    }
    let start = page.clock();
    let fills: Vec<Pixel> = targets.iter().map(|t| fill(page, t.node)).collect();
    let mut out = Focused::default();
    let mut outcomes: Option<Vec<Toggle>> = key.map(|_| Vec::with_capacity(targets.len()));
    for (t, &unfocused) in targets.iter().zip(&fills) {
        page.focus_only(Some(t.node));
        if page.doc.is_animating() {
            outcomes = None;
        }
        let mut changed: Vec<(NodeId, Vec<&'static str>)> = Vec::new();
        for (id, old) in &before {
            if page.unchanged(*id, old) {
                continue;
            }
            let Some(new) = page.styles_of(*id) else {
                continue;
            };
            if new.iter().flatten().any(|s| {
                s.flags.intersects(
                    style::computed_value_flags::ComputedValueFlags::USES_VIEWPORT_UNITS,
                )
            }) {
                outcomes = None;
            }
            let names = repainted(old, &new);
            if !names.is_empty() {
                changed.push((*id, names));
            }
        }
        let shown: Vec<Hit> = if visible {
            judge(page, t, unfocused, &changed).into_iter().collect()
        } else {
            Vec::new()
        };
        let ids: HashSet<NodeId> = changed.iter().map(|c| c.0).collect();
        let measured: Vec<(NodeId, Option<Measure>)> = match contrast {
            Some(dark) if !changed.is_empty() => {
                let canvas = canvas(page, dark);
                text.iter()
                    .filter(|e| within_any(page, e.node, &ids))
                    .map(|e| (e.node, measure(page, e.node, canvas)))
                    .collect()
            }
            _ => Vec::new(),
        };
        out.visible.extend(shown.iter().cloned());
        out.contrast.extend(
            measured
                .iter()
                .filter_map(|(node, m)| contrast_hit(reachable.get(node)?, m.as_ref()?)),
        );
        if let Some(outcomes) = outcomes.as_mut() {
            outcomes.push(Toggle {
                node: t.node,
                key: t.key.clone(),
                label: t.label.clone(),
                shown,
                changed: ids,
                measured: measured.into_iter().collect(),
            });
        }
    }
    page.focus_only(None);
    if let (Some(key), Some(outcomes)) = (key, outcomes)
        && !page.doc.is_animating()
    {
        let clock = page.clock() - start;
        page.focus_memo.insert(
            key,
            FocusMemo {
                before,
                toggles: outcomes,
                clock,
            },
        );
    }
    out
}

/// What the toggles read besides the styles: the options, the colour scheme,
/// every media condition and every attribute. `None` while anything animates,
/// as toggles then sample the animations.
fn memo_key(page: &mut Page, visible: bool, contrast: Option<bool>) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    if page.doc.is_animating() {
        return None;
    }
    let media = page.media_results()?;
    let mut hasher = std::hash::DefaultHasher::new();
    (visible, contrast, page.dark(), media).hash(&mut hasher);
    page.attributes_fingerprint().hash(&mut hasher);
    Some(hasher.finish())
}

fn replay(
    page: &mut Page,
    key: u64,
    before: &[(NodeId, Styles)],
    targets: &[Focusable],
    text: Option<&[Text]>,
    reachable: &HashMap<NodeId, &Text>,
) -> Option<Focused> {
    let memo = page.focus_memo.get(&key)?;
    let same_targets = memo.toggles.len() == targets.len()
        && memo
            .toggles
            .iter()
            .zip(targets)
            .all(|(o, t)| o.node == t.node && o.key == t.key && o.label == t.label);
    let same_styles = memo.before.len() == before.len()
        && memo
            .before
            .iter()
            .zip(before)
            .all(|((a, x), (b, y))| a == b && crate::page::same_styles(x, y));
    if !same_targets || !same_styles {
        return None;
    }
    let mut out = Focused::default();
    for o in &memo.toggles {
        out.visible.extend(o.shown.iter().cloned());
        let text = text.unwrap_or_default();
        for e in text.iter().filter(|e| within_any(page, e.node, &o.changed)) {
            let m = o.measured.get(&e.node)?;
            if let Some(hit) = m
                .as_ref()
                .and_then(|m| contrast_hit(reachable.get(&e.node)?, m))
            {
                out.contrast.push(hit);
            }
        }
    }
    let clock = memo.clock;
    page.advance_clock(clock);
    Some(out)
}

/// An error when nothing painted changes (WCAG F78); a pass for an outline
/// (on the control or an element repainted with it) or a 3:1 background
/// change; otherwise unverified.
fn judge(
    page: &Page,
    t: &Focusable,
    unfocused: Pixel,
    changed: &[(NodeId, Vec<&'static str>)],
) -> Option<Hit> {
    let mut shown: Vec<&(NodeId, Vec<&'static str>)> = changed
        .iter()
        .filter(|(id, _)| !root_or_body(page, *id))
        .collect();
    let verdict = |severity, subject| {
        Some(hit(
            Rule::FocusVisible,
            severity,
            &t.key,
            &t.label,
            subject,
            None,
        ))
    };
    if shown.is_empty() {
        return verdict(Severity::Error, "nothing changes on focus".into());
    }
    shown.sort_by_key(|(id, _)| *id != t.node);
    let names = page.names();
    let mut weak = None;
    for (id, props) in &shown {
        if !props.iter().any(|p| p.starts_with("outline")) {
            continue;
        }
        let Some(styles) = page.computed(*id) else {
            continue;
        };
        let outline = value(&styles, LonghandId::OutlineStyle);
        let width = styles.get_outline().outline_width.0.to_f32_px();
        if outline == "auto" {
            return None;
        }
        if outline == "none" || width < 1.0 {
            continue;
        }
        let parent = page.doc.get_node(*id).and_then(|n| n.parent);
        let around = parent.map_or(Pixel::WHITE, |p| fill(page, p));
        if around.unknown > 0.01 {
            return None;
        }
        let color = rgba(styles.resolve_color(&styles.get_outline().outline_color));
        let drawn = around.under(color);
        let ratio = contrast_ratio(drawn.known(), around.known());
        if ratio + 0.005 >= 3.0 {
            return None;
        }
        let on = if *id == t.node {
            String::new()
        } else {
            format!(" on {}", names.get(id).map_or("its container", |n| &n.1))
        };
        weak.get_or_insert(format!(
            "focus outline{on} {:.2}:1 against its background, needs 3:1 ({} on {})",
            ratio,
            hex(drawn.known()),
            hex(around.known())
        ));
    }
    if let Some(subject) = weak {
        return verdict(Severity::Warning, subject);
    }
    let filled = fill(page, t.node);
    if filled.unknown <= 0.01
        && unfocused.unknown <= 0.01
        && contrast_ratio(filled.known(), unfocused.known()) >= 3.0
    {
        return None;
    }
    let mut props: Vec<&str> = shown.iter().flat_map(|(_, p)| p.iter().copied()).collect();
    props.sort_unstable();
    props.dedup();
    verdict(
        Severity::Unverified,
        format!("focus changes {}: check it is visible", props.join(", ")),
    )
}
