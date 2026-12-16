use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write;
use std::path::Path;

use anyhow::Result;
use blitz_dom::NodeId;
use parley::FontContext;
use serde::{Deserialize, Serialize};
use style::properties::{LonghandId, PropertyDeclarationId};

pub use crate::baseline::{Baseline, BaselineEntry, Comparison};
use crate::checks;
use crate::config::Constraints;
use crate::geometry::{self, View};
use crate::lang;
use crate::lines::{self, Block, Break, Wrap, WrapStyle};
use crate::padding::{self, Padding};
use crate::page::{Device, Page, Size, Source, State};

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
pub enum Rule {
    /// A word split across two lines
    MidWord,
    /// A line wider than its box, or a box past the viewport's right edge
    Overflow,
    /// A link whose text spans two lines
    LinkSplit,
    /// A button, tab, label or summary whose text wraps
    ControlWrap,
    /// A line that starts with closing punctuation
    LineStartPunct,
    /// A last line holding a single short word
    Orphan,
    /// French text with a breakable space before : ; ! ? » or after «, where a
    /// line can break (needs a non-breaking space)
    FrSpace,
    /// Text, controls, pictures or panels drawn over one another in the flow
    Overlap,
    /// Text cut off by an `overflow: hidden | clip` box, without an ellipsis
    Clipped,
    /// A link, button or input smaller than --tap-size, with no room around it
    /// (WCAG 2.5.8; links inside a sentence are exempt)
    TapTarget,
    /// Controls side by side with different heights or text baselines
    RowMismatch,
    /// Text or panels stacked in a column whose edges are a few pixels apart
    NearAlign,
    /// Repeated siblings with one spacing different from the others
    UnevenGap,
    /// A control whose left and right, or top and bottom, padding differ
    AsymPadding,
    /// A heading or label closer to the content above than to the content it introduces
    GroupSpacing,
    /// Paragraphs longer than --max-line-chars characters per line
    LineLength,
    /// Text below 4.5:1 contrast with its background, 3:1 when large
    Contrast,
    /// Fixed and sticky bars covering more than --sticky-max percent of the viewport height
    StickySpace,
    /// A text field under 16px, which iOS Safari zooms into on focus (--device mobile)
    InputZoom,
    /// A viewport meta tag that disables zooming
    ZoomBlocked,
    /// Content shown by :hover that neither :focus nor :focus-within shows
    HoverOnly,
    /// A focusable element whose look does not change on focus
    FocusVisible,
    /// A fixed or sticky bar that can cover a focused control entirely
    FocusObscured,
    /// More rows made only of controls in a group than --config allows
    ActionRows,
    /// Controls with the same accessible name and target repeated in one group (--config)
    RepeatedAction,
    /// Padding, border and margin stacked from a scope to its content outside the --config range
    Inset,
    /// Text declared single-line in --config that wraps, spills, is clipped or truncated, or
    /// overlaps an icon
    SingleLine,
    /// The same text shown twice by elements --config declares unique, like a page title
    UniqueText,
    /// An element styled by an @container rule that could not be evaluated or did not settle
    ContainerQuery,
    /// A link, button, field or image with no accessible name
    NoName,
    /// An image without an alt attribute
    ImgAlt,
    /// An aria-label that does not contain the visible label
    LabelInName,
    /// aria-labelledby, aria-describedby, for… pointing at a missing or shared id
    AriaRef,
    /// An unknown role, a role missing its required state or its required parent
    AriaRole,
    /// Focusable content inside aria-hidden="true"
    AriaHiddenFocus,
    /// A link or button holding another interactive element
    NestedInteractive,
    /// Heading levels that skip (h1 then h3)
    HeadingOrder,
    /// A page without <html lang>
    PageLang,
    /// A page without <title>
    PageTitle,
    /// No main landmark, or several
    Landmarks,
    /// A positive tabindex
    Tabindex,
    /// CSS showing content in another order than the DOM
    ReadingOrder,
}

impl Rule {
    pub const ALL: [Rule; 42] = [
        Rule::MidWord,
        Rule::Overflow,
        Rule::LinkSplit,
        Rule::ControlWrap,
        Rule::LineStartPunct,
        Rule::Orphan,
        Rule::FrSpace,
        Rule::Overlap,
        Rule::Clipped,
        Rule::TapTarget,
        Rule::RowMismatch,
        Rule::NearAlign,
        Rule::UnevenGap,
        Rule::AsymPadding,
        Rule::GroupSpacing,
        Rule::LineLength,
        Rule::Contrast,
        Rule::StickySpace,
        Rule::InputZoom,
        Rule::ZoomBlocked,
        Rule::HoverOnly,
        Rule::FocusVisible,
        Rule::FocusObscured,
        Rule::ActionRows,
        Rule::RepeatedAction,
        Rule::Inset,
        Rule::SingleLine,
        Rule::UniqueText,
        Rule::ContainerQuery,
        Rule::NoName,
        Rule::ImgAlt,
        Rule::LabelInName,
        Rule::AriaRef,
        Rule::AriaRole,
        Rule::AriaHiddenFocus,
        Rule::NestedInteractive,
        Rule::HeadingOrder,
        Rule::PageLang,
        Rule::PageTitle,
        Rule::Landmarks,
        Rule::Tabindex,
        Rule::ReadingOrder,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Rule::MidWord => "mid-word",
            Rule::Overflow => "overflow",
            Rule::LinkSplit => "link-split",
            Rule::ControlWrap => "control-wrap",
            Rule::LineStartPunct => "line-start-punct",
            Rule::Orphan => "orphan",
            Rule::FrSpace => "fr-space",
            Rule::Overlap => "overlap",
            Rule::Clipped => "clipped",
            Rule::TapTarget => "tap-target",
            Rule::RowMismatch => "row-mismatch",
            Rule::NearAlign => "near-align",
            Rule::UnevenGap => "uneven-gap",
            Rule::AsymPadding => "asym-padding",
            Rule::GroupSpacing => "group-spacing",
            Rule::LineLength => "line-length",
            Rule::Contrast => "contrast",
            Rule::StickySpace => "sticky-space",
            Rule::InputZoom => "input-zoom",
            Rule::ZoomBlocked => "zoom-blocked",
            Rule::HoverOnly => "hover-only",
            Rule::FocusVisible => "focus-visible",
            Rule::FocusObscured => "focus-obscured",
            Rule::ActionRows => "action-rows",
            Rule::RepeatedAction => "repeated-action",
            Rule::Inset => "inset",
            Rule::SingleLine => "single-line",
            Rule::UniqueText => "unique-text",
            Rule::NoName => "no-name",
            Rule::ImgAlt => "img-alt",
            Rule::LabelInName => "label-in-name",
            Rule::AriaRef => "aria-ref",
            Rule::AriaRole => "aria-role",
            Rule::AriaHiddenFocus => "aria-hidden-focus",
            Rule::NestedInteractive => "nested-interactive",
            Rule::HeadingOrder => "heading-order",
            Rule::PageLang => "page-lang",
            Rule::PageTitle => "page-title",
            Rule::Landmarks => "landmarks",
            Rule::Tabindex => "tabindex",
            Rule::ReadingOrder => "reading-order",
            Rule::ContainerQuery => "container-query",
        }
    }

    /// The document the rule implements; `None` for typographic and layout
    /// heuristics, which no standard defines.
    pub fn source(self) -> Option<&'static str> {
        Some(match self {
            Rule::MidWord => "https://www.w3.org/TR/css-text-3/#overflow-wrap-property",
            Rule::Overflow | Rule::Clipped => {
                "https://www.w3.org/WAI/WCAG22/Understanding/reflow.html"
            }
            Rule::LineStartPunct => "https://www.w3.org/TR/jlreq/#prohibition_rules_for_line_start",
            Rule::TapTarget => {
                "https://www.w3.org/WAI/WCAG22/Understanding/target-size-minimum.html"
            }
            Rule::LineLength => {
                "https://www.w3.org/WAI/WCAG22/Understanding/visual-presentation.html"
            }
            Rule::Contrast => "https://www.w3.org/WAI/WCAG22/Understanding/contrast-minimum.html",
            Rule::InputZoom => INPUT_ZOOM_SOURCE,
            Rule::ZoomBlocked => "https://www.w3.org/WAI/standards-guidelines/act/rules/b4f0c3/",
            Rule::HoverOnly => "https://www.w3.org/WAI/WCAG22/Understanding/keyboard.html",
            Rule::FocusVisible => "https://www.w3.org/WAI/WCAG22/Techniques/failures/F78",
            Rule::FocusObscured => "https://www.w3.org/WAI/WCAG22/Techniques/failures/F110",
            Rule::NoName => "https://www.w3.org/WAI/WCAG22/Understanding/name-role-value.html",
            Rule::ImgAlt => "https://www.w3.org/WAI/WCAG22/Understanding/non-text-content.html",
            Rule::LabelInName => "https://www.w3.org/WAI/WCAG22/Techniques/failures/F96",
            Rule::AriaRef => "https://www.w3.org/TR/wai-aria-1.2/#valuetype_idref_list",
            Rule::AriaRole => "https://www.w3.org/TR/wai-aria-1.2/#requiredState",
            Rule::AriaHiddenFocus => "https://www.w3.org/TR/html-aria/#docconformance",
            Rule::NestedInteractive => {
                "https://html.spec.whatwg.org/multipage/text-level-semantics.html#the-a-element"
            }
            Rule::HeadingOrder => "https://www.w3.org/WAI/WCAG22/Techniques/general/G141",
            Rule::PageLang => "https://www.w3.org/WAI/WCAG22/Techniques/html/H57",
            Rule::PageTitle => "https://www.w3.org/WAI/WCAG22/Techniques/html/H25",
            Rule::Landmarks => "https://www.w3.org/WAI/WCAG22/Techniques/aria/ARIA11",
            Rule::Tabindex => "https://www.w3.org/WAI/WCAG22/Techniques/failures/F44",
            Rule::ReadingOrder => "https://www.w3.org/WAI/WCAG22/Techniques/css/C27",
            Rule::ContainerQuery => "https://www.w3.org/TR/css-conditional-5/#container-queries",
            Rule::LinkSplit
            | Rule::ControlWrap
            | Rule::Orphan
            | Rule::FrSpace
            | Rule::Overlap
            | Rule::RowMismatch
            | Rule::NearAlign
            | Rule::UnevenGap
            | Rule::AsymPadding
            | Rule::GroupSpacing
            | Rule::StickySpace
            | Rule::ActionRows
            | Rule::RepeatedAction
            | Rule::Inset
            | Rule::SingleLine
            | Rule::UniqueText => return None,
        })
    }

    /// Checked by `cssdiff a11y` rather than `cssdiff layout`.
    pub fn is_a11y(self) -> bool {
        matches!(
            self,
            Rule::NoName
                | Rule::ImgAlt
                | Rule::LabelInName
                | Rule::AriaRef
                | Rule::AriaRole
                | Rule::AriaHiddenFocus
                | Rule::NestedInteractive
                | Rule::HeadingOrder
                | Rule::PageLang
                | Rule::PageTitle
                | Rule::Landmarks
                | Rule::Tabindex
                | Rule::ReadingOrder
        )
    }

    pub fn help(self) -> String {
        use clap::ValueEnum;
        self.to_possible_value()
            .and_then(|v| v.get_help().map(|h| h.to_string()))
            .unwrap_or_default()
    }

    /// Only checked when `--config` declares it.
    pub fn from_config(self) -> bool {
        matches!(
            self,
            Rule::ActionRows
                | Rule::RepeatedAction
                | Rule::Inset
                | Rule::SingleLine
                | Rule::UniqueText
        )
    }

    pub(crate) fn loses_content(self) -> bool {
        matches!(
            self,
            Rule::Overflow | Rule::Overlap | Rule::Clipped | Rule::SingleLine
        )
    }

    pub(crate) fn is_geometric(self) -> bool {
        !matches!(
            self,
            Rule::MidWord
                | Rule::Overflow
                | Rule::LinkSplit
                | Rule::ControlWrap
                | Rule::LineStartPunct
                | Rule::Orphan
                | Rule::FrSpace
                | Rule::ContainerQuery
        )
    }

    pub fn severity(self) -> Severity {
        match self {
            Rule::LinkSplit
            | Rule::Orphan
            | Rule::NearAlign
            | Rule::UnevenGap
            | Rule::AsymPadding
            | Rule::GroupSpacing
            | Rule::LineLength
            | Rule::StickySpace
            | Rule::InputZoom
            | Rule::HoverOnly
            | Rule::FocusObscured
            | Rule::HeadingOrder
            | Rule::Landmarks
            | Rule::Tabindex => Severity::Warning,
            Rule::ReadingOrder | Rule::ContainerQuery => Severity::Unverified,
            _ => Severity::Error,
        }
    }

    /// Agreement with Chrome, from docs/benchmark.md.
    pub fn agreement(self) -> Option<Agreement> {
        let (agreed, of, measure) = match self {
            Rule::MidWord
            | Rule::LinkSplit
            | Rule::ControlWrap
            | Rule::LineStartPunct
            | Rule::Orphan
            | Rule::FrSpace => (8424, 8460, "text blocks' line breaks"),
            Rule::Contrast => (246201, 246224, "text elements' contrast verdicts"),
            Rule::RowMismatch => (216, 216, "findings, re-measured in Chrome's boxes"),
            Rule::NearAlign => (275, 279, "findings, re-measured in Chrome's boxes"),
            Rule::NoName | Rule::ImgAlt => (31, 31, "unnamed elements, and finds no other"),
            _ => return None,
        };
        Some(Agreement {
            agreed,
            of,
            measure,
        })
    }
}

