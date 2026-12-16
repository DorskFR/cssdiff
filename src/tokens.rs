use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write;
use std::path::Path;

use anyhow::{Context, Result, bail};
use blitz_dom::{DocumentConfig, Node, NodeId};
use blitz_html::HtmlDocument;
use blitz_traits::shell::{ColorScheme, Viewport};
use serde::{Deserialize, Serialize};
use style::properties::{ComputedValues, LonghandId, PropertyDeclarationId};
use style::servo_arc::Arc as ServoArc;

use crate::baseline::RunRecord;
use crate::page::{Page, Size, Source};

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    clap::ValueEnum,
)]
#[serde(rename_all = "kebab-case")]
pub enum Category {
    /// Margins, paddings and gaps
    Spacing,
    FontSize,
    LineHeight,
    FontWeight,
    FontFamily,
    /// Text colour
    Color,
    /// Background colour
    Background,
    BorderColor,
    BorderWidth,
    /// Corner radii
    Radius,
    /// Box shadows
    Shadow,
}

impl Category {
    pub const ALL: [Category; 11] = [
        Category::Spacing,
        Category::FontSize,
        Category::LineHeight,
        Category::FontWeight,
        Category::FontFamily,
        Category::Color,
        Category::Background,
        Category::BorderColor,
        Category::BorderWidth,
        Category::Radius,
        Category::Shadow,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Category::Spacing => "spacing",
            Category::FontSize => "font-size",
            Category::LineHeight => "line-height",
            Category::FontWeight => "font-weight",
            Category::FontFamily => "font-family",
            Category::Color => "color",
            Category::Background => "background",
            Category::BorderColor => "border-color",
            Category::BorderWidth => "border-width",
            Category::Radius => "radius",
            Category::Shadow => "shadow",
        }
    }

    /// The property a scale value of this category is resolved with, and a
    /// value it cannot be confused with.
    fn probe(self) -> (&'static str, &'static str) {
        match self {
            Category::Spacing => ("padding-left", "1234.5px"),
            Category::FontSize => ("font-size", "1234.5px"),
            Category::LineHeight => ("line-height", "1234.5px"),
            Category::FontWeight => ("font-weight", "123"),
            Category::FontFamily => ("font-family", "cssdiff-sentinel"),
            Category::Color => ("color", "rgb(1, 2, 3)"),
            Category::Background => ("background-color", "rgb(1, 2, 3)"),
            Category::BorderColor => ("border-top-color", "rgb(1, 2, 3)"),
            Category::BorderWidth => ("border-top-width", "1234.5px"),
            Category::Radius => ("border-top-left-radius", "1234.5px"),
            Category::Shadow => ("box-shadow", "rgb(1, 2, 3) 1px 2px 3px"),
        }
    }

    fn is_color(self) -> bool {
        matches!(
            self,
            Category::Color | Category::Background | Category::BorderColor
        )
    }

    /// Categories a site's `:root` variables are checked against with `--scale site`.
    fn in_site_scale(self) -> bool {
        matches!(
            self,
            Category::Spacing
                | Category::FontSize
                | Category::Color
                | Category::Background
                | Category::BorderColor
                | Category::Radius
                | Category::Shadow
        )
    }
}

fn value(styles: &ComputedValues, id: LonghandId) -> String {
    styles.computed_value_to_string(PropertyDeclarationId::Longhand(id))
}

