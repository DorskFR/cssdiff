use std::collections::HashSet;

use blitz_dom::{NodeId, local_name};
use style::computed_values::position::T as Position;
use style::properties::{ComputedValues, LonghandId, PropertyDeclarationId};
use style::values::computed::Image;

use crate::geometry::Model;
use crate::layout::{Hit, Options, Rule, Severity};
use crate::lines::Block;
use crate::page::{Page, Size};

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
    image: bool,
    opacity: f32,
    /// Positioned out of the flow: whatever it is drawn over is unknown.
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
        {
            let background = styles.get_background();
            out.push(Layer {
                background: rgba(styles.resolve_color(&background.background_color)),
                image: background
                    .background_image
                    .0
                    .iter()
                    .any(|i| !matches!(i, Image::None)),
                opacity: styles.get_effects().opacity,
                layered: matches!(
                    styles.clone_position(),
                    Position::Absolute | Position::Fixed
                ) && !matches!(&*node.element_data().unwrap().name.local, "html" | "body"),
            });
        }
        current = node.parent;
    }
    out.reverse();
    out
}

/// `(background, text)` pixels.
fn paint(layers: &[Layer], canvas: Pixel, text: [f32; 4]) -> (Pixel, Pixel) {
    fn walk(layers: &[Layer], under: Pixel, text: Option<[f32; 4]>) -> Pixel {
        let Some((layer, inner)) = layers.split_first() else {
            return match text {
                Some(t) => under.under(t),
                None => under,
            };
        };
        let base = if layer.layered { Pixel::UNKNOWN } else { under };
        let own = if layer.image {
            Pixel::UNKNOWN
        } else {
            base.under(layer.background)
        };
        let group = walk(inner, own, text);
        under.mix(group, layer.opacity)
    }
    (walk(layers, canvas, None), walk(layers, canvas, Some(text)))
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
    let canvas = if dark && root_is_dark(page) {
        Pixel {
            rgb: [0x12 as f32 / 255.0; 3],
            unknown: 0.0,
        }
    } else {
        Pixel::WHITE
    };
    let mut done: HashSet<usize> = HashSet::new();
    let mut out = Vec::new();
    for block in blocks {
        if model.view(block).is_none() {
            continue;
        }
        for line in &block.lines {
            for &(brush, _) in &line.pieces {
                let Some(i) = element_of(page, model, brush) else {
                    continue;
                };
                if !done.insert(i) {
                    continue;
                }
                let e = &model.elements[i];
                if !e.visible || disabled(page, e.node) {
                    continue;
                }
                let Some(styles) = page.doc.get_node(e.node).and_then(|n| n.primary_styles())
                else {
                    continue;
                };
                let text = rgba(styles.clone_color());
                if text[3] == 0.0 {
                    continue;
                }
                let size = styles.clone_font_size().computed_size().px();
                let bold = styles.clone_font_weight().value() >= 700.0;
                let large = size >= 24.0 || (bold && size >= 18.66);
                let needed = if large { 3.0 } else { 4.5 };
                let (under, over) = paint(&layers(page, e.node), canvas, text);
                let ratio = contrast_ratio(over.known(), under.known());
                let unknown = under.unknown.max(over.unknown) > 0.01;
                if ratio + 0.005 >= needed && !unknown {
                    continue;
                }
                let shadow = !styles.clone_text_shadow().0.is_empty();
                let severity = if unknown || shadow {
                    Severity::Unverified
                } else {
                    Severity::Error
                };
                let subject = if unknown {
                    format!(
                        "{} text over an image or other content, needs {needed}:1",
                        hex(over.known())
                    )
                } else {
                    format!(
                        "{:.2}:1, needs {needed}:1 ({} on {})",
                        ratio,
                        hex(over.known()),
                        hex(under.known())
                    )
                };
                out.push(hit(
                    Rule::Contrast,
                    severity,
                    &e.key,
                    &e.label,
                    subject,
                    None,
                ));
            }
        }
    }
    out
}

/// Chrome paints the canvas dark only when the page opts in with `color-scheme`.
fn root_is_dark(page: &Page) -> bool {
    page.doc
        .try_root_element()
        .and_then(|n| n.primary_styles())
        .is_some_and(|s| value(&s, LonghandId::ColorScheme).contains("dark"))
}

/// Fixed and sticky bars across most of the width, and how much of the
/// viewport height they cover together.
pub(crate) fn sticky_space(page: &Page, model: &Model, size: Size, options: &Options) -> Vec<Hit> {
    let (width, height) = (size.width as f32, size.height as f32);
    let mut bars: Vec<(usize, f32, f32, bool)> = Vec::new();
    for (i, e) in model.elements.iter().enumerate() {
        if !e.visible
            || bars
                .iter()
                .any(|&(b, ..)| within(&model.elements[b].key, &e.key))
        {
            continue;
        }
        let Some(styles) = page.doc.get_node(e.node).and_then(|n| n.primary_styles()) else {
            continue;
        };
        let transformed = value(&styles, LonghandId::Transform) != "none";
        let band = match styles.clone_position() {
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
        let Some((top, bottom)) = band else { continue };
        if e.rect.width < width / 2.0 || bottom <= 0.0 || top >= height {
            continue;
        }
        bars.push((i, top.max(0.0), bottom.min(height), transformed));
    }
    let cover = |keep: &dyn Fn(bool) -> bool| {
        let mut bands: Vec<(f32, f32)> = bars
            .iter()
            .filter(|b| keep(b.3))
            .map(|b| (b.1, b.2))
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
    let Some(&(largest, ..)) = bars
        .iter()
        .filter(|b| severity == Severity::Unverified || !b.3)
        .max_by(|a, b| (a.2 - a.1).total_cmp(&(b.2 - b.1)))
    else {
        return Vec::new();
    };
    let e = &model.elements[largest];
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
        let size = styles.clone_font_size().computed_size().px();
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
            out.push((host, pseudo, styles.clone_font_size().computed_size().px()));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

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
            opacity,
            layered: false,
        };
        let (under, over) = paint(
            &[
                layer([1.0, 1.0, 1.0, 1.0], 1.0),
                layer([0.0, 0.0, 0.0, 0.5], 1.0),
            ],
            Pixel::WHITE,
            [1.0, 1.0, 1.0, 1.0],
        );
        assert_eq!(under.known(), [0.5; 3]);
        assert_eq!(over.known(), [1.0; 3]);
        let (_, faded) = paint(
            &[layer([1.0; 4], 1.0), layer([0.0, 0.0, 0.0, 0.0], 0.5)],
            Pixel::WHITE,
            [0.0, 0.0, 0.0, 1.0],
        );
        assert_eq!(faded.known(), [0.5; 3]);
    }
}