pub struct Agreement {
    pub agreed: u32,
    pub of: u32,
    pub measure: &'static str,
}

impl Agreement {
    pub fn percent(&self) -> String {
        let tenths = u64::from(self.agreed) * 1000 / u64::from(self.of);
        format!("{}.{}%", tenths / 10, tenths % 10)
    }
}

/// No Apple or MDN document states it; WebKit zooms to `16 / font-size`.
const INPUT_ZOOM_SOURCE: &str = "https://github.com/WebKit/WebKit/blob/dd7a9ead4080ace80af12e293b87616b6b3eae36/Source/WebKit/UIProcess/API/ios/WKWebViewIOS.mm#L1899-L1900";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
    /// Within `tolerance` of not happening: font rounding in another engine
    /// can decide either way.
    Uncertain,
    /// Detected, but cssdiff cannot measure whether it is a problem: check it by hand.
    Unverified,
}

impl Severity {
    pub fn name(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Uncertain => "uncertain",
            Severity::Unverified => "unverified",
        }
    }
}

pub struct Options {
    pub rules: Vec<Rule>,
    pub tolerance: f32,
    pub orphan_chars: usize,
    pub tap_size: f32,
    pub align_tolerance: f32,
    pub max_line_chars: usize,
    pub sticky_max: f32,
    pub device: Device,
    pub themes: Vec<Theme>,
    pub states: Vec<State>,
    pub stress: Vec<Stress>,
    pub constraints: Constraints,
    /// Also take the tokens census of the page at each viewport.
    pub census: bool,
}

impl Options {
    pub fn new(rules: Vec<Rule>) -> Options {
        Options {
            rules,
            tolerance: 2.0,
            orphan_chars: 10,
            tap_size: 24.0,
            align_tolerance: 4.0,
            max_line_chars: 80,
            sticky_max: 25.0,
            device: Device::Desktop,
            themes: Vec::new(),
            states: Vec::new(),
            stress: Vec::new(),
            constraints: Constraints::default(),
            census: false,
        }
    }

    pub(crate) fn on(&self, rule: Rule) -> bool {
        self.rules.contains(&rule)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Theme {
    Dark,
    /// An attribute set on `<html>`, for themes switched by a script.
    Attr {
        name: String,
        attr: String,
        value: String,
    },
}

impl Theme {
    pub fn name(&self) -> &str {
        match self {
            Theme::Dark => "dark",
            Theme::Attr { name, .. } => name,
        }
    }
}

impl std::str::FromStr for Theme {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s == "dark" {
            return Ok(Theme::Dark);
        }
        let parse = || {
            let (name, rest) = s.split_once(':')?;
            let (attr, value) = rest.split_once('=')?;
            let valid = |v: &str| {
                !v.is_empty()
                    && v.chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            };
            (valid(name) && valid(attr)).then(|| Theme::Attr {
                name: name.to_string(),
                attr: attr.to_ascii_lowercase(),
                value: value.to_string(),
            })
        };
        parse().ok_or_else(|| {
            format!("a theme is `dark` or NAME:ATTRIBUTE=VALUE (`dark:data-theme=dark`), got {s:?}")
        })
    }
}

/// A change that users or content make to a page, under which it must not lose content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, clap::ValueEnum)]
pub enum Stress {
    /// WCAG 1.4.12 spacing: line height 1.5, letter spacing 0.12em, word
    /// spacing 0.16em, 2em after paragraphs
    TextSpacing,
    /// Every font size doubled, pixel sizes included (WCAG 1.4.4)
    #[value(name = "text-200")]
    Text200,
    /// Short texts (titles, labels, buttons, cells) lengthened to 100 characters
    Long,
    /// Pseudo-localised: accented, bracketed and expanded as translations grow
    Pseudo,
    /// Japanese text with no spaces (needs a CJK font)
    Cjk,
    /// Every number grown to ten digits
    Numbers,
    /// Pictures without their source, as when artwork is missing
    NoMedia,
    /// Repeated content (lists, rows of cards, toolbars) emptied
    None,
    /// Repeated content cut to one item
    One,
    /// Repeated content grown to 20 items
    Many,
}

impl Stress {
    pub const ALL: [Stress; 10] = [
        Stress::TextSpacing,
        Stress::Text200,
        Stress::Long,
        Stress::Pseudo,
        Stress::Cjk,
        Stress::Numbers,
        Stress::NoMedia,
        Stress::None,
        Stress::One,
        Stress::Many,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Stress::TextSpacing => "text-spacing",
            Stress::Text200 => "text-200",
            Stress::Long => "long",
            Stress::Pseudo => "pseudo",
            Stress::Cjk => "cjk",
            Stress::Numbers => "numbers",
            Stress::NoMedia => "no-media",
            Stress::None => "none",
            Stress::One => "one",
            Stress::Many => "many",
        }
    }

    pub fn source(self) -> &'static str {
        match self {
            Stress::TextSpacing => "https://www.w3.org/WAI/WCAG22/Understanding/text-spacing.html",
            Stress::Text200 => "https://www.w3.org/WAI/WCAG22/Understanding/resize-text.html",
            Stress::Pseudo => "https://www.w3.org/International/articles/article-text-size.en",
            Stress::Cjk => "https://www.w3.org/TR/jlreq/",
            Stress::Long
            | Stress::Numbers
            | Stress::NoMedia
            | Stress::None
            | Stress::One
            | Stress::Many => "https://www.w3.org/WAI/WCAG22/Understanding/reflow.html",
        }
    }

    /// Changes the document itself, so it runs on its own copy of the page.
    fn rewrites_content(self) -> bool {
        !matches!(self, Stress::TextSpacing | Stress::Text200)
    }

    fn apply(self, page: &mut Page) {
        use crate::content;
        match self {
            Stress::Long => content::rewrite_text(page, content::long),
            Stress::Pseudo => content::rewrite_text(page, content::pseudo),
            Stress::Cjk => content::rewrite_text(page, content::cjk),
            Stress::Numbers => content::rewrite_text(page, content::numbers),
            Stress::NoMedia => content::remove_media(page),
            Stress::None => content::set_count(page, content::Count::None),
            Stress::One => content::set_count(page, content::Count::One),
            Stress::Many => content::set_count(page, content::Count::Many),
            Stress::TextSpacing | Stress::Text200 => {}
        }
    }
}