/// Values rendered by one element: `(category, value)`.
fn samples(node: &Node, styles: &ComputedValues) -> Vec<(Category, String)> {
    use LonghandId as L;
    let mut out = Vec::new();
    for id in [
        L::MarginTop,
        L::MarginRight,
        L::MarginBottom,
        L::MarginLeft,
        L::PaddingTop,
        L::PaddingRight,
        L::PaddingBottom,
        L::PaddingLeft,
        L::RowGap,
        L::ColumnGap,
    ] {
        let v = value(styles, id);
        if !matches!(v.as_str(), "0px" | "auto" | "normal") {
            out.push((Category::Spacing, v));
        }
    }
    let has_text = node.children.iter().any(|&c| {
        node.with(c)
            .text_data()
            .is_some_and(|t| !t.content.trim().is_empty())
    });
    if has_text {
        out.push((Category::FontSize, value(styles, L::FontSize)));
        out.push((Category::LineHeight, value(styles, L::LineHeight)));
        out.push((Category::FontWeight, value(styles, L::FontWeight)));
        out.push((Category::FontFamily, value(styles, L::FontFamily)));
        out.push((Category::Color, value(styles, L::Color)));
    }
    let background = value(styles, L::BackgroundColor);
    if !is_transparent(&background) {
        out.push((Category::Background, background));
    }
    for (width, color) in [
        (L::BorderTopWidth, L::BorderTopColor),
        (L::BorderRightWidth, L::BorderRightColor),
        (L::BorderBottomWidth, L::BorderBottomColor),
        (L::BorderLeftWidth, L::BorderLeftColor),
    ] {
        let w = value(styles, width);
        let c = value(styles, color);
        if w != "0px" && !is_transparent(&c) {
            out.push((Category::BorderWidth, w));
            out.push((Category::BorderColor, c));
        }
    }
    for id in [
        L::BorderTopLeftRadius,
        L::BorderTopRightRadius,
        L::BorderBottomRightRadius,
        L::BorderBottomLeftRadius,
    ] {
        let v = value(styles, id);
        if v != "0px" {
            out.push((Category::Radius, v));
        }
    }
    let shadow = value(styles, L::BoxShadow);
    if shadow != "none" {
        out.push((Category::Shadow, shadow));
    }
    out
}

fn is_transparent(color: &str) -> bool {
    color == "transparent" || parse_rgb(color).is_some_and(|c| c[3] == 0.0)
}

#[derive(Debug, Default)]
struct Usage {
    elements: BTreeSet<(String, String)>,
    example: Option<(String, String)>,
    /// The value with each element's own `color` written as `currentcolor`.
    current: BTreeMap<String, BTreeSet<(String, String)>>,
}

const CURRENT: &str = "currentcolor";

/// Colour the probe gives a `currentColor` value, so it can be told apart.
const CURRENT_PROBE: &str = "rgb(201, 3, 107)";

#[derive(Debug, Default)]
pub struct Census {
    values: BTreeMap<(Category, String), Usage>,
    /// `:root` custom properties, after `var()` substitution.
    root_tokens: BTreeSet<String>,
    root_font_size: Option<String>,
}

impl Census {
    pub fn merge(&mut self, other: Census) {
        for (k, u) in other.values {
            let mine = self.values.entry(k).or_default();
            mine.elements.extend(u.elements);
            for (form, elements) in u.current {
                mine.current.entry(form).or_default().extend(elements);
            }
            if mine.example.is_none() {
                mine.example = u.example;
            }
        }
        self.root_tokens.extend(other.root_tokens);
        if self.root_font_size.is_none() {
            self.root_font_size = other.root_font_size;
        }
    }

    pub fn from_page(p: PageCensus) -> Census {
        let element = |i: usize| (p.page.clone(), i.to_string());
        Census {
            values: p
                .values
                .into_iter()
                .map(|v| {
                    let usage = Usage {
                        elements: (0..v.elements).map(element).collect(),
                        example: v.example.map(|label| (p.page.clone(), label)),
                        current: v
                            .current
                            .into_iter()
                            .map(|(form, ids)| (form, ids.into_iter().map(element).collect()))
                            .collect(),
                    };
                    ((v.category, v.value), usage)
                })
                .collect(),
            root_tokens: p.root_tokens.into_iter().collect(),
            root_font_size: p.root_font_size,
        }
    }
}

#[derive(Debug, Default)]
struct PageUsage {
    elements: BTreeSet<u32>,
    label: Option<String>,
    current: BTreeMap<String, BTreeSet<u32>>,
}

/// The values one page renders, taken at each viewport it is laid out at.
#[derive(Debug, Default)]
pub struct PageTokens {
    ids: HashMap<String, u32>,
    /// The styles each element was last recorded with: the same styles add nothing.
    recorded: HashMap<u32, ServoArc<ComputedValues>>,
    root: Option<ServoArc<ComputedValues>>,
    values: BTreeMap<(Category, String), PageUsage>,
    root_tokens: BTreeSet<String>,
    root_font_size: Option<String>,
}

