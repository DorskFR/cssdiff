//! Taffy lays a flex or grid container out in block flow at its content
//! height: it applies `aspect-ratio` to a styled size, never to the width the
//! block stretches it to. Each such box gets the height its ratio gives its
//! laid-out width, pinned in a user-agent sheet, until the viewport changes.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use blitz_dom::{CopyStyleGetters, LocalName, Namespace, NodeId, QualName, UserAgentStylesheet};
use style::computed_values::box_sizing::T as BoxSizing;
use style::properties::ComputedValues;
use style::values::computed::Overflow;
use style::values::generics::length::{GenericMaxSize, GenericSize};
use style::values::generics::position::PreferredRatio;
use style::values::specified::box_::{DisplayInside, DisplayOutside};

use crate::page::{Page, Size};

const ATTR: &str = "data-cssdiff-ratio";
const MAX_PASSES: usize = 4;

#[derive(Default)]
pub(crate) struct Ratios {
    pins: BTreeMap<NodeId, f32>,
    sheet: Option<UserAgentStylesheet>,
    size: Option<Size>,
}

pub(crate) fn setup(page: &Page) -> Option<Ratios> {
    page.css_sources()
        .iter()
        .any(|(css, _)| css.contains("aspect-ratio"))
        .then(Ratios::default)
}

pub(crate) fn reset(page: &mut Page, size: Size) {
    let Some(mut ratios) = page.ratios.take() else {
        return;
    };
    if ratios.size != Some(size) && !ratios.pins.is_empty() {
        let old = std::mem::take(&mut ratios.pins);
        apply(page, &mut ratios, &old);
    }
    ratios.size = Some(size);
    page.ratios = Some(ratios);
}

pub(crate) fn settle(page: &mut Page) -> bool {
    let Some(mut ratios) = page.ratios.take() else {
        return false;
    };
    let mut moved = false;
    for _ in 0..MAX_PASSES {
        let mut wanted = ratios.pins.clone();
        wanted.extend(heights(page, &ratios.pins));
        let same = wanted.len() == ratios.pins.len()
            && wanted
                .iter()
                .zip(&ratios.pins)
                .all(|((a, h), (b, g))| a == b && (h - g).abs() <= 0.01);
        if same {
            break;
        }
        let old = std::mem::replace(&mut ratios.pins, wanted);
        apply(page, &mut ratios, &old);
        page.relayout();
        moved = true;
    }
    page.ratios = Some(ratios);
    moved
}

fn apply(page: &mut Page, ratios: &mut Ratios, old: &BTreeMap<NodeId, f32>) {
    let mut css = String::new();
    for (node, h) in &ratios.pins {
        writeln!(
            css,
            "[{ATTR}=\"{}\"] {{ height: {h}px !important; }}",
            node.as_u64()
        )
        .unwrap();
    }
    if let Some(sheet) = ratios.sheet.take() {
        page.remove_ua_sheet(&sheet);
    }
    if !css.is_empty() {
        ratios.sheet = Some(page.add_ua_sheet(&css));
    }
    let qual = QualName::new(None, Namespace::from(""), LocalName::from(ATTR));
    let mut mutator = page.doc.mutate();
    for node in old.keys().filter(|n| !ratios.pins.contains_key(n)) {
        mutator.clear_attribute(*node, qual.clone());
    }
    for node in ratios.pins.keys().filter(|n| !old.contains_key(n)) {
        mutator.set_attribute(*node, qual.clone(), &node.as_u64().to_string());
    }
}

fn heights(page: &Page, pinned: &BTreeMap<NodeId, f32>) -> Vec<(NodeId, f32)> {
    let mut out = Vec::new();
    let mut stack = vec![page.doc.root_node().id];
    while let Some(id) = stack.pop() {
        let Some(node) = page.doc.get_node(id) else {
            continue;
        };
        stack.extend(node.children.iter().rev().copied());
        let Some(styles) = node.primary_styles() else {
            continue;
        };
        let Some(ratio) = ratio(&styles) else {
            continue;
        };
        let in_flow = node
            .parent
            .and_then(|p| page.doc.get_node(p))
            .and_then(|p| p.primary_styles())
            .is_some_and(|p| {
                p.writing_mode.is_horizontal()
                    && matches!(
                        p.get_box().slow_clone_display().inside(),
                        DisplayInside::Flow | DisplayInside::FlowRoot
                    )
            });
        if !in_flow {
            continue;
        }
        let l = node.final_layout();
        let pb_x = l.padding.left + l.padding.right + l.border.left + l.border.right;
        let pb_y = l.padding.top + l.padding.bottom + l.border.top + l.border.bottom;
        let content_box = styles.get_position().box_sizing == BoxSizing::ContentBox;
        let height = if content_box {
            (l.size.width - pb_x).max(0.0) / ratio + pb_y
        } else {
            (l.size.width / ratio).max(pb_y)
        };
        let clips = styles.clone_overflow_x() != Overflow::Visible
            || styles.clone_overflow_y() != Overflow::Visible;
        let off = if clips {
            (l.size.height - height).abs() > 0.5
        } else {
            l.size.height < height - 0.5
        };
        if pinned.contains_key(&id) || off {
            out.push((id, if content_box { height - pb_y } else { height }));
        }
    }
    out
}

fn ratio(styles: &ComputedValues) -> Option<f32> {
    let b = styles.get_box();
    let display = b.slow_clone_display();
    if display.outside() != DisplayOutside::Block
        || !matches!(display.inside(), DisplayInside::Flex | DisplayInside::Grid)
        || b.slow_clone_position().is_absolutely_positioned()
        || b.slow_clone_float() != style::values::computed::Float::None
        || !styles.writing_mode.is_horizontal()
    {
        return None;
    }
    let p = styles.get_position();
    let PreferredRatio::Ratio(r) = p.aspect_ratio.ratio else {
        return None;
    };
    if r.is_degenerate() {
        return None;
    }
    let no_min = match &p.min_height {
        GenericSize::Auto => true,
        GenericSize::LengthPercentage(lp) => lp.0.to_length().is_some_and(|l| l.px() == 0.0),
        _ => false,
    };
    (matches!(p.width, GenericSize::Auto)
        && matches!(p.height, GenericSize::Auto)
        && no_min
        && matches!(p.max_height, GenericMaxSize::None))
    .then(|| r.0.0 / r.1.0)
}