#[derive(Clone)]
pub(crate) struct Hit {
    pub rule: Rule,
    pub severity: Severity,
    pub key: String,
    pub label: String,
    pub subject: String,
    pub margin: Option<f32>,
    pub detail: Detail,
}

#[derive(Clone, Default)]
pub(crate) struct Detail {
    pub role: Option<String>,
    pub selector: Option<String>,
    pub measured: Option<f32>,
    pub allowed: Option<f32>,
    pub reason: Option<&'static str>,
    /// How bad it is, in the rule's own unit; `-margin` when unset.
    pub excess: Option<f32>,
    /// Replaces the subject in baseline keys when the subject holds a measure.
    pub fingerprint: Option<String>,
}

impl Hit {
    fn excess(&self) -> Option<f32> {
        self.detail.excess.or(self.margin.map(|m| -m))
    }
}

#[derive(Debug, Serialize)]
pub struct Finding {
    pub rule: Rule,
    pub severity: Severity,
    pub element: String,
    pub path: String,
    pub subject: String,
    /// The theme, forced state or stress the page was under.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
    pub widths: Vec<[u32; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<&'static str>,
    /// Pixels by which it happened at the first width: how far the text
    /// overflowed, or how far the pushed word was from fitting.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub margin: Option<f32>,
    /// The `name` of the `--config` constraint.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selector: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measured: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allowed: Option<f32>,
    /// Why an `unverified` contrast could not be measured.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<&'static str>,
    /// The element as a selector from its nearest id or test id, hash
    /// classes removed: what a baseline knows it by.
    pub anchor: String,
    /// The subject without its measure, hash classes removed.
    pub fingerprint: String,
    /// [`Finding::fingerprint`] quoting elements by label, as baselines
    /// before anchors recorded it.
    #[serde(skip)]
    pub labelled: String,
    /// The worst [`Hit::excess`] over every width.
    #[serde(skip)]
    pub excess: Option<f32>,
}

/// How much of a page's text `contrast` measured, under one theme at one viewport class.
#[derive(Debug, Serialize)]
pub struct Coverage {
    pub theme: Option<String>,
    pub viewport_class: &'static str,
    pub checked: usize,
    /// Measured (passed or failed), or listed in `contrast-exceptions`.
    pub verified: usize,
    pub passed: usize,
    pub failed: usize,
    pub unverified: usize,
    /// Hidden, disabled or transparent text, not counted in `checked`.
    pub skipped: usize,
    pub reasons: BTreeMap<&'static str, usize>,
    pub exceptions: Vec<Exception>,
}

#[derive(Debug, Serialize)]
pub struct Exception {
    pub path: String,
    pub reason: String,
}

impl Coverage {
    pub fn percent(&self) -> f32 {
        if self.checked == 0 {
            100.0
        } else {
            self.verified as f32 * 100.0 / self.checked as f32
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Skipped {
    pub element: String,
    pub path: String,
    pub reason: String,
}

/// A block laid out with greedy line breaking, checked by every rule but
/// those that depend on where its lines break.
#[derive(Debug, Serialize)]
pub struct Partial {
    pub element: String,
    pub path: String,
    pub reason: String,
    pub unchecked: Vec<Rule>,
}

#[derive(Debug, Serialize)]
pub struct PageLayout {
    pub page: String,
    pub findings: Vec<Finding>,
    pub skipped: Vec<Skipped>,
    pub partial: Vec<Partial>,
    pub warnings: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub coverage: Vec<Coverage>,
    #[serde(skip)]
    pub layouts: usize,
    #[serde(skip)]
    pub census: Option<crate::tokens::PageCensus>,
}

#[derive(Debug, Serialize)]
pub struct LayoutReport {
    pub viewports: Vec<String>,
    pub pages: Vec<PageLayout>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fixed: Vec<BaselineEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub baseline: Option<Comparison>,
}

pub fn check_page(
    source: &Source,
    relative: &Path,
    viewports: &[Size],
    fonts: Option<&FontContext>,
    options: &Options,
) -> Result<PageLayout> {
    let mut page = Page::load_as(source, relative, fonts, options.device)?;
    let name = relative.display().to_string();
    let mut warnings = Vec::new();
    if let Some(status) = page.status.filter(|s| !(200..300).contains(s)) {
        warnings.push(format!("HTTP status {status}"));
    }
    let css: String = page
        .css_sources()
        .iter()
        .map(|(css, _)| strip_comments(css).to_ascii_lowercase())
        .collect::<Vec<_>>()
        .join("\n");
    let themes: Vec<&Theme> = options
        .themes
        .iter()
        .filter(|t| {
            let reacts = match t {
                Theme::Dark => {
                    css.contains("prefers-color-scheme")
                        || css.contains("light-dark(")
                        || css.contains("color-scheme")
                }
                Theme::Attr { attr, value, .. } if attr == "class" => value
                    .split_whitespace()
                    .all(|c| css.contains(&format!(".{}", c.to_ascii_lowercase()))),
                Theme::Attr { attr, .. } => css.contains(attr.as_str()),
            };
            if !reacts {
                warnings.push(format!(
                    "theme {} skipped: no stylesheet reacts to it",
                    t.name()
                ));
            }
            reacts
        })
        .collect();
    let contrast = options.on(Rule::Contrast);
    let hover_only = options.on(Rule::HoverOnly) && css.contains(":hover");
    let hover_contrast =
        css.contains(":hover") && contrast && options.states.contains(&State::Hover);
    let hover = hover_only || hover_contrast;
    let focus_contrast =
        css.contains(":focus") && contrast && options.states.contains(&State::Focus);
    let active = css.contains(":active") && contrast && options.states.contains(&State::Active);

    let mut unemulated: Option<HashMap<NodeId, Declared>> = None;
    let mut skipped: BTreeMap<String, Skipped> = BTreeMap::new();
    let mut partial: BTreeMap<String, Partial> = BTreeMap::new();
    let mut fontless: BTreeSet<String> = BTreeSet::new();
    let mut hits: Vec<(usize, Option<String>, Hit)> = Vec::new();
    let page_hits = if options.on(Rule::ZoomBlocked) {
        checks::zoom_blocked(&page)
    } else {
        Vec::new()
    };
    let mut layouts = 0;
    let mut labels: HashMap<String, String> = HashMap::new();
    let mut tally = Tally::default();
    let mut padding: Option<Vec<(String, String)>> = None;
    let mut losses: Vec<BTreeSet<(Rule, String, String)>> = Vec::new();
    let mut census = options.census.then(crate::tokens::PageTokens::default);
    for (index, &size) in viewports.iter().enumerate() {
        page.resolve_at(size);
        layouts += 1;
        if let Some(census) = census.as_mut() {
            census.record(&page);
        }
        if options.on(Rule::ContainerQuery) {
            hits.extend(container_hits(&page).into_iter().map(|h| (index, None, h)));
        }
        let unemulated = unemulated.get_or_insert_with(|| unemulated_nodes(&page));
        let mut blocks = lines::blocks(&page);
        let unchecked_blocks = mark_blocks(&page, &mut blocks, unemulated);
        let all: Vec<&Block> = blocks.iter().collect();
        let mut model = geometry::Model::new(&page, size, &all);
        let mut checked: HashSet<String> = HashSet::new();
        let mut painted: HashSet<String> = HashSet::new();
        let mut unseen: HashSet<String> = HashSet::new();
        let mut base: Vec<Hit> = Vec::new();
        for block in &blocks {
            if block.has_no_font() {
                fontless.insert(font_family(&page, block.node));
                if !unchecked_blocks.contains_key(&block.key) {
                    painted.insert(block.key.clone());
                }
                continue;
            }
            let Some(view) = model.view(block) else {
                unseen.insert(block.key.clone());
                continue;
            };
            if let Some(reason) = unchecked_blocks.get(&block.key) {
                skipped.entry(block.key.clone()).or_insert(Skipped {
                    element: block.label.clone(),
                    path: block.key.clone(),
                    reason: reason.to_string(),
                });
                continue;
            }
            if let Some(wrap) = &block.wrap {
                let entry = partial.entry(block.key.clone()).or_insert(Partial {
                    element: block.label.clone(),
                    path: block.key.clone(),
                    reason: wrap.reason(),
                    unchecked: Vec::new(),
                });
                for rule in unchecked(wrap) {
                    if !entry.unchecked.contains(&rule) {
                        entry.unchecked.push(rule);
                    }
                }
            }
            base.extend(block_hits(&page, block, &view, options));
            checked.insert(block.key.clone());
        }
        let fontless_text = !painted.is_empty();
        painted.extend(checked.iter().cloned());
        let text: Vec<&Block> = blocks.iter().filter(|b| painted.contains(&b.key)).collect();
        let text_and_unseen: Vec<&Block> = blocks
            .iter()
            .filter(|b| painted.contains(&b.key) || unseen.contains(&b.key))
            .collect();
        let colour_model =
            fontless_text.then(|| geometry::Model::new(&page, size, &text_and_unseen));
        model.keep_blocks(|b| checked.contains(&b.key));
        base.extend(geometry::hits(&page, &model, options));
        if options.on(Rule::Overflow) {
            base.extend(viewport_overflow(&page, size));
        }
        let mut contrast_base: BTreeSet<(String, String)> = BTreeSet::new();
        if contrast {
            let (found, outcomes) = checks::contrast_checked(
                &page,
                colour_model.as_ref().unwrap_or(&model),
                &text_and_unseen,
                false,
            );
            tally.record(None, size, outcomes);
            for h in found {
                contrast_base.insert((h.key.clone(), h.subject.clone()));
                base.push(h);
            }
        }
        if options.on(Rule::StickySpace) || options.on(Rule::FocusObscured) {
            let bars = checks::bars(&page, &model, size);
            if options.on(Rule::StickySpace) {
                base.extend(checks::sticky_space(&bars, &model, size, options));
            }
            if options.on(Rule::FocusObscured) {
                let padding = padding_at(
                    &page,
                    padding.get_or_insert_with(|| scroll_padding(&page)),
                    size,
                );
                base.extend(checks::focus_obscured(&page, &model, &bars, size, padding));
            }
        }
        if options.on(Rule::InputZoom) && options.device == Device::Mobile {
            base.extend(checks::input_zoom(&page, &model));
        }
        base.extend(page_hits.iter().map(Hit::clone));
        let seen = checks::seen(&model);
        let sizes = if options.stress.contains(&Stress::Text200) {
            checks::font_sizes(&page)
        } else {
            Vec::new()
        };
        let states = contrast && !options.states.is_empty();
        let text = if states {
            checks::text_elements(&page, colour_model.as_ref().unwrap_or(&model), &text)
        } else {
            Vec::new()
        };
        let targets = if options.on(Rule::FocusVisible) || focus_contrast {
            checks::focusables(&page, &model)
        } else {
            Vec::new()
        };
        drop(model);
        drop(colour_model);
        let loss: BTreeSet<(Rule, String, String)> = base
            .iter()
            .filter(|h| h.rule.loses_content())
            .map(|h| (h.rule, h.key.clone(), h.subject.clone()))
            .collect();
        let mut focus_base: BTreeSet<(Rule, String, String)> = base
            .iter()
            .filter(|h| h.rule == Rule::FocusObscured)
            .map(|h| (h.rule, h.key.clone(), h.subject.clone()))
            .collect();
        hits.extend(base.into_iter().map(|h| (index, None, h)));
        labels.extend(page.names().values().cloned());
        losses.push(loss.clone());

        let pass = |page: &Page,
                    check: bool,
                    dark: bool,
                    seen: &BTreeSet<(String, String)>,
                    name: &str,
                    hits: &mut Vec<(usize, Option<String>, Hit)>| {
            let blocks = lines::blocks(page);
            let all: Vec<&Block> = blocks.iter().filter(|b| painted.contains(&b.key)).collect();
            let model = geometry::Model::new(page, size, &all);
            if check {
                for h in checks::contrast(page, &model, &all, dark) {
                    if !seen.contains(&(h.key.clone(), h.subject.clone())) {
                        hits.push((index, Some(name.to_string()), h));
                    }
                }
            }
            model
                .elements
                .iter()
                .filter(|e| e.visible)
                .map(|e| e.key.clone())
                .collect::<HashSet<String>>()
        };
        let states_under = |page: &mut Page,
                            theme: Option<&Theme>,
                            seen: &BTreeSet<(String, String)>,
                            layouts: &mut usize,
                            hits: &mut Vec<(usize, Option<String>, Hit)>|
         -> Vec<Hit> {
            let prefix = theme.map_or(String::new(), |t| format!("{} ", t.name()));
            let dark = matches!(theme, Some(Theme::Dark));
            let visible = options.on(Rule::FocusVisible);
            let focused = if visible || focus_contrast {
                checks::focus_each(
                    page,
                    &targets,
                    &text,
                    visible,
                    focus_contrast.then_some(dark),
                )
            } else {
                checks::Focused::default()
            };
            for h in focused.contrast {
                if !seen.contains(&(h.key.clone(), h.subject.clone())) {
                    hits.push((index, Some(format!("{prefix}:focus")), h));
                }
            }
            for state in [State::Hover, State::Active] {
                let wanted = match state {
                    State::Hover => hover_contrast,
                    _ => active,
                };
                if theme.is_none() || !wanted {
                    continue;
                }
                page.set_flags(state.flags(), true);
                page.restyle_damaged();
                *layouts += 1;
                pass(
                    page,
                    true,
                    dark,
                    seen,
                    &format!("{prefix}{}", state.name()),
                    hits,
                );
                page.set_flags(state.flags(), false);
            }
            focused.visible
        };
        let mut hover_only: Vec<Hit> = Vec::new();
        if hover {
            page.set_flags(State::Hover.flags(), true);
            page.restyle_damaged();
            layouts += 1;
            let shown = pass(
                &page,
                hover_contrast,
                false,
                &contrast_base,
                ":hover",
                &mut hits,
            );
            if options.on(Rule::HoverOnly) {
                hover_only = checks::hover_only(&page, &shown, &seen);
            }
            page.set_flags(State::Hover.flags(), false);
        }
        if !targets.is_empty() {
            for h in states_under(&mut page, None, &contrast_base, &mut layouts, &mut hits) {
                focus_base.insert((h.rule, h.key.clone(), h.subject.clone()));
                hits.push((index, None, h));
            }
        }
        if !hover_only.is_empty() {
            page.set_flags(State::Focus.flags(), true);
            page.restyle_damaged();
            layouts += 1;
            let focused = pass(&page, false, false, &contrast_base, ":focus", &mut hits);
            for h in hover_only.drain(..) {
                if !focused.contains(&h.key) {
                    hits.push((index, None, h));
                }
            }
            page.set_flags(State::Focus.flags(), false);
        }
        if active {
            page.set_flags(State::Active.flags(), true);
            page.restyle_damaged();
            layouts += 1;
            pass(&page, true, false, &contrast_base, ":active", &mut hits);
            page.set_flags(State::Active.flags(), false);
        }
        for theme in &themes {
            let previous = apply_theme(&mut page, theme);
            page.restyle();
            layouts += 1;
            let obscured = options.on(Rule::FocusObscured);
            let mut seen = contrast_base.clone();
            let mut focus_hits: Vec<Hit> = Vec::new();
            if contrast || obscured {
                let blocks = lines::blocks(&page);
                let all: Vec<&Block> = blocks.iter().filter(|b| painted.contains(&b.key)).collect();
                let model = geometry::Model::new(&page, size, &all);
                if contrast {
                    let dark = matches!(theme, Theme::Dark);
                    let with_unseen: Vec<&Block> = blocks
                        .iter()
                        .filter(|b| painted.contains(&b.key) || unseen.contains(&b.key))
                        .collect();
                    let (found, outcomes) =
                        checks::contrast_checked(&page, &model, &with_unseen, dark);
                    tally.record(Some(theme.name()), size, outcomes);
                    for h in found {
                        seen.insert((h.key.clone(), h.subject.clone()));
                        if !contrast_base.contains(&(h.key.clone(), h.subject.clone())) {
                            hits.push((index, Some(theme.name().to_string()), h));
                        }
                    }
                }
                if obscured {
                    let bars = checks::bars(&page, &model, size);
                    let padding = padding_at(
                        &page,
                        padding.get_or_insert_with(|| scroll_padding(&page)),
                        size,
                    );
                    focus_hits.extend(checks::focus_obscured(&page, &model, &bars, size, padding));
                }
            }
            if states || !targets.is_empty() {
                focus_hits.extend(states_under(
                    &mut page,
                    Some(theme),
                    &seen,
                    &mut layouts,
                    &mut hits,
                ));
            }
            for h in focus_hits {
                if !focus_base.contains(&(h.rule, h.key.clone(), h.subject.clone())) {
                    hits.push((index, Some(theme.name().to_string()), h));
                }
            }
            revert_theme(&mut page, theme, previous);
        }
        for &stress in options.stress.iter().filter(|s| !s.rewrites_content()) {
            let sheet = match stress {
                Stress::Text200 => scale_text(&mut page, &sizes, 2.0),
                _ => page.add_ua_sheet(TEXT_SPACING),
            };
            page.restyle();
            layouts += 1;
            let mut blocks = lines::blocks(&page);
            mark_blocks(&page, &mut blocks, unemulated);
            let all: Vec<&Block> = blocks.iter().filter(|b| checked.contains(&b.key)).collect();
            let mut model = geometry::Model::new(&page, size, &all);
            let mut found = Vec::new();
            for block in &all {
                if let Some(view) = model.view(block) {
                    found.extend(block_hits(&page, block, &view, options));
                }
            }
            model.keep_blocks(|_| true);
            found.extend(geometry::hits(&page, &model, options));
            if options.on(Rule::Overflow) {
                found.extend(viewport_overflow(&page, size));
            }
            for h in found {
                if h.rule.loses_content()
                    && !loss.contains(&(h.rule, h.key.clone(), h.subject.clone()))
                {
                    hits.push((index, Some(stress.name().to_string()), h));
                }
            }
            page.remove_ua_sheet(&sheet);
        }
    }
    for &stress in options.stress.iter().filter(|s| s.rewrites_content()) {
        let mut copy = Page::load_as(source, relative, fonts, options.device)?;
        stress.apply(&mut copy);
        let mut marked = None;
        for (index, &size) in viewports.iter().enumerate() {
            copy.resolve_at(size);
            let marked = marked.get_or_insert_with(|| unemulated_nodes(&copy));
            layouts += 1;
            if stress == Stress::Cjk
                && lines::blocks(&copy)
                    .iter()
                    .any(|b| b.has_no_font() || b.missing_glyphs)
            {
                warnings.push(
                    "--stress cjk: the fonts loaded have no CJK glyphs, so its lines are not Chrome's; pass --font-dir with a CJK font"
                        .into(),
                );
            }
            for h in lost_content(&copy, size, options, marked) {
                if !losses[index].contains(&(h.rule, h.key.clone(), h.subject.clone())) {
                    hits.push((index, Some(stress.name().to_string()), h));
                }
            }
        }
    }
    if css.contains(":lang(") {
        warnings.push(
            ":lang() with a list or a quoted range never matches (Chrome drops it too): its rules were ignored"
                .into(),
        );
    }
    warnings.append(&mut page.warnings);
    warnings.extend(page.font_warnings.drain(..).map(|w| format!("font: {w}")));
    if !fontless.is_empty() {
        warnings.push(format!(
            "text with no font was only checked for contrast (font-family: {}); load the site's fonts with @font-face or pass --font-dir",
            fontless.into_iter().collect::<Vec<_>>().join(" / ")
        ));
    }
    let exempt = exempt_paths(&page, &options.constraints);
    if !exempt.is_empty() {
        hits.retain(|(_, _, h)| {
            !(h.rule == Rule::Contrast
                && h.severity == Severity::Unverified
                && exempt
                    .iter()
                    .any(|(path, _)| geometry::within(path, &h.key)))
        });
    }
    let mut out = finish(
        &page,
        name,
        hits,
        &labels,
        skipped.into_values().collect(),
        warnings,
        layouts,
    );
    out.partial = partial.into_values().collect();
    out.coverage = tally.finish(&exempt);
    out.census = census.map(|c| c.finish(&out.page));
    Ok(out)
}

fn container_hits(page: &Page) -> Vec<Hit> {
    let issues = page.container_issues();
    if issues.is_empty() {
        return Vec::new();
    }
    let names = page.names();
    issues
        .iter()
        .filter_map(|issue| {
            let (key, label) = names.get(&issue.node)?;
            Some(Hit {
                rule: Rule::ContainerQuery,
                severity: Severity::Unverified,
                key: key.clone(),
                label: label.clone(),
                subject: issue.subject.clone(),
                margin: None,
                detail: Detail {
                    reason: Some(issue.reason),
                    ..Detail::default()
                },
            })
        })
        .collect()
}

/// Contrast outcomes per theme and viewport class, the worst at any width
/// of the class for each element.
#[derive(Default)]
struct Tally(BTreeMap<(Option<String>, &'static str), BTreeMap<String, checks::Outcome>>);

/// https://m3.material.io/foundations/layout/applying-layout/window-size-classes
pub fn viewport_class(width: u32) -> &'static str {
    match width {
        0..600 => "compact",
        600..840 => "medium",
        _ => "expanded",
    }
}

impl Tally {
    fn record(
        &mut self,
        theme: Option<&str>,
        size: Size,
        outcomes: Vec<(String, checks::Outcome)>,
    ) {
        use checks::Outcome;
        let rank = |o: &Outcome| match o {
            Outcome::Skipped => 0,
            Outcome::Passed => 1,
            Outcome::Failed => 2,
            Outcome::Unverified(_) => 3,
        };
        let row = self
            .0
            .entry((theme.map(str::to_string), viewport_class(size.width)))
            .or_default();
        for (path, outcome) in outcomes {
            let old = row.entry(path).or_insert(outcome);
            if rank(&outcome) > rank(old) {
                *old = outcome;
            }
        }
    }

    fn finish(self, exempt: &[(String, String)]) -> Vec<Coverage> {
        use checks::Outcome;
        self.0
            .into_iter()
            .map(|((theme, viewport_class), row)| {
                let mut c = Coverage {
                    theme,
                    viewport_class,
                    checked: 0,
                    verified: 0,
                    passed: 0,
                    failed: 0,
                    unverified: 0,
                    skipped: 0,
                    reasons: checks::Reason::ALL.iter().map(|r| (r.name(), 0)).collect(),
                    exceptions: Vec::new(),
                };
                for (path, outcome) in row {
                    match outcome {
                        Outcome::Skipped => c.skipped += 1,
                        Outcome::Passed => c.passed += 1,
                        Outcome::Failed => c.failed += 1,
                        Outcome::Unverified(reason) => {
                            match exempt.iter().find(|(p, _)| geometry::within(p, &path)) {
                                Some((_, why)) => c.exceptions.push(Exception {
                                    path,
                                    reason: why.clone(),
                                }),
                                None => {
                                    c.unverified += 1;
                                    *c.reasons.entry(reason.name()).or_default() += 1;
                                }
                            }
                        }
                    }
                }
                c.verified = c.passed + c.failed + c.exceptions.len();
                c.checked = c.verified + c.unverified;
                c
            })
            .collect()
    }
}

/// Elements the config lists as reviewed by hand, with the reason given.
fn exempt_paths(page: &Page, constraints: &Constraints) -> Vec<(String, String)> {
    let names = page.names();
    let mut out = Vec::new();
    for e in &constraints.contrast_exceptions {
        for node in page.doc.query_selector_all(&e.selector).unwrap_or_default() {
            if let Some((path, _)) = names.get(&node) {
                out.push((path.clone(), e.reason.clone()));
            }
        }
    }
    out
}

pub(crate) fn finish(
    page: &Page,
    name: String,
    mut hits: Vec<(usize, Option<String>, Hit)>,
    labels: &HashMap<String, String>,
    skipped: Vec<Skipped>,
    mut warnings: Vec<String>,
    layouts: usize,
) -> PageLayout {
    warnings.sort();
    warnings.dedup();
    for (_, condition, hit) in &mut hits {
        if condition.is_some()
            && let Some(label) = labels.get(&hit.key)
        {
            hit.label.clone_from(label);
        }
    }
    let position: HashMap<String, usize> = page
        .entries()
        .into_iter()
        .enumerate()
        .map(|(i, e)| (e.key, i))
        .collect();
    let entries = page.entries();
    let by_label: HashMap<&str, &str> = entries
        .iter()
        .map(|e| (e.label.as_str(), e.anchor.as_str()))
        .collect();
    let anchors: HashMap<&str, &str> = entries
        .iter()
        .map(|e| (e.key.as_str(), e.anchor.as_str()))
        .collect();
    let mut findings = group(hits);
    for f in &mut findings {
        f.anchor = anchor(&anchors, &f.path);
        f.fingerprint = anchor_labels(&by_label, &f.labelled);
    }
    findings.sort_by_key(|f| {
        let element = f.path.split("/(anonymous)").next().unwrap_or(&f.path);
        position.get(element).copied().unwrap_or(usize::MAX)
    });
    PageLayout {
        page: name,
        findings,
        skipped,
        partial: Vec::new(),
        warnings,
        coverage: Vec::new(),
        layouts,
        census: None,
    }
}

/// The anchor of the element `path` names, with what follows the element
/// (an anonymous box), or `path` itself when no element matches.
fn anchor(anchors: &HashMap<&str, &str>, path: &str) -> String {
    let mut end = path.len();
    loop {
        if let Some(a) = anchors.get(&path[..end]) {
            return format!("{a}{}", &path[end..]);
        }
        match path[..end].rfind('/') {
            Some(i) if i > 0 => end = i,
            _ => return path.to_string(),
        }
    }
}

/// `text` with the element labels it quotes (`html > body > div#app[2]`)
/// replaced by their anchors, which do not hold sibling indices.
fn anchor_labels(by_label: &HashMap<&str, &str>, text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("html") {
        let boundary = rest[..at]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '-' && c != '_');
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let mut best = None;
        let mut end = "html".len();
        if boundary {
            loop {
                if by_label.contains_key(&rest[..end]) {
                    best = Some(end);
                }
                let Some(next) = rest[end..].strip_prefix(" > ") else {
                    break;
                };
                let step = next
                    .find(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | ')' | '"'))
                    .unwrap_or(next.len());
                end += " > ".len() + step;
            }
        }
        match best {
            Some(end) => {
                out.push_str(by_label[&rest[..end]]);
                rest = &rest[end..];
            }
            None => {
                out.push_str("html");
                rest = &rest["html".len()..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// https://www.w3.org/WAI/WCAG22/Understanding/text-spacing.html, as user-agent
/// `!important`, which wins over every author declaration.
const TEXT_SPACING: &str = "* { line-height: 1.5 !important; letter-spacing: 0.12em !important; word-spacing: 0.16em !important; } p { margin-bottom: 2em !important; }";

const SCALE_ATTR: &str = "data-cssdiff-font";

/// Every font size times `factor`, fixed pixel sizes included: each element
/// is tagged with its base size, and a user-agent `!important` rule sets it.
fn scale_text(
    page: &mut Page,
    sizes: &[(NodeId, Option<&'static str>, f32)],
    factor: f32,
) -> blitz_dom::UserAgentStylesheet {
    let mut tags: HashMap<NodeId, String> = HashMap::new();
    let mut rules = String::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for &(node, pseudo, px) in sizes {
        let token = format!("{}{}", pseudo.unwrap_or("e"), (px * 100.0).round() as u32);
        let tag = tags.entry(node).or_default();
        tag.push(' ');
        tag.push_str(&token);
        if seen.insert(token.clone()) {
            let selector = format!("[{SCALE_ATTR}~=\"{token}\"]");
            let target = match pseudo {
                Some(p) => format!("{selector}::{p}"),
                None => selector,
            };
            writeln!(
                rules,
                "{target} {{ font-size: {}px !important; }}",
                px * factor
            )
            .unwrap();
        }
    }
    let mut mutator = page.doc.mutate();
    let qual = blitz_dom::QualName::new(
        None,
        blitz_dom::Namespace::from(""),
        blitz_dom::LocalName::from(SCALE_ATTR),
    );
    for (node, tag) in tags {
        mutator.set_attribute(node, qual.clone(), tag.trim());
    }
    drop(mutator);
    page.add_ua_sheet(&rules)
}

fn apply_theme(page: &mut Page, theme: &Theme) -> Option<String> {
    match theme {
        Theme::Dark => {
            page.set_dark(true);
            None
        }
        Theme::Attr { attr, value, .. } => {
            let previous = page.root_attr(attr);
            let new = match (&previous, attr.as_str()) {
                (Some(classes), "class") => format!("{classes} {value}"),
                _ => value.clone(),
            };
            page.set_root_attr(attr, Some(&new));
            previous
        }
    }
}

fn revert_theme(page: &mut Page, theme: &Theme, previous: Option<String>) {
    match theme {
        Theme::Dark => page.set_dark(false),
        Theme::Attr { attr, .. } => page.set_root_attr(attr, previous.as_deref()),
    }
}

fn lost_content(
    page: &Page,
    size: Size,
    options: &Options,
    marked: &HashMap<NodeId, Declared>,
) -> Vec<Hit> {
    let mut blocks = lines::blocks(page);
    let skipped = mark_blocks(page, &mut blocks, marked);
    let all: Vec<&Block> = blocks
        .iter()
        .filter(|b| !b.has_no_font() && !skipped.contains_key(&b.key))
        .collect();
    let mut model = geometry::Model::new(page, size, &all);
    let mut found = Vec::new();
    for block in &all {
        if let Some(view) = model.view(block) {
            found.extend(block_hits(page, block, &view, options));
        }
    }
    model.keep_blocks(|_| true);
    found.extend(geometry::hits(page, &model, options));
    if options.on(Rule::Overflow) {
        found.extend(viewport_overflow(page, size));
    }
    found.retain(|h| h.rule.loses_content());
    found
}

/// `(rule, path, subject, severity, condition)`
type HitKey = (Rule, String, String, Severity, Option<String>);

struct Grouped {
    label: String,
    indices: Vec<usize>,
    margin: Option<f32>,
    detail: Detail,
    excess: Option<f32>,
}

fn group(hits: Vec<(usize, Option<String>, Hit)>) -> Vec<Finding> {
    let mut order: Vec<HitKey> = Vec::new();
    let mut by_key: HashMap<HitKey, Grouped> = HashMap::new();
    for (index, condition, hit) in hits {
        let excess = hit.excess();
        let key = (hit.rule, hit.key, hit.subject, hit.severity, condition);
        let entry = by_key.entry(key.clone()).or_insert_with(|| {
            order.push(key);
            Grouped {
                label: hit.label,
                indices: Vec::new(),
                margin: hit.margin,
                detail: hit.detail,
                excess: None,
            }
        });
        if entry.indices.last() != Some(&index) {
            entry.indices.push(index);
        }
        entry.excess = match (entry.excess, excess) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
    }
    order
        .into_iter()
        .map(|key| {
            let Grouped {
                label,
                indices,
                margin,
                detail,
                excess,
            } = by_key.remove(&key).unwrap();
            let (rule, path, subject, severity, condition) = key;
            let source = condition
                .as_deref()
                .and_then(|c| Stress::ALL.iter().find(|s| s.name() == c))
                .map(|s| s.source())
                .or(rule.source());
            Finding {
                rule,
                severity,
                element: label,
                path: path.clone(),
                condition,
                widths: ranges(&indices),
                source,
                margin: margin.map(|m| (m * 10.0).round() / 10.0),
                role: detail.role,
                selector: detail.selector,
                measured: detail.measured,
                allowed: detail.allowed,
                reason: detail.reason,
                anchor: path,
                labelled: detail.fingerprint.unwrap_or_else(|| subject.clone()),
                fingerprint: String::new(),
                excess,
                subject,
            }
        })
        .collect()
}

/// Index ranges until `resolve_widths` maps them to pixels.
fn ranges(indices: &[usize]) -> Vec<[u32; 2]> {
    let mut out: Vec<[u32; 2]> = Vec::new();
    for &i in indices {
        let i = i as u32;
        match out.last_mut() {
            Some(last) if last[1] + 1 == i => last[1] = i,
            _ => out.push([i, i]),
        }
    }
    out
}

pub fn resolve_widths(pages: &mut [PageLayout], viewports: &[Size]) {
    for page in pages {
        for f in &mut page.findings {
            for r in &mut f.widths {
                *r = [
                    viewports[r[0] as usize].width,
                    viewports[r[1] as usize].width,
                ];
            }
        }
    }
}

fn block_hits(page: &Page, block: &Block, view: &View, options: &Options) -> Vec<Hit> {
    let mut out = Vec::new();
    let lines = &block.lines;
    let doc = &page.doc;
    let mut hit = |rule: Rule, subject: String, margin: Option<f32>| {
        if !options.rules.contains(&rule) {
            return;
        }
        let severity = if margin.is_some_and(|m| m > -options.tolerance) {
            Severity::Uncertain
        } else {
            rule.severity()
        };
        out.push(Hit {
            rule,
            severity,
            key: block.key.clone(),
            label: block.label.clone(),
            subject,
            margin,
            detail: Detail::default(),
        });
    };
    let chosen =
        |i: usize| i > 0 && matches!(lines[i - 1].break_reason, Break::Regular | Break::None);
    let mut offset = 0;
    let mut split_words: Vec<String> = Vec::new();

    for (i, line) in lines.iter().enumerate() {
        offset += line.text.len();
        if line.text.trim().is_empty() {
            continue;
        }
        let cut = view.cut.is_some_and(|right| line.ink.right() > right + 0.5);
        if line.slack < -0.5 && !cut {
            hit(Rule::Overflow, normalize(&line.text), Some(line.slack));
        }
        if splits_word(line, lines.get(i + 1))
            && splits_letters(&block.text, offset)
            && let Some(next) = lines.get(i + 1)
        {
            let word = word_at(&block.text, offset).to_string();
            if !split_words.contains(&word) {
                hit(
                    Rule::MidWord,
                    word.clone(),
                    Some(next.pull_margin.unwrap_or(f32::MIN)),
                );
                split_words.push(word);
            }
        }
        if chosen(i) {
            let text = line.text.trim_start();
            if text.chars().next().is_some_and(is_closing_punct) {
                hit(
                    Rule::LineStartPunct,
                    format!("{} | {}", last_word(&lines[i - 1].text), first_word(text)),
                    Some(line.pull_margin.unwrap_or(f32::MIN)),
                );
            }
        }
    }

    if lines.len() >= 2
        && chosen(lines.len() - 1)
        && !splits_word(&lines[lines.len() - 2], lines.last())
    {
        let last = &lines[lines.len() - 1];
        let word = last.text.trim();
        if word.chars().any(char::is_alphanumeric)
            && !word.chars().any(char::is_whitespace)
            && word.chars().count() <= options.orphan_chars
        {
            hit(
                Rule::Orphan,
                word.to_string(),
                Some(last.pull_margin.unwrap_or(f32::MIN)),
            );
        }
    }

    let mut links: Vec<NodeId> = Vec::new();
    for line in lines {
        for &owner in &line.owners {
            if is_tag(page, owner, "a") && !links.contains(&owner) {
                links.push(owner);
            }
        }
    }
    for link in links {
        let spans: Vec<usize> = (0..lines.len())
            .filter(|&i| lines[i].owners.contains(&link))
            .collect();
        if spans.len() >= 2 {
            let text = doc
                .get_node(link)
                .map(|n| normalize(&n.text_content()))
                .unwrap_or_default();
            hit(
                Rule::LinkSplit,
                text,
                Some(lines[spans[1]].pull_margin.unwrap_or(f32::MIN)),
            );
        }
    }

    let text_lines = lines.iter().filter(|l| !l.text.trim().is_empty()).count();
    if text_lines >= 2
        && let Some(control) = owning_control(page, block.node)
        && !fills_its_line(page, control)
    {
        let full: f32 = lines.iter().map(|l| l.advance + l.hanging).sum::<f32>()
            - lines.last().map_or(0.0, |l| l.hanging);
        hit(
            Rule::ControlWrap,
            normalize(&block.text),
            Some(block.content_width - full),
        );
    }

    if lang::of(doc, block.node).is_some_and(is_french) && !in_code(page, block.node) {
        for subject in unbound_punctuation(&block.text) {
            hit(Rule::FrSpace, subject, None);
        }
    }
    if let Some(wrap) = &block.wrap {
        adjust(wrap, &mut out);
    }
    out
}

/// Boxes reaching past the viewport's right edge, outermost only, unless an
/// ancestor clips them.
fn viewport_overflow(page: &Page, size: Size) -> Vec<Hit> {
    let doc = &page.doc;
    let width = size.width as f32;
    let names = page.names();
    let mut out = Vec::new();
    let mut stack = vec![(doc.root_node().id, false)];
    while let Some((id, clipped)) = stack.pop() {
        let Some(node) = doc.get_node(id) else {
            continue;
        };
        let mut clipped = clipped;
        if node.is_element() {
            let right = node.absolute_position(0.0, 0.0).x + node.final_layout().size.width;
            let over = right - width;
            if !clipped && over > 0.5 {
                if let Some((key, label)) = names.get(&id).cloned() {
                    out.push(Hit {
                        rule: Rule::Overflow,
                        severity: Severity::Error,
                        key,
                        label,
                        subject: "past the viewport's right edge".into(),
                        margin: Some(-over),
                        detail: Detail::default(),
                    });
                }
                continue;
            }
            clipped = clipped || clips(page, id);
        }
        stack.extend(node.children.iter().map(|&c| (c, clipped)));
    }
    out
}

fn clips(page: &Page, node: NodeId) -> bool {
    page.computed(node).is_some_and(|s| {
        let value =
            s.computed_value_to_string(PropertyDeclarationId::Longhand(LonghandId::OverflowX));
        value != "visible"
    })
}

fn font_family(page: &Page, node: NodeId) -> String {
    page.computed(node)
        .map(|s| {
            s.computed_value_to_string(PropertyDeclarationId::Longhand(LonghandId::FontFamily))
        })
        .unwrap_or_default()
}

fn is_tag(page: &Page, node: NodeId, tag: &str) -> bool {
    page.doc
        .get_node(node)
        .and_then(|n| n.element_data())
        .is_some_and(|d| &*d.name.local == tag)
}

#[derive(PartialEq)]
enum Control {
    /// Labelled by the first block of text inside it, at any depth.
    Button,
    /// Labelled by its own text only.
    Own,
    /// Not labelled by the text inside it, like a link.
    Other,
}

fn control(page: &Page, node: &blitz_dom::Node) -> Option<Control> {
    let tag = &*node.element_data()?.name.local;
    let role = node.attr(blitz_dom::local_name!("role"));
    if matches!(tag, "button" | "summary") || matches!(role, Some("button" | "tab")) {
        return Some(Control::Button);
    }
    match tag {
        "label" => Some(Control::Own),
        "a" if page
            .computed(node.id)
            .is_some_and(|s| geometry::has_panel(&s))
            && text_blocks(page, node.id, 2).len() == 1 =>
        {
            Some(Control::Button)
        }
        "a" | "input" | "select" | "textarea" => Some(Control::Other),
        _ => None,
    }
}

/// The control a block of text labels: its own text, or for a button the
/// first block inside it, unless a paragraph, the button's description or
/// another control holds the block.
fn owning_control(page: &Page, block: NodeId) -> Option<NodeId> {
    let doc = &page.doc;
    let mut node = doc.get_node(block)?;
    if node.is_anonymous() {
        node = doc.get_node(node.layout_parent.get().or(node.parent)?)?;
    }
    match control(page, node) {
        Some(Control::Button | Control::Own) => return Some(node.id),
        Some(Control::Other) => return None,
        None => {}
    }
    let mut between = vec![node];
    let button = loop {
        let parent = doc.get_node(between.last()?.parent?)?;
        match control(page, parent) {
            Some(Control::Button) => break parent,
            Some(_) => return None,
            None => between.push(parent),
        }
    };
    let described = button
        .attr(blitz_dom::local_name!("aria-describedby"))
        .unwrap_or("");
    let describes = |n: &blitz_dom::Node| {
        n.attr(blitz_dom::local_name!("id"))
            .is_some_and(|id| described.split_whitespace().any(|d| d == id))
    };
    if between
        .iter()
        .any(|n| is_tag(page, n.id, "p") || describes(n))
    {
        return None;
    }
    (text_blocks(page, button.id, 1).first() == Some(&block)).then_some(button.id)
}

/// The first `limit` blocks holding text inside `root`, in document order.
fn text_blocks(page: &Page, root: NodeId, limit: usize) -> Vec<NodeId> {
    let doc = &page.doc;
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        let Some(node) = doc.get_node(id) else {
            continue;
        };
        let Some(data) = node.element_data() else {
            continue;
        };
        if &*data.name.local == "svg" {
            continue;
        }
        if data
            .inline_layout_data
            .as_ref()
            .is_some_and(|l| !l.text.trim().is_empty())
        {
            out.push(id);
            if out.len() == limit {
                break;
            }
        }
        match &*node.layout_children.borrow() {
            Some(children) => stack.extend(children.iter().rev()),
            None => stack.extend(node.children.iter().rev()),
        }
    }
    out
}

/// A control as wide as its container, like an accordion header: its text
/// can only wrap.
fn fills_its_line(page: &Page, node: NodeId) -> bool {
    let doc = &page.doc;
    let Some(mut node) = doc.get_node(node) else {
        return false;
    };
    if node.is_anonymous()
        && let Some(parent) = node.layout_parent.get().and_then(|id| doc.get_node(id))
    {
        node = parent;
    }
    let Some(parent) = node
        .layout_parent
        .get()
        .or(node.parent)
        .and_then(|id| doc.get_node(id))
    else {
        return false;
    };
    let p = parent.final_layout();
    let room = p.size.width - p.padding.left - p.padding.right - p.border.left - p.border.right;
    node.final_layout().size.width >= room - 0.5
}

/// A break inside a word: forced for want of room, or between two Hangul
/// syllables (Korean without `word-break: keep-all`).
fn splits_word(line: &lines::Line, next: Option<&lines::Line>) -> bool {
    let Some(next) = next else {
        return false;
    };
    line.break_reason == Break::Emergency
        || (line.break_reason == Break::Regular
            && line.text.chars().next_back().is_some_and(is_hangul)
            && next.text.chars().next().is_some_and(is_hangul))
}

/// The break at `offset` falls between two letters of a word: not after a
/// `/` or other punctuation, and not inside a hash, id or number, whose
/// letters and digits form no word.
fn splits_letters(text: &str, offset: usize) -> bool {
    let Some((before, after)) = text.split_at_checked(offset) else {
        return true;
    };
    let left = before
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_alphanumeric())
        .last()
        .map_or("", |(i, _)| &before[i..]);
    let right = after
        .split(|c: char| !c.is_alphanumeric())
        .next()
        .unwrap_or("");
    left.chars().next_back().is_some_and(char::is_alphabetic)
        && right.chars().next().is_some_and(char::is_alphabetic)
        && !left.chars().chain(right.chars()).any(|c| c.is_numeric())
}

fn is_hangul(c: char) -> bool {
    matches!(c, '\u{ac00}'..='\u{d7a3}' | '\u{1100}'..='\u{11ff}' | '\u{3130}'..='\u{318f}')
}

fn is_closing_punct(c: char) -> bool {
    matches!(
        c,
        ':' | ';'
            | '!'
            | '?'
            | ','
            | '.'
            | ')'
            | ']'
            | '}'
            | '%'
            | '»'
            | '›'
            | '…'
            | '’'
            | '”'
            | '、'
            | '。'
            | '，'
            | '．'
            | '：'
            | '；'
            | '！'
            | '？'
            | '」'
            | '』'
            | '）'
            | '】'
            | '〉'
            | '》'
            | '〕'
            | '］'
            | '｝'
            | '〙'
            | '〗'
            | '〟'
    )
}

fn is_french(lang: &str) -> bool {
    let lang = lang.to_ascii_lowercase();
    lang == "fr" || lang.starts_with("fr-")
}

pub(crate) fn in_code(page: &Page, node: NodeId) -> bool {
    let mut current = Some(node);
    while let Some(id) = current {
        if ["pre", "code", "kbd", "samp"]
            .iter()
            .any(|tag| is_tag(page, id, tag))
        {
            return true;
        }
        current = page
            .doc
            .get_node(id)
            .and_then(|n| n.layout_parent.get().or(n.parent));
    }
    false
}

/// Pairs of words around a space that French typography makes non-breaking:
/// before `: ; ! ? »` and after `«`.
fn unbound_punctuation(text: &str) -> Vec<String> {
    let breakable = |c: char| c.is_whitespace() && !matches!(c, '\u{a0}' | '\u{202f}' | '\u{2007}');
    let words: Vec<&str> = text.split(breakable).filter(|w| !w.is_empty()).collect();
    let mut out: Vec<String> = Vec::new();
    for pair in words.windows(2) {
        let (before, after) = (pair[0], pair[1]);
        if after.starts_with([':', ';', '!', '?', '»']) || before.ends_with('«') {
            let subject = format!("{before} {after}");
            if !out.contains(&subject) {
                out.push(subject);
            }
        }
    }
    out
}

fn word_at(text: &str, offset: usize) -> &str {
    let offset = offset.min(text.len());
    let start = text[..offset].rfind(char::is_whitespace).map_or(0, |i| {
        i + text[i..].chars().next().map_or(1, char::len_utf8)
    });
    let end = text[offset..]
        .find(char::is_whitespace)
        .map_or(text.len(), |i| offset + i);
    &text[start..end]
}

fn first_word(text: &str) -> &str {
    let text = text.trim_start();
    text.split(char::is_whitespace).next().unwrap_or("")
}

fn last_word(text: &str) -> &str {
    let text = text.trim_end();
    text.rsplit(char::is_whitespace).next().unwrap_or("")
}

pub fn normalize(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn scroll_padding(page: &Page) -> Vec<(String, String)> {
    let root = page.doc.try_root_element().map(|n| n.id);
    let mut out = Vec::new();
    for (css, inline) in page.css_sources() {
        let rules: Vec<(String, String)> = match inline {
            Some(node) if Some(node) == root => vec![(String::new(), css)],
            Some(_) => continue,
            None => style_rules(&css),
        };
        for (selector, body) in rules {
            if !body.to_ascii_lowercase().contains("scroll-padding") {
                continue;
            }
            let matches_root = selector.is_empty()
                || page
                    .doc
                    .query_selector_all(&selector)
                    .is_ok_and(|nodes| root.is_some_and(|r| nodes.contains(&r)));
            if matches_root {
                out.extend(
                    declarations(&body)
                        .filter(|(property, _)| property.starts_with("scroll-padding")),
                );
            }
        }
    }
    out
}

fn padding_at(page: &Page, declarations: &[(String, String)], size: Size) -> [Padding; 2] {
    if declarations.is_empty() {
        return [Padding::None; 2];
    }
    let styles = page.doc.try_root_element().and_then(|n| n.primary_styles());
    let rem = styles
        .as_ref()
        .map_or(16.0, |s| s.slow_clone_font_size().computed_size().px());
    let mut vars = HashMap::new();
    if let Some(styles) = &styles {
        let custom = styles.custom_properties();
        for (name, value) in custom.inherited.iter().chain(custom.non_inherited.iter()) {
            if let Some(value) = value {
                vars.insert(name.to_string(), value.to_variable_value().css.clone());
            }
        }
    }
    let env = padding::Env {
        rem,
        width: size.width as f32,
        height: size.height as f32,
        vars: &vars,
    };
    padding::resolve(declarations, &env)
}

/// Properties that change where lines break but that the layout engine does
/// not implement. Stylo drops them when parsing, so they are found in the
/// stylesheet sources.
pub(crate) fn unemulated_nodes(page: &Page) -> HashMap<NodeId, Declared> {
    let mut out = marked_nodes(page);
    for (id, value) in field_sizing(page) {
        let Some(node) = page.doc.get_node(id) else {
            continue;
        };
        if !value.contains("content") || lines::is_text_input(node) {
            continue;
        }
        let reason = match node.element_data().map(|d| &*d.name.local) {
            Some("textarea") => "field-sizing: content on a <textarea>",
            Some("select") => "field-sizing: content on a <select>",
            Some("input") => "field-sizing: content on a non-text <input>",
            _ => continue,
        };
        let mut current = node.layout_parent.get().or(node.parent);
        while let Some(node) = current.and_then(|id| page.doc.get_node(id)) {
            if node
                .element_data()
                .is_some_and(|d| d.inline_layout_data.is_some())
            {
                out.entry(node.id).or_default().skip.get_or_insert(reason);
                break;
            }
            current = node.layout_parent.get().or(node.parent);
        }
    }
    out
}

/// Each element's `field-sizing`, which Stylo does not parse: the inline
/// style, else the last rule setting it.
pub(crate) fn field_sizing(page: &Page) -> HashMap<NodeId, String> {
    let mut out = HashMap::new();
    let sources = page.css_sources();
    if !sources.iter().any(|(css, _)| css.contains("field-sizing")) {
        return out;
    }
    let value = |body: &str| {
        declarations(body)
            .filter(|(p, _)| p == "field-sizing")
            .last()
            .map(|(_, v)| v.to_ascii_lowercase())
    };
    let mut inline = Vec::new();
    for (css, node) in &sources {
        if !css.contains("field-sizing") {
            continue;
        }
        if let Some(node) = node {
            inline.extend(value(css).map(|v| (*node, v)));
            continue;
        }
        for (selector, body) in style_rules(css) {
            let Some(v) = value(&body) else {
                continue;
            };
            if let Ok(nodes) = page.doc.query_selector_all(&selector) {
                for node in nodes {
                    out.insert(node, v.clone());
                }
            }
        }
    }
    out.extend(inline);
    out
}

/// What an element's own rules set of the properties `unemulated_nodes` looks
/// for; `Some(None)` resets an inherited value.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Declared {
    skip: Option<&'static str>,
    style: Option<Option<WrapStyle>>,
    hyphens: Option<bool>,
    clamp: Option<Option<usize>>,
}

impl Declared {
    fn set(&mut self, (property, value): (String, String)) {
        let value = value.to_ascii_lowercase();
        match property.as_str() {
            "hyphens" | "-webkit-hyphens" | "-ms-hyphens" => {
                self.hyphens = Some(value.contains("auto"));
            }
            "text-wrap" | "text-wrap-style" => {
                self.style = Some(if value.contains("balance") {
                    Some(WrapStyle::Balance)
                } else if value.contains("pretty") {
                    Some(WrapStyle::Pretty)
                } else {
                    None
                });
            }
            "line-clamp" | "-webkit-line-clamp" => {
                let value = value.trim_end_matches("!important").trim();
                self.clamp = Some((value != "none").then(|| {
                    value
                        .split_whitespace()
                        .next()
                        .and_then(|n| n.parse().ok())
                        .filter(|&n| n > 0)
                        .unwrap_or(1)
                }));
            }
            _ => {}
        }
    }

    fn sets_any(&self) -> bool {
        self.style.is_some() || self.hyphens.is_some() || self.clamp.is_some()
    }
}

fn marked_nodes(page: &Page) -> HashMap<NodeId, Declared> {
    let mut out: HashMap<NodeId, Declared> = HashMap::new();
    let mut inline = Vec::new();
    for (css, node) in page.css_sources() {
        if !["hyphens", "text-wrap", "line-clamp"]
            .iter()
            .any(|p| css.contains(p))
        {
            continue;
        }
        if let Some(node) = node {
            inline.push((node, css));
            continue;
        }
        for (selector, body) in style_rules(&css) {
            let mut declared = Declared::default();
            declarations(&body).for_each(|d| declared.set(d));
            if !declared.sets_any() {
                continue;
            }
            if let Ok(nodes) = page.doc.query_selector_all(&selector) {
                for node in nodes {
                    let own = out.entry(node).or_default();
                    own.style = declared.style.or(own.style);
                    own.hyphens = declared.hyphens.or(own.hyphens);
                    own.clamp = declared.clamp.or(own.clamp);
                }
            }
        }
    }
    for (node, css) in inline {
        let own = out.entry(node).or_default();
        declarations(&css).for_each(|d| own.set(d));
    }
    out
}

/// A block whose lines the layout engine gets wrong: `Err` with why when
/// nothing can be checked on it, else the wrapping it lays out greedily, which
/// `text-wrap`, `hyphens` and `line-clamp` inherit or apply to from ancestors.
fn unemulated(
    page: &Page,
    node: NodeId,
    marked: &HashMap<NodeId, Declared>,
) -> Result<Option<Wrap>, &'static str> {
    let mut style = None;
    let mut hyphens = None;
    let mut clamp = None;
    let mut current = Some(node);
    while let Some(id) = current {
        if let Some(d) = marked.get(&id) {
            if let Some(reason) = d.skip {
                return Err(reason);
            }
            style = style.or(d.style);
            hyphens = hyphens.or(d.hyphens);
            clamp = clamp.or(d.clamp);
        }
        let Some(node) = page.doc.get_node(id) else {
            break;
        };
        current = node.layout_parent.get().or(node.parent);
    }
    let wrap = Wrap {
        style: style.flatten(),
        hyphens: hyphens.unwrap_or(false),
        clamp: clamp.flatten(),
        clamped: false,
    };
    Ok(wrap.is_set().then_some(wrap))
}

/// Marks each block with the wrapping it was laid out without, and drops the
/// lines past a `line-clamp`, which Chrome does not draw. Returns why, by key,
/// for the blocks with nothing to check.
pub(crate) fn mark_blocks(
    page: &Page,
    blocks: &mut [Block],
    marked: &HashMap<NodeId, Declared>,
) -> HashMap<String, &'static str> {
    let mut skipped = HashMap::new();
    if marked.is_empty() {
        return skipped;
    }
    for block in blocks {
        match unemulated(page, block.node, marked) {
            Err(reason) => {
                skipped.insert(block.key.clone(), reason);
            }
            Ok(wrap) => {
                block.wrap = wrap;
                if let Some(mut wrap) = wrap
                    && let Some(n) = wrap.clamp
                    && block.lines.len() > n
                {
                    block.lines.truncate(n);
                    wrap.clamped = true;
                    block.wrap = Some(wrap);
                }
            }
        }
    }
    skipped
}

/// The rules a block's wrapping leaves unchecked: those that depend on which
/// break opportunities were taken, and `orphan` when a clamp hides the last line.
pub(crate) fn unchecked(wrap: &Wrap) -> Vec<Rule> {
    let mut out = Vec::new();
    if wrap.moves_breaks() {
        out.extend([Rule::Orphan, Rule::LinkSplit, Rule::LineLength]);
    } else if wrap.clamped {
        out.push(Rule::Orphan);
    }
    out
}

/// Drops what `wrap` leaves unchecked and marks `uncertain` what Chrome may
/// avoid: a line starting with punctuation needs a break this engine chose,
/// and hyphenation can split a long word another way.
fn adjust(wrap: &Wrap, hits: &mut Vec<Hit>) {
    let skip = unchecked(wrap);
    hits.retain(|h| !skip.contains(&h.rule));
    for h in hits {
        let moved = match h.rule {
            Rule::LineStartPunct => wrap.moves_breaks(),
            Rule::Overflow | Rule::MidWord => wrap.hyphens,
            _ => false,
        };
        if moved {
            h.severity = Severity::Uncertain;
        }
    }
}

fn declarations(body: &str) -> impl Iterator<Item = (String, String)> + '_ {
    body.split(';').filter_map(|d| {
        let (p, v) = d.split_once(':')?;
        Some((p.trim().to_ascii_lowercase(), v.trim().to_string()))
    })
}

pub(crate) fn style_rules(css: &str) -> Vec<(String, String)> {
    let css = strip_comments(css);
    let mut out = Vec::new();
    let mut open: Vec<(String, usize)> = Vec::new();
    let mut start = 0;
    for (i, c) in css.char_indices() {
        match c {
            '{' => {
                open.push((css[start..i].trim().to_string(), i + 1));
                start = i + 1;
            }
            '}' => {
                if let Some((prelude, body)) = open.pop()
                    && !prelude.starts_with('@')
                    && !prelude.is_empty()
                {
                    out.push((prelude, css[body..i].to_string()));
                }
                start = i + 1;
            }
            ';' => start = i + 1,
            _ => {}
        }
    }
    out
}

pub(crate) fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(i) = rest.find("/*") {
        out.push_str(&rest[..i]);
        rest = rest[i + 2..]
            .split_once("*/")
            .map_or("", |(_, after)| after);
    }
    out.push_str(rest);
    out
}

impl LayoutReport {
    pub fn count(&self, severity: Severity) -> usize {
        self.pages
            .iter()
            .flat_map(|p| &p.findings)
            .filter(|f| f.severity == severity)
            .count()
    }

    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for page in &self.pages {
            if page.findings.is_empty() && page.skipped.is_empty() {
                continue;
            }
            writeln!(out, "{}", page.page).unwrap();
            let mut current = "";
            for f in &page.findings {
                if f.element != current {
                    writeln!(out, "  {}", f.element).unwrap();
                    current = &f.element;
                }
                writeln!(
                    out,
                    "    {:<10} {:<16} {:?}{}  {}{}",
                    f.severity.name(),
                    f.rule.name(),
                    f.subject,
                    f.condition
                        .as_deref()
                        .map(|c| format!(" [{c}]"))
                        .unwrap_or_default(),
                    f.widths
                        .iter()
                        .map(|[a, b]| if a == b {
                            format!("{a}px")
                        } else {
                            format!("{a}–{b}px")
                        })
                        .collect::<Vec<_>>()
                        .join(", "),
                    f.margin
                        .map(|m| format!("  ({m:+.1}px)"))
                        .unwrap_or_default()
                )
                .unwrap();
            }
            for s in &page.skipped {
                writeln!(out, "  skipped {} ({})", s.element, s.reason).unwrap();
            }
            if !page.partial.is_empty() {
                let mut reasons: BTreeMap<&str, usize> = BTreeMap::new();
                for p in &page.partial {
                    *reasons.entry(&p.reason).or_default() += 1;
                }
                let reasons: Vec<String> = reasons
                    .into_iter()
                    .map(|(reason, n)| format!("{reason} {n}"))
                    .collect();
                writeln!(
                    out,
                    "  partially checked: {} block(s) ({}), without the rules that depend on where lines break",
                    page.partial.len(),
                    reasons.join(", ")
                )
                .unwrap();
            }
        }
        for e in &self.fixed {
            writeln!(
                out,
                "fixed: {} {} {} {:?}",
                e.page,
                e.path,
                e.rule.name(),
                e.subject
            )
            .unwrap();
        }
        if let Some(comparison) = &self.baseline {
            out.push_str(&comparison.to_text());
        }
        out
    }
}