impl PageTokens {
    /// Adds the values `page` renders at its current viewport.
    pub fn record(&mut self, page: &Page) {
        for entry in page.entries() {
            let Some(node) = page.doc.get_node(entry.node) else {
                continue;
            };
            let Some(styles) = node.primary_styles() else {
                continue;
            };
            if styles.get_box().display.is_none()
                || value(&styles, LonghandId::Visibility) != "visible"
            {
                continue;
            }
            let next = self.ids.len() as u32;
            let id = *self.ids.entry(entry.key).or_insert(next);
            if self
                .recorded
                .get(&id)
                .is_some_and(|s| ServoArc::ptr_eq(s, &styles))
            {
                continue;
            }
            self.recorded.insert(id, ServoArc::clone(&styles));
            let color = value(&styles, LonghandId::Color);
            for (category, v) in samples(node, &styles) {
                let form = (category != Category::Color && v.contains(&color))
                    .then(|| v.replace(&color, CURRENT));
                let usage = self.values.entry((category, v)).or_default();
                if let Some(form) = form {
                    usage.current.entry(form).or_default().insert(id);
                }
                usage.elements.insert(id);
                usage.label.get_or_insert_with(|| entry.label.clone());
            }
        }
        if let Some(root) = page.doc.try_root_element()
            && let Some(styles) = root.primary_styles()
            && !self
                .root
                .as_ref()
                .is_some_and(|s| ServoArc::ptr_eq(s, &styles))
        {
            self.root = Some(ServoArc::clone(&styles));
            self.root_font_size
                .get_or_insert_with(|| value(&styles, LonghandId::FontSize));
            for (_, v) in styles.custom_properties().inherited.iter() {
                if let Some(v) = v {
                    self.root_tokens.insert(v.to_variable_value().css.clone());
                }
            }
        }
    }

    pub fn finish(self, name: &str) -> PageCensus {
        PageCensus {
            page: name.to_string(),
            root_font_size: self.root_font_size,
            root_tokens: self.root_tokens.into_iter().collect(),
            values: self
                .values
                .into_iter()
                .map(|((category, value), u)| {
                    let index: HashMap<u32, usize> = u
                        .elements
                        .iter()
                        .enumerate()
                        .map(|(i, &e)| (e, i))
                        .collect();
                    ValueCensus {
                        category,
                        value,
                        elements: u.elements.len(),
                        example: u.label,
                        current: u
                            .current
                            .into_iter()
                            .map(|(form, elements)| {
                                (form, elements.iter().map(|e| index[e]).collect())
                            })
                            .collect(),
                    }
                })
                .collect(),
        }
    }
}

/// The values one page renders. Elements are counted, not named: a report
/// only needs how many there are and which ones a `currentColor` form covers.
#[derive(Debug, Serialize, Deserialize)]
pub struct PageCensus {
    pub page: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    root_font_size: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    root_tokens: Vec<String>,
    values: Vec<ValueCensus>,
}

#[derive(Debug, Serialize, Deserialize)]
struct ValueCensus {
    category: Category,
    value: String,
    elements: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    example: Option<String>,
    /// Indices among the value's elements, per `currentcolor` form.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    current: BTreeMap<String, Vec<usize>>,
}

pub const CENSUS_VERSION: u32 = 1;

/// What `layout --tokens-out` writes and `tokens --census` reads.
#[derive(Debug, Serialize, Deserialize)]
pub struct CensusFile {
    pub version: u32,
    pub device: String,
    pub viewports: Vec<String>,
    pub pages: Vec<PageCensus>,
}

impl CensusFile {
    pub fn write(&self, path: &Path) -> Result<()> {
        let file = std::fs::File::create(path)
            .with_context(|| format!("writing census {}", path.display()))?;
        let mut out = std::io::BufWriter::new(file);
        serde_json::to_writer(&mut out, self)?;
        std::io::Write::flush(&mut out)
            .with_context(|| format!("writing census {}", path.display()))
    }

    pub fn read(path: &Path) -> Result<CensusFile> {
        let file = std::fs::File::open(path)
            .with_context(|| format!("reading census {}", path.display()))?;
        let census: CensusFile = serde_json::from_reader(std::io::BufReader::new(file))
            .with_context(|| format!("parsing census {}", path.display()))?;
        if census.version != CENSUS_VERSION {
            bail!(
                "census {} is version {}, this cssdiff reads version {CENSUS_VERSION}: write it again",
                path.display(),
                census.version
            );
        }
        Ok(census)
    }
}

/// The census of the pages of `files`, in order, and the viewports they were taken at.
pub fn read_census(files: &[std::path::PathBuf]) -> Result<(Census, usize, Vec<String>)> {
    let mut census = Census::default();
    let mut viewports: Vec<String> = Vec::new();
    let mut pages: BTreeSet<String> = BTreeSet::new();
    for path in files {
        let file = CensusFile::read(path)?;
        for v in file.viewports {
            if !viewports.contains(&v) {
                viewports.push(v);
            }
        }
        for page in file.pages {
            if !pages.insert(page.page.clone()) {
                bail!(
                    "page {} is in more than one census; give each page once",
                    page.page
                );
            }
            census.merge(Census::from_page(page));
        }
    }
    Ok((census, pages.len(), viewports))
}

pub fn census_page(
    source: &Source,
    relative: &Path,
    viewports: &[Size],
    fonts: Option<&parley::FontContext>,
    device: crate::page::Device,
) -> Result<(PageCensus, Vec<String>)> {
    let mut page = Page::load_as(source, relative, fonts, device)?;
    let mut tokens = PageTokens::default();
    for &size in viewports {
        page.resolve_at(size);
        tokens.record(&page);
    }
    let mut warnings = page.warnings;
    if let Some(status) = page.status.filter(|s| !(200..300).contains(s)) {
        warnings.push(format!("HTTP status {status}"));
    }
    Ok((tokens.finish(&relative.display().to_string()), warnings))
}

/// `[r, g, b, alpha]` of an `rgb()` or `rgba()` computed value.
fn parse_rgb(color: &str) -> Option<[f32; 4]> {
    let inner = color
        .strip_prefix("rgba(")
        .or_else(|| color.strip_prefix("rgb("))?
        .strip_suffix(')')?;
    let parts: Vec<f32> = inner
        .split(',')
        .map(|p| p.trim().parse::<f32>().ok())
        .collect::<Option<_>>()?;
    match parts[..] {
        [r, g, b] => Some([r, g, b, 1.0]),
        [r, g, b, a] => Some([r, g, b, a]),
        _ => None,
    }
}

fn oklab([r, g, b, _]: [f32; 4]) -> [f32; 3] {
    let lin = |c: f32| {
        let c = c / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let (r, g, b) = (lin(r), lin(g), lin(b));
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

/// Colours closer than this in OKLab are hard to tell apart side by side.
const COLOR_NEAR: f32 = 0.02;
/// Lengths within 1px and 10% of each other.
const LENGTH_NEAR: f32 = 1.0;

fn px(v: &str) -> Option<f32> {
    v.strip_suffix("px")?.parse::<f32>().ok()
}

/// `Some(distance)` when two distinct values of a category are close enough
/// to be the same intent.
fn near(category: Category, a: &str, b: &str) -> Option<f32> {
    if category.is_color() {
        let (x, y) = (parse_rgb(a)?, parse_rgb(b)?);
        if (x[3] - y[3]).abs() > 0.05 {
            return None;
        }
        let (p, q) = (oklab(x), oklab(y));
        let d = ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2)).sqrt();
        return (d > 0.0 && d < COLOR_NEAR).then_some(d);
    }
    let (x, y) = (px(a)?, px(b)?);
    let d = (x - y).abs();
    let relative = d / x.abs().max(y.abs());
    (d > 0.0 && d <= LENGTH_NEAR && relative <= 0.1 && x.signum() == y.signum()).then_some(d)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    OffScale,
    NearDuplicate,
}

#[derive(Debug, Serialize)]
pub struct ValueCount {
    pub value: String,
    pub elements: usize,
    pub pages: usize,
    pub page: String,
    pub element: String,
}

#[derive(Debug, Serialize)]
pub struct CategoryReport {
    pub category: Category,
    pub values: Vec<ValueCount>,
}

#[derive(Debug, Serialize)]
pub struct Finding {
    pub kind: Kind,
    pub category: Category,
    pub value: String,
    pub elements: usize,
    pub page: String,
    pub element: String,
    /// The more common value a near-duplicate is close to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub near: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct BaselineEntry {
    pub kind: Kind,
    pub category: Category,
    pub value: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Baseline {
    #[serde(default)]
    pub version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<RunRecord>,
    pub findings: Vec<BaselineEntry>,
}

#[derive(Debug, Serialize)]
pub struct TokensReport {
    pub viewports: Vec<String>,
    pub pages: usize,
    pub categories: Vec<CategoryReport>,
    pub findings: Vec<Finding>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fixed: Vec<BaselineEntry>,
}

/// Allowed values per category, as the engine computes them.
pub type Scale = BTreeMap<Category, BTreeSet<String>>;

#[derive(Deserialize)]
struct ScaleFile(BTreeMap<Category, Vec<serde_json::Value>>);

pub fn read_scale(path: &Path) -> Result<BTreeMap<Category, Vec<String>>> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("reading scale {}", path.display()))?;
    let file: ScaleFile =
        serde_json::from_str(&text).with_context(|| format!("parsing scale {}", path.display()))?;
    Ok(file
        .0
        .into_iter()
        .map(|(c, values)| {
            let values = values
                .into_iter()
                .map(|v| match v {
                    serde_json::Value::String(s) => s,
                    other => other.to_string(),
                })
                .collect();
            (c, values)
        })
        .collect())
}

fn escape(v: &str) -> String {
    v.replace('&', "&amp;")
        .replace('\'', "&#39;")
        .replace('<', "&lt;")
}

fn uses_current_color(category: Category, v: &str) -> bool {
    category != Category::Color && v.to_ascii_lowercase().contains(CURRENT)
}

/// Computes each `(category, value)` through the engine, at the site's root
/// font size. `None` for a value the category's property rejects. A value
/// using `currentColor` comes back with `currentcolor` in place of the colour,
/// as it depends on the element using it.
fn resolve(values: &[(Category, String)], root_font_size: &str) -> Vec<Option<String>> {
    let mut html = format!(
        "<!doctype html><html style='font-size:{}'><body>",
        escape(root_font_size)
    );
    for category in Category::ALL {
        let (property, sentinel) = category.probe();
        write!(
            html,
            "<div style='border-top-style:solid;{property}:{sentinel}'></div>"
        )
        .unwrap();
    }
    for (category, v) in values {
        let (property, sentinel) = category.probe();
        let color = if uses_current_color(*category, v) {
            format!("color:{CURRENT_PROBE};")
        } else {
            String::new()
        };
        write!(
            html,
            "<div style='{color}border-top-style:solid;{property}:{sentinel};{property}:{}'></div>",
            escape(v)
        )
        .unwrap();
    }
    html.push_str("</body></html>");
    let mut doc = HtmlDocument::from_html(&html, DocumentConfig::default()).into_inner();
    doc.set_viewport(Viewport::new(1024, 768, 1.0, ColorScheme::Light));
    doc.resolve_frame(blitz_traits::time::Timestamp::ZERO);
    let Some(body) = doc.find_body_node() else {
        return vec![None; values.len()];
    };
    let divs: Vec<NodeId> = body
        .children
        .iter()
        .copied()
        .filter(|&c| doc.get_node(c).is_some_and(Node::is_element))
        .collect();
    let computed = |id: NodeId, category: Category| -> Option<String> {
        let styles = doc.get_node(id)?.primary_styles()?;
        let (property, _) = category.probe();
        let id = style::properties::PropertyId::parse_enabled_for_all_content(property)
            .ok()?
            .longhand_id()?;
        Some(value(&styles, id))
    };
    let sentinels: Vec<Option<String>> = Category::ALL
        .iter()
        .zip(&divs)
        .map(|(&c, &id)| computed(id, c))
        .collect();
    values
        .iter()
        .zip(divs.iter().skip(Category::ALL.len()))
        .map(|((category, raw), &id)| {
            let sentinel = &sentinels[Category::ALL.iter().position(|c| c == category)?];
            let v = computed(id, *category).filter(|v| Some(v) != sentinel.as_ref())?;
            if uses_current_color(*category, raw) {
                return v
                    .contains(CURRENT_PROBE)
                    .then(|| v.replace(CURRENT_PROBE, CURRENT));
            }
            Some(v)
        })
        .collect()
}

/// `--scale site`: the site's own `:root` variables, in every category they are valid for.
pub fn site_scale(census: &Census) -> Scale {
    let root = census.root_font_size.as_deref().unwrap_or("16px");
    let pairs: Vec<(Category, String)> = Category::ALL
        .into_iter()
        .filter(|c| c.in_site_scale())
        .flat_map(|c| census.root_tokens.iter().map(move |t| (c, t.clone())))
        .collect();
    let mut scale = Scale::new();
    for ((category, _), resolved) in pairs.iter().zip(resolve(&pairs, root)) {
        let entry = scale.entry(*category).or_default();
        if let Some(v) = resolved {
            entry.insert(v);
        }
    }
    scale
}

pub fn file_scale(census: &Census, file: &BTreeMap<Category, Vec<String>>) -> Result<Scale> {
    let root = census.root_font_size.as_deref().unwrap_or("16px");
    let pairs: Vec<(Category, String)> = file
        .iter()
        .flat_map(|(&c, values)| values.iter().map(move |v| (c, v.clone())))
        .collect();
    let mut scale: Scale = file.keys().map(|&c| (c, BTreeSet::new())).collect();
    for ((category, raw), resolved) in pairs.iter().zip(resolve(&pairs, root)) {
        match resolved {
            Some(v) => {
                scale.entry(*category).or_default().insert(v);
            }
            None => bail!("{raw:?} is not a valid {} value", category.name()),
        }
    }
    Ok(scale)
}

/// A computed colour in any colour space as 8-bit sRGB and alpha, the
/// precision `rgb()` serialises at.
fn srgb_bytes(color: &str) -> Option<[u8; 4]> {
    use style::color::{AbsoluteColor, ColorSpace as S};
    let (name, args) = color.strip_suffix(')')?.split_once('(')?;
    let (args, alpha) = match args.split_once('/') {
        Some((c, a)) => (c, Some(a.trim())),
        None => (args, None),
    };
    let legacy = matches!(name, "rgb" | "rgba");
    let mut words: Vec<&str> = args
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|w| !w.is_empty())
        .collect();
    let space = match name {
        "rgb" | "rgba" => S::Srgb,
        "lab" => S::Lab,
        "lch" => S::Lch,
        "oklab" => S::Oklab,
        "oklch" => S::Oklch,
        "color" => match words.remove(0) {
            "srgb" => S::Srgb,
            "srgb-linear" => S::SrgbLinear,
            "display-p3" => S::DisplayP3,
            "a98-rgb" => S::A98Rgb,
            "prophoto-rgb" => S::ProphotoRgb,
            "rec2020" => S::Rec2020,
            "xyz-d50" => S::XyzD50,
            "xyz" | "xyz-d65" => S::XyzD65,
            _ => return None,
        },
        _ => return None,
    };
    let percent = if matches!(space, S::Oklab | S::Oklch) {
        0.01
    } else {
        1.0
    };
    let number = |w: &str| -> Option<f32> {
        match w.strip_suffix('%') {
            _ if w == "none" => Some(0.0),
            Some(p) => p.parse::<f32>().ok().map(|p| p * percent),
            None => w.parse().ok(),
        }
    };
    let alpha = match (legacy, words.len(), alpha) {
        (true, 4, None) => words.pop().and_then(number)?,
        (_, 3, Some(a)) => number(a)?,
        (_, 3, None) => 1.0,
        _ => return None,
    };
    let mut c: Vec<f32> = words.into_iter().map(number).collect::<Option<_>>()?;
    if legacy {
        c.iter_mut().for_each(|v| *v /= 255.0);
    }
    let srgb = AbsoluteColor::new(space, c[0], c[1], c[2], alpha).to_color_space(S::Srgb);
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Some([
        byte(srgb.components.0),
        byte(srgb.components.1),
        byte(srgb.components.2),
        byte(srgb.alpha),
    ])
}

fn on_scale(category: Category, v: &str, allowed: &BTreeSet<String>) -> bool {
    let unsigned = v.strip_prefix('-').unwrap_or(v);
    allowed.contains(v)
        || allowed.contains(unsigned)
        || unsigned == "0px"
        || is_transparent(v)
        || (category.is_color()
            && srgb_bytes(v).is_some_and(|c| allowed.iter().any(|a| srgb_bytes(a) == Some(c))))
}

pub fn report(
    census: &Census,
    viewports: Vec<String>,
    pages: usize,
    categories: &[Category],
    scale: Option<&Scale>,
) -> TokensReport {
    let page_count = |u: &Usage| {
        u.elements
            .iter()
            .map(|(p, _)| p)
            .collect::<BTreeSet<_>>()
            .len()
    };
    let mut out = Vec::new();
    let mut findings = Vec::new();
    for &category in categories {
        let mut values: Vec<(&String, &Usage)> = census
            .values
            .iter()
            .filter(|((c, _), _)| *c == category)
            .map(|((_, v), u)| (v, u))
            .collect();
        values.sort_by(|a, b| {
            b.1.elements
                .len()
                .cmp(&a.1.elements.len())
                .then(a.0.cmp(b.0))
        });
        let example = |u: &Usage| u.example.clone().unwrap_or_default();
        for (i, (v, u)) in values.iter().enumerate() {
            let closest = values[..i]
                .iter()
                .filter(|(w, _)| near(category, v, w).is_some())
                .max_by_key(|(_, w)| w.elements.len());
            if let Some((w, _)) = closest {
                let (page, element) = example(u);
                findings.push(Finding {
                    kind: Kind::NearDuplicate,
                    category,
                    value: v.to_string(),
                    elements: u.elements.len(),
                    page,
                    element,
                    near: Some(w.to_string()),
                });
            }
            if let Some(allowed) = scale.and_then(|s| s.get(&category))
                && !on_scale(category, v, allowed)
            {
                let current: BTreeSet<&(String, String)> = u
                    .current
                    .iter()
                    .filter(|(form, _)| allowed.contains(*form))
                    .flat_map(|(_, elements)| elements)
                    .collect();
                let off = u.elements.len() - current.len();
                if off == 0 {
                    continue;
                }
                let (page, element) = example(u);
                findings.push(Finding {
                    kind: Kind::OffScale,
                    category,
                    value: v.to_string(),
                    elements: off,
                    page,
                    element,
                    near: None,
                });
            }
        }
        out.push(CategoryReport {
            category,
            values: values
                .into_iter()
                .map(|(v, u)| {
                    let (page, element) = example(u);
                    ValueCount {
                        value: v.clone(),
                        elements: u.elements.len(),
                        pages: page_count(u),
                        page,
                        element,
                    }
                })
                .collect(),
        });
    }
    findings.sort_by(|a, b| a.kind.cmp(&b.kind).then(a.category.cmp(&b.category)));
    TokensReport {
        viewports,
        pages,
        categories: out,
        findings,
        fixed: Vec::new(),
    }
}

impl Baseline {
    pub fn read(path: &Path) -> Result<Baseline> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("reading baseline {}", path.display()))?;
        serde_json::from_str(&text).with_context(|| format!("parsing baseline {}", path.display()))
    }

    pub fn of(report: &TokensReport, run: &RunRecord) -> Baseline {
        let mut findings: Vec<BaselineEntry> = report.findings.iter().map(entry).collect();
        findings.sort();
        findings.dedup();
        Baseline {
            version: crate::baseline::VERSION,
            run: Some(run.clone()),
            findings,
        }
    }

    pub fn dropped(&self, run: &RunRecord) -> Vec<String> {
        self.run
            .as_ref()
            .map(|was| run.dropped_from(was))
            .unwrap_or_default()
    }

    /// Writes the findings of `report` to `path`. Onto an existing baseline,
    /// a new finding or a run checking less than the one that wrote it is refused.
    pub fn update(path: &Path, report: &TokensReport, run: &RunRecord) -> Result<()> {
        let fresh = Baseline::of(report, run);
        if path.exists() {
            let old = Baseline::read(path)?;
            let dropped = old.dropped(run);
            if !dropped.is_empty() {
                bail!(
                    "refusing to rewrite baseline {}: this run checks less than the one that wrote it (drops {})",
                    path.display(),
                    dropped.join("; ")
                );
            }
            let known: BTreeSet<&BaselineEntry> = old.findings.iter().collect();
            let new: Vec<String> = fresh
                .findings
                .iter()
                .filter(|e| !known.contains(e))
                .map(|e| format!("\n  new: {} {} {:?}", e.category.name(), e.value, e.kind))
                .collect();
            if !new.is_empty() {
                bail!(
                    "refusing to grow baseline {}: {} new finding(s); fix them instead{}",
                    path.display(),
                    new.len(),
                    new.concat()
                );
            }
        }
        fresh.write(path)
    }

    pub fn write(&self, path: &Path) -> Result<()> {
        std::fs::write(path, serde_json::to_string_pretty(self)? + "\n")
            .with_context(|| format!("writing baseline {}", path.display()))
    }

    /// Drops known findings; returns the recorded ones no longer found.
    pub fn apply(&self, report: &mut TokensReport) {
        let known: BTreeSet<&BaselineEntry> = self.findings.iter().collect();
        let current: BTreeSet<BaselineEntry> = report.findings.iter().map(entry).collect();
        report.findings.retain(|f| !known.contains(&entry(f)));
        report.fixed = self
            .findings
            .iter()
            .filter(|e| !current.contains(e))
            .cloned()
            .collect();
    }
}

fn entry(f: &Finding) -> BaselineEntry {
    BaselineEntry {
        kind: f.kind,
        category: f.category,
        value: f.value.clone(),
    }
}

impl TokensReport {
    pub fn count(&self, kind: Kind) -> usize {
        self.findings.iter().filter(|f| f.kind == kind).count()
    }

    pub fn to_text(&self, top: usize) -> String {
        let mut out = String::new();
        for c in &self.categories {
            if c.values.is_empty() {
                continue;
            }
            writeln!(out, "{} ({} values)", c.category.name(), c.values.len()).unwrap();
            let shown = if top == 0 { c.values.len() } else { top };
            for v in c.values.iter().take(shown) {
                writeln!(
                    out,
                    "  {:<28} {:>6} elements {:>4} pages  e.g. {} {}",
                    v.value, v.elements, v.pages, v.page, v.element
                )
                .unwrap();
            }
            if c.values.len() > shown {
                writeln!(out, "  … {} more", c.values.len() - shown).unwrap();
            }
        }
        for f in &self.findings {
            let what = match (&f.kind, &f.near) {
                (Kind::NearDuplicate, Some(near)) => format!("near-duplicate of {near}"),
                _ => "off the scale".to_string(),
            };
            writeln!(
                out,
                "{:<9} {:<12} {} ({} elements): {what}  e.g. {} {}",
                match f.kind {
                    Kind::OffScale => "error",
                    Kind::NearDuplicate => "warning",
                },
                f.category.name(),
                f.value,
                f.elements,
                f.page,
                f.element
            )
            .unwrap();
        }
        for e in &self.fixed {
            writeln!(out, "fixed: {} {:?}", e.category.name(), e.value).unwrap();
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_compare_across_colour_spaces() {
        let white = Some([255, 255, 255, 255]);
        for v in [
            "rgb(255, 255, 255)",
            "color(srgb-linear 1 1 1)",
            "color(srgb 1 1 1)",
            "color(xyz-d65 0.9505 1 1.089)",
            "oklab(1 0 0)",
            "oklch(100% 0 none)",
            "lab(100 0 0)",
        ] {
            assert_eq!(srgb_bytes(v), white, "{v}");
        }
        assert_eq!(srgb_bytes("rgba(0, 0, 0, 0.5)"), Some([0, 0, 0, 128]));
        assert_eq!(
            srgb_bytes("color(srgb-linear 0 0 0 / 0.5)"),
            Some([0, 0, 0, 128])
        );
        assert_eq!(
            srgb_bytes("color(srgb-linear 0.2 0.2 0.2)"),
            Some([124, 124, 124, 255])
        );
        assert_eq!(srgb_bytes("color(unknown 1 1 1)"), None);
        assert_eq!(srgb_bytes("8px"), None);
    }

    #[test]
    fn a_colour_in_another_space_is_on_the_scale() {
        let allowed: BTreeSet<String> = ["rgb(255, 255, 255)".to_string()].into();
        assert!(on_scale(
            Category::Color,
            "color(srgb-linear 1 1 1)",
            &allowed
        ));
        assert!(on_scale(Category::BorderColor, "oklab(1 0 0)", &allowed));
        assert!(!on_scale(
            Category::Color,
            "color(srgb-linear 0.99 1 1)",
            &allowed
        ));
        assert!(!on_scale(
            Category::Color,
            "color(srgb-linear 0 0 0)",
            &allowed
        ));
    }
}
