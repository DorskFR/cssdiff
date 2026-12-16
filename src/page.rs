use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use blitz_dom::{BaseDocument, DocumentConfig, Node, NodeId, UserAgentStylesheet};
use blitz_html::HtmlDocument;
use blitz_traits::shell::{ColorScheme, Viewport};
use blitz_traits::time::Timestamp;
use parley::FontContext;

use style::properties::ComputedValues;
use style::servo_arc::Arc as ServoArc;

use crate::lang;
use crate::net::{self, FileNetProvider, HttpNetProvider, SharedFetched};
use crate::property::Property;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

impl std::fmt::Display for Size {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}x{}", self.width, self.height)
    }
}

impl std::str::FromStr for Size {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let (w, h) = s
            .split_once(['x', 'X'])
            .ok_or_else(|| format!("viewport must be WIDTHxHEIGHT, got {s:?}"))?;
        let parse = |v: &str| {
            v.trim()
                .parse::<u32>()
                .ok()
                .filter(|n| *n > 0)
                .ok_or_else(|| format!("invalid viewport dimension {v:?} in {s:?}"))
        };
        Ok(Size {
            width: parse(w)?,
            height: parse(h)?,
        })
    }
}

/// A user-action pseudo-class that can be forced on every element.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Hover,
    Focus,
    Active,
}

impl State {
    pub(crate) fn flags(self) -> stylo_dom::ElementState {
        use stylo_dom::ElementState as S;
        match self {
            State::Hover => S::HOVER,
            State::Focus => S::FOCUS,
            State::Active => S::ACTIVE,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            State::Hover => ":hover",
            State::Focus => ":focus",
            State::Active => ":active",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum Device {
    /// A mouse: `pointer: fine`, `hover: hover`
    #[default]
    Desktop,
    /// A touch phone: `pointer: coarse`, `hover: none`
    Mobile,
}

/// Where pages and their stylesheets come from.
pub enum Source {
    /// A built site on disk; `base` is the URL prefix it is served under.
    Dir {
        root: std::path::PathBuf,
        base: String,
    },
    /// A running server; pages are routes relative to `origin`.
    Http {
        origin: url::Url,
        agent: ureq::Agent,
    },
}

impl Source {
    /// Bytes of a page's HTML on disk, 0 over HTTP: a guess at how long it takes to check.
    pub fn weight(&self, relative: &Path) -> u64 {
        match self {
            Source::Dir { root, .. } => {
                std::fs::metadata(root.join(relative)).map_or(0, |m| m.len())
            }
            Source::Http { .. } => 0,
        }
    }
}

pub fn base_prefix(arg: &str) -> Result<String, String> {
    if arg.contains("://") || arg.contains(['?', '#']) {
        return Err(format!(
            "{arg:?} is not a path prefix: give a path such as /docs, without scheme, query or fragment"
        ));
    }
    Ok(path_prefix(arg))
}

pub(crate) fn path_prefix(base: &str) -> String {
    match base.trim().trim_matches('/') {
        "" => String::new(),
        path => format!("/{path}"),
    }
}

/// The server's path, then the route's path and query: never another host.
pub fn route_url(origin: &url::Url, route: &str) -> url::Url {
    let route = route.split('#').next().unwrap_or_default();
    let (path, query) = match route.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (route, None),
    };
    let mut url = origin.clone();
    url.set_fragment(None);
    url.set_path(&format!("{}{path}", origin.path().trim_end_matches('/')));
    url.set_query(query);
    url
}

/// A page's text, decoded as a browser would without HTTP headers: by its BOM,
/// then a `<meta>` charset in the first 1024 bytes, else as UTF-8 with invalid
/// bytes replaced.
pub fn decode_html(bytes: &[u8]) -> String {
    let (encoding, body) = match encoding_rs::Encoding::for_bom(bytes) {
        Some((encoding, bom)) => (encoding, &bytes[bom..]),
        None => (
            meta_charset(&bytes[..bytes.len().min(1024)]).unwrap_or(encoding_rs::UTF_8),
            bytes,
        ),
    };
    encoding.decode_without_bom_handling(body).0.into_owned()
}

fn meta_charset(head: &[u8]) -> Option<&'static encoding_rs::Encoding> {
    let mut i = 0;
    while i < head.len() {
        let rest = &head[i..];
        if rest.starts_with(b"<!--") {
            i += rest
                .windows(3)
                .position(|w| w == b"-->")
                .map_or(rest.len(), |end| end + 3);
        } else if rest.len() > 5
            && rest[..5].eq_ignore_ascii_case(b"<meta")
            && (rest[5].is_ascii_whitespace() || rest[5] == b'/')
        {
            let (attrs, end) = attributes(&rest[5..]);
            i += 5 + end;
            if let Some(encoding) = charset_of(&attrs) {
                return Some(encoding);
            }
        } else {
            i += 1;
        }
    }
    None
}

/// The lowercased attributes of a tag, and the bytes read up to its `>`.
fn attributes(tag: &[u8]) -> (Vec<(String, String)>, usize) {
    let (mut attrs, end) = raw_attributes(tag);
    for (_, value) in &mut attrs {
        value.make_ascii_lowercase();
    }
    (attrs, end)
}

/// The attributes of a tag, names lowercased, and the bytes read up to its `>`.
fn raw_attributes(tag: &[u8]) -> (Vec<(String, String)>, usize) {
    let mut attrs = Vec::new();
    let mut i = 0;
    let until = |i: usize, stop: &dyn Fn(u8) -> bool| {
        tag[i..]
            .iter()
            .position(|&b| stop(b))
            .map_or(tag.len(), |n| i + n)
    };
    loop {
        i = until(i, &|b| !b.is_ascii_whitespace() && b != b'/');
        if i >= tag.len() || tag[i] == b'>' {
            return (attrs, (i + 1).min(tag.len()));
        }
        let end = until(i, &|b| {
            b.is_ascii_whitespace() || matches!(b, b'=' | b'>' | b'/')
        });
        let name = String::from_utf8_lossy(&tag[i..end]).to_ascii_lowercase();
        i = until(end, &|b| !b.is_ascii_whitespace());
        let mut value = String::new();
        if tag.get(i) == Some(&b'=') {
            i = until(i + 1, &|b| !b.is_ascii_whitespace());
            let (start, stop) = match tag.get(i) {
                Some(&q @ (b'"' | b'\'')) => (i + 1, until(i + 1, &|b| b == q)),
                _ => (i, until(i, &|b| b.is_ascii_whitespace() || b == b'>')),
            };
            value = String::from_utf8_lossy(&tag[start..stop]).into_owned();
            i = if start > i {
                (stop + 1).min(tag.len())
            } else {
                stop
            };
        }
        attrs.push((name, value));
    }
}

/// The URLs of the page's `<link rel=stylesheet>`, resolved against `base`.
/// None when the page can `@import`: an import can fetch the same URL.
fn stylesheet_links(html: &str, base: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    let lower = html.to_ascii_lowercase();
    let Ok(base) = url::Url::parse(base) else {
        return out;
    };
    if lower.contains("@import") {
        return out;
    }
    for (at, _) in lower.match_indices("<link") {
        let tag = &html.as_bytes()[at + "<link".len()..];
        if !tag.first().is_some_and(|b| b.is_ascii_whitespace()) {
            continue;
        }
        let (attrs, _) = raw_attributes(tag);
        let get = |name: &str| attrs.iter().find(|(n, _)| n == name).map(|(_, v)| v);
        let stylesheet = get("rel").is_some_and(|rel| {
            rel.split_ascii_whitespace()
                .any(|r| r.eq_ignore_ascii_case("stylesheet"))
        });
        if stylesheet && let Some(url) = get("href").and_then(|href| base.join(href).ok()) {
            out.insert(url.to_string());
        }
    }
    out
}

fn charset_of(attrs: &[(String, String)]) -> Option<&'static encoding_rs::Encoding> {
    let get = |name: &str| {
        attrs
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    };
    let label = match get("charset") {
        Some(charset) => charset,
        None if get("http-equiv") == Some("content-type") => charset_in_content(get("content")?)?,
        None => return None,
    };
    let encoding = encoding_rs::Encoding::for_label(label.trim().as_bytes())?;
    Some(if encoding == encoding_rs::X_USER_DEFINED {
        encoding_rs::WINDOWS_1252
    } else {
        encoding.output_encoding()
    })
}

fn charset_in_content(content: &str) -> Option<&str> {
    let rest = &content[content.find("charset")? + "charset".len()..];
    let rest = rest.trim_start().strip_prefix('=')?.trim_start();
    match rest.chars().next()? {
        q @ ('"' | '\'') => rest[1..].split(q).next().filter(|_| rest[1..].contains(q)),
        _ => rest.split([';', ' ', '\t', '\n', '\r']).next(),
    }
}

/// Chrome's user-agent rules where Blitz's differ, parsed once per thread:
/// documents styled at once that share their user-agent sheets share Stylo's
/// cached cascade data for them, and come out styled wrong.
fn chrome_ua() -> UserAgentStylesheet {
    thread_local! {
        static SHEET: UserAgentStylesheet = {
            crate::property::prefs();
            UserAgentStylesheet::parse(include_str!("chrome.css"))
        };
    }
    SHEET.with(UserAgentStylesheet::clone)
}

pub struct Page {
    pub doc: BaseDocument,
    /// HTTP status of the page, for pages served over HTTP.
    pub status: Option<u16>,
    /// `url("<origin>/`, rewritten to `url("/` so both servers compare equal.
    origin_url: Option<String>,
    pub warnings: Vec<String>,
    pub font_warnings: Vec<String>,
    fetched: SharedFetched,
    names: std::sync::OnceLock<Names>,
    stale_names: std::sync::Mutex<Option<Names>>,
    scheme: ColorScheme,
    size: Option<Size>,
    focused: Option<NodeId>,
    focus_within: Option<bool>,
    has_scopes: [Option<Vec<HasScope>>; STATES.len()],
    /// Every media condition of the page, as a sheet of empty `@media` rules.
    media: Option<Option<style::stylesheets::Stylesheet>>,
    pub(crate) focus_memo: HashMap<u64, crate::checks::FocusMemo>,
    clock: f64,
    containers_checked: bool,
    pub(crate) containers: Option<crate::container::Setup>,
    ratios_checked: bool,
    pub(crate) ratios: Option<crate::ratio::Ratios>,
}

fn container_units_in_style_attributes(doc: &mut BaseDocument) {
    let style = blitz_dom::local_name!("style");
    let mut rewritten = Vec::new();
    let mut stack = vec![doc.root_node().id];
    while let Some(id) = stack.pop() {
        let Some(node) = doc.get_node(id) else {
            continue;
        };
        stack.extend(node.children.iter().copied());
        if let Some(css) = node.attr(style.clone())
            && let Some(css) = crate::container::units(css)
        {
            rewritten.push((id, css));
        }
    }
    if rewritten.is_empty() {
        return;
    }
    let qual = blitz_dom::QualName::new(None, blitz_dom::Namespace::from(""), style);
    let mut mutator = doc.mutate();
    for (id, css) in rewritten {
        mutator.set_attribute(id, qual.clone(), &css);
    }
}

/// Gives each stylesheet link that loaded empty its stylesheet from the
/// process-wide cache, sharing the parsed rules under its own lock and media.
fn attach_shared(
    doc: &mut BaseDocument,
    shared: &HashMap<String, ServoArc<style::stylesheets::StylesheetContents>>,
) {
    use blitz_dom::node::SpecialElementData;
    use style::stylesheets::{DocumentStyleSheet, Stylesheet};
    if shared.is_empty() {
        return;
    }
    doc.handle_messages();
    let mut sheets = Vec::new();
    let mut stack = vec![doc.root_node().id];
    while let Some(id) = stack.pop() {
        let Some(node) = doc.get_node(id) else {
            continue;
        };
        stack.extend(node.children.iter().copied());
        let Some(SpecialElementData::Stylesheet(empty)) =
            node.element_data().map(|d| &d.special_data)
        else {
            continue;
        };
        let lock = &empty.0.shared_lock;
        let url = empty.0.contents.read_with(&lock.read()).url_data.clone();
        if let Some(contents) = shared.get(url.as_str()) {
            let sheet = Stylesheet {
                contents: lock.wrap(contents.clone()),
                shared_lock: lock.clone(),
                media: empty.0.media.clone(),
                disabled: std::sync::atomic::AtomicBool::new(false),
            };
            sheets.push((id, DocumentStyleSheet(ServoArc::new(sheet))));
        }
    }
    for (id, sheet) in sheets {
        doc.add_stylesheet_for_node(sheet, id);
    }
}

struct Names {
    fingerprint: u64,
    map: HashMap<NodeId, (String, String)>,
}

fn name_cache() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("CSSDIFF_NO_NAME_CACHE").is_none())
}

/// Everything `walk` reads for keys and labels: tree order, tags, `id`,
/// `class` and the `::before`/`::after` nodes.
fn name_fingerprint(doc: &BaseDocument) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::hash::DefaultHasher::new();
    let mut stack = vec![doc.root_node().id];
    while let Some(id) = stack.pop() {
        let Some(node) = doc.get_node(id) else {
            continue;
        };
        let Some(data) = node.element_data() else {
            if id == doc.root_node().id {
                stack.extend(node.children.iter().rev());
            }
            continue;
        };
        (id, node.parent, node.before(), node.after()).hash(&mut hasher);
        data.name.local.hash(&mut hasher);
        node.attr(blitz_dom::local_name!("id")).hash(&mut hasher);
        attr(node, "class").hash(&mut hasher);
        stack.extend(node.children.iter().rev());
    }
    hasher.finish()
}

pub(crate) type Styles = [Option<ServoArc<ComputedValues>>; 3];

/// Whether two elements' styles hold the same values.
pub(crate) fn same_styles(a: &Styles, b: &Styles) -> bool {
    a.iter().zip(b).all(|(a, b)| match (a, b) {
        (Some(a), Some(b)) => ServoArc::ptr_eq(a, b) || same_values(a, b),
        (None, None) => true,
        _ => false,
    })
}

fn same_values(a: &ComputedValues, b: &ComputedValues) -> bool {
    a.get_background() == b.get_background()
        && a.get_border() == b.get_border()
        && a.get_box() == b.get_box()
        && a.get_column() == b.get_column()
        && a.get_counters() == b.get_counters()
        && a.get_effects() == b.get_effects()
        && a.get_font() == b.get_font()
        && a.get_inherited_box() == b.get_inherited_box()
        && a.get_inherited_svg() == b.get_inherited_svg()
        && a.get_inherited_table() == b.get_inherited_table()
        && a.get_inherited_text() == b.get_inherited_text()
        && a.get_inherited_ui() == b.get_inherited_ui()
        && a.get_list() == b.get_list()
        && a.get_margin() == b.get_margin()
        && a.get_outline() == b.get_outline()
        && a.get_padding() == b.get_padding()
        && a.get_position() == b.get_position()
        && a.get_svg() == b.get_svg()
        && a.get_table() == b.get_table()
        && a.get_text() == b.get_text()
        && a.get_ui() == b.get_ui()
        && a.custom_properties() == b.custom_properties()
        && a.attribute_references == b.attribute_references
        && a.effective_zoom == b.effective_zoom
        && a.flags == b.flags
        && a.writing_mode == b.writing_mode
}

/// An element whose `:has()` reads a state (`None`: one that cannot be found,
/// so any change counts) and the scope its change restyles.
type HasScope = (Option<NodeId>, NodeId);

fn styles_of(node: &Node) -> Option<Styles> {
    use style::selector_parser::PseudoElement;
    let data = node.element_data()?;
    let stylo = data.stylo_element_data.get()?;
    let styles = &stylo.styles;
    Some([
        styles.get_primary().cloned(),
        styles.pseudos.get(&PseudoElement::Before).cloned(),
        styles.pseudos.get(&PseudoElement::After).cloned(),
    ])
}

/// An element (or one of its `::before`/`::after` pseudo-elements) that has styles.
pub struct Entry {
    /// Structural path (`/html[1]/body[1]/div[2]`), used to pair elements across
    /// the two versions so that renamed classes still line up.
    pub key: String,
    /// Human-readable path with ids and classes.
    pub label: String,
    /// Selector from the nearest element with an id or test id, so that
    /// edits elsewhere in the page leave it unchanged.
    pub anchor: String,
    pub node: NodeId,
}

impl Page {
    /// Load the page at `relative` (a file path or a route) from `source`.
    /// `fonts` replaces the default font context, which holds no fonts.
    pub fn load(source: &Source, relative: &Path, fonts: Option<&FontContext>) -> Result<Page> {
        Self::load_as(source, relative, fonts, Device::Desktop)
    }

    pub fn load_as(
        source: &Source,
        relative: &Path,
        fonts: Option<&FontContext>,
        device: Device,
    ) -> Result<Page> {
        let touch = device == Device::Mobile;
        match source {
            Source::Dir { root, base } => Self::load_file(root, base, relative, fonts, touch),
            Source::Http { origin, agent } => {
                Self::load_http(origin, agent, relative, fonts, touch)
            }
        }
    }

    fn load_file(
        root: &Path,
        base: &str,
        relative: &Path,
        fonts: Option<&FontContext>,
        touch: bool,
    ) -> Result<Page> {
        let path = root.join(relative);
        let bytes = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
        let (provider, fetched) = FileNetProvider::new(root.to_path_buf(), base, touch);
        let url_path = Path::new("/").join(path_prefix(base)).join(relative);
        let base_url = url::Url::from_file_path(&url_path)
            .map_err(|()| anyhow!("{} has no file URL", url_path.display()))?;
        let page = Self::parse(
            &decode_html(&bytes),
            base_url.into(),
            Arc::new(provider),
            fetched,
            fonts,
            None,
            None,
        );
        page.require_stylesheets(&path.display().to_string())?;
        Ok(page)
    }

    fn load_http(
        origin: &url::Url,
        agent: &ureq::Agent,
        route: &Path,
        fonts: Option<&FontContext>,
        touch: bool,
    ) -> Result<Page> {
        let url = route_url(origin, &route.to_string_lossy());
        let (status, body, final_url) =
            net::get(agent, url.as_str()).map_err(anyhow::Error::msg)?;
        let (provider, fetched) = HttpNetProvider::new(agent.clone(), touch);
        let page = Self::parse(
            &decode_html(&body),
            final_url,
            Arc::new(provider),
            fetched,
            fonts,
            Some(status),
            Some(format!("url(\"{}/", origin.origin().ascii_serialization())),
        );
        page.require_stylesheets(url.as_str())?;
        Ok(page)
    }

    /// A page whose linked stylesheets all failed would compare as unstyled.
    fn require_stylesheets(&self, page: &str) -> Result<()> {
        let fetched = self.fetched.lock().unwrap();
        if fetched.stylesheets.is_empty() && !fetched.stylesheet_warnings.is_empty() {
            bail!(
                "{page} loaded none of its stylesheets: {}",
                fetched.stylesheet_warnings.join("; ")
            );
        }
        Ok(())
    }

    fn parse(
        html: &str,
        base_url: String,
        provider: Arc<dyn blitz_traits::net::NetProvider>,
        fetched: SharedFetched,
        fonts: Option<&FontContext>,
        status: Option<u16>,
        origin_url: Option<String>,
    ) -> Page {
        let touch = {
            let mut fetched = fetched.lock().unwrap();
            fetched.links = stylesheet_links(html, &base_url);
            fetched.touch
        };
        let config = DocumentConfig {
            base_url: Some(base_url),
            net_provider: Some(provider),
            font_ctx: fonts.cloned(),
            ua_stylesheets: vec![UserAgentStylesheet::default_sheet(), chrome_ua()],
            // Incremental relayout keeps stale lines across a viewport change.
            incremental: Some(false),
            ..Default::default()
        };
        let mut doc = HtmlDocument::from_html(
            &lang::rewrite_style_elements(html, |css| net::rewrite_css(css, touch)),
            config,
        )
        .into_inner();
        lang::tag(&mut doc);
        container_units_in_style_attributes(&mut doc);
        let shared = std::mem::take(&mut fetched.lock().unwrap().shared);
        attach_shared(&mut doc, &shared);
        Page {
            doc,
            status,
            origin_url,
            warnings: Vec::new(),
            font_warnings: Vec::new(),
            fetched,
            names: std::sync::OnceLock::new(),
            stale_names: std::sync::Mutex::new(None),
            scheme: ColorScheme::Light,
            size: None,
            focused: None,
            focus_within: None,
            has_scopes: Default::default(),
            media: None,
            focus_memo: HashMap::new(),
            clock: 0.0,
            containers_checked: false,
            containers: None,
            ratios_checked: false,
            ratios: None,
        }
    }

    pub fn resolve_at(&mut self, size: Size) {
        self.size = Some(size);
        self.doc
            .set_viewport(Viewport::new(size.width, size.height, 1.0, self.scheme));
        crate::ratio::reset(self, size);
        self.relayout();
        if !self.containers_checked {
            self.containers_checked = true;
            self.containers = crate::container::setup(self);
        }
        crate::container::settle(self);
        if !self.ratios_checked {
            self.ratios_checked = true;
            self.ratios = crate::ratio::setup(self);
            crate::ratio::reset(self, size);
        }
        if crate::ratio::settle(self) {
            crate::container::settle(self);
        }
        if crate::lines::size_fields(self) {
            self.settle(|doc, now| {
                doc.resolve_frame(Timestamp::from_duration(Duration::from_secs_f64(now)))
            });
        }
        self.forget_names();
        let mut fetched = self.fetched.lock().unwrap();
        self.warnings.append(&mut fetched.stylesheet_warnings);
        self.font_warnings.append(&mut fetched.font_warnings);
    }

    pub(crate) fn relayout(&mut self) {
        self.settle(|doc, now| {
            doc.resolve_frame(Timestamp::from_duration(Duration::from_secs_f64(now)))
        });
    }

    /// Elements styled by a container query that could not be evaluated or settle.
    pub(crate) fn container_issues(&self) -> &[crate::container::Issue] {
        self.containers
            .as_ref()
            .map_or(&[], |s| s.issues.as_slice())
    }

    pub fn size(&self) -> Option<Size> {
        self.size
    }

    /// `prefers-color-scheme: dark`, from the next `resolve_at` on.
    pub fn set_dark(&mut self, dark: bool) {
        self.scheme = if dark {
            ColorScheme::Dark
        } else {
            ColorScheme::Light
        };
    }

    pub fn restyle(&mut self) {
        if let Some(size) = self.size {
            self.resolve_at(size);
        }
    }

    /// Restyle at the same viewport, laying out again only what the restyle
    /// damaged: a colour change keeps the layout.
    pub fn restyle_damaged(&mut self) {
        self.doc.set_incremental_layout(true);
        self.restyle();
        self.doc.set_incremental_layout(false);
    }

    pub fn set_root_attr(&mut self, name: &str, value: Option<&str>) {
        let Some(root) = self.doc.try_root_element().map(|n| n.id) else {
            return;
        };
        let qual = blitz_dom::QualName::new(
            None,
            blitz_dom::Namespace::from(""),
            blitz_dom::LocalName::from(name),
        );
        let mut mutator = self.doc.mutate();
        match value {
            Some(v) => mutator.set_attribute(root, qual, v),
            None => mutator.clear_attribute(root, qual),
        }
    }

    pub fn root_attr(&self, name: &str) -> Option<String> {
        self.doc.try_root_element().and_then(|n| {
            n.element_data()?
                .attrs()
                .iter()
                .find(|a| &*a.name.local == name)
                .map(|a| a.value.to_string())
        })
    }

    pub fn add_ua_sheet(&mut self, css: &str) -> UserAgentStylesheet {
        let sheet = UserAgentStylesheet::parse(css);
        self.doc.add_user_agent_stylesheet(sheet.clone());
        sheet
    }

    pub fn remove_ua_sheet(&mut self, sheet: &UserAgentStylesheet) {
        self.doc.remove_user_agent_stylesheet(sheet);
    }

    /// Every stylesheet's source: loaded files, `<style>` and `style=""`.
    pub fn css_sources(&self) -> Vec<(String, Option<NodeId>)> {
        let mut out: Vec<(String, Option<NodeId>)> = self
            .fetched
            .lock()
            .unwrap()
            .stylesheets
            .iter()
            .map(|css| (css.clone(), None))
            .collect();
        let mut stack = vec![self.doc.root_node().id];
        while let Some(id) = stack.pop() {
            let Some(node) = self.doc.get_node(id) else {
                continue;
            };
            stack.extend(node.children.iter().copied());
            let Some(data) = node.element_data() else {
                continue;
            };
            if &*data.name.local == "style" {
                out.push((node.text_content(), None));
            }
            if let Some(style) = node.attr(blitz_dom::local_name!("style")) {
                out.push((style.to_string(), Some(id)));
            }
        }
        out
    }

    /// Set (or clear) `state` on every element at once, then restyle.
    pub fn force_state(&mut self, state: State, on: bool) {
        self.set_flags(state.flags(), on);
        self.relayout();
        crate::container::settle(self);
        self.forget_names();
    }

    /// Focus `target` alone, as the keyboard would, and restyle without layout.
    pub(crate) fn focus_only(&mut self, target: Option<NodeId>) {
        let qual = blitz_dom::QualName::new(
            None,
            blitz_dom::Namespace::from(""),
            blitz_dom::LocalName::from(crate::emulate::FOCUS_WITHIN),
        );
        let within = match self.focus_within {
            Some(within) => within,
            None => {
                let within = self
                    .css_sources()
                    .iter()
                    .any(|(css, _)| css.contains(crate::emulate::FOCUS_WITHIN));
                if within {
                    let ids = self.elements();
                    let mut mutator = self.doc.mutate();
                    for id in ids {
                        mutator.set_attribute(id, qual.clone(), "off");
                    }
                }
                self.focus_within = Some(within);
                within
            }
        };
        let (old, new) = if within {
            (self.ancestors(self.focused), self.ancestors(target))
        } else {
            (Vec::new(), Vec::new())
        };
        // Toggled by hand: the mutator restyles the subtree of the node and of
        // its parent. Stylo only sees a change to an attribute the element had.
        let toggles = old
            .iter()
            .filter(|id| !new.contains(id))
            .map(|&id| (id, false))
            .chain(
                new.iter()
                    .filter(|id| !old.contains(id))
                    .map(|&id| (id, true)),
            );
        for (id, on) in toggles {
            self.doc.snapshot_node(id, &qual.local);
            let Some(node) = self.doc.get_node_mut(id) else {
                continue;
            };
            if let Some(data) = node.element_data_mut() {
                data.attrs.set(qual.clone(), if on { "on" } else { "off" });
            }
            node.mark_ancestors_dirty();
        }
        let focus = stylo_dom::ElementState::FOCUS;
        for (id, on) in [(self.focused, false), (target, true)] {
            if let Some(id) = id {
                self.doc.snapshot_node_and(id, focus, |node| {
                    if let Some(data) = node.element_data_mut() {
                        data.element_state.set(focus, on);
                    }
                    node.mark_ancestors_dirty();
                });
            }
        }
        let moved: Vec<NodeId> = [self.focused, target].into_iter().flatten().collect();
        self.focused = target;
        self.restyle_for_has(stylo_dom::ElementState::FOCUS, Some(&moved));
        self.settle(|doc, now| doc.resolve_stylist(now));
    }

    pub(crate) fn clock(&self) -> f64 {
        self.clock
    }

    pub(crate) fn advance_clock(&mut self, by: f64) {
        self.clock += by;
    }

    pub(crate) fn dark(&self) -> bool {
        self.scheme == ColorScheme::Dark
    }

    /// What every `@media` condition of the page evaluates to at the current
    /// viewport, or `None` when one can come from outside the page's CSS.
    pub(crate) fn media_results(&mut self) -> Option<Vec<bool>> {
        use style::stylesheets::CssRule;
        if self.media.is_none() {
            self.media = Some(self.parse_media());
        }
        let Some(Some(sheet)) = &self.media else {
            return None;
        };
        let device = self.doc.stylist_device();
        let guard = sheet.shared_lock.read();
        Some(
            sheet
                .contents
                .read_with(&guard)
                .rules(&guard)
                .iter()
                .filter_map(|rule| match rule {
                    CssRule::Media(rule) => Some(rule.media_queries.read_with(&guard).evaluate(
                        device,
                        style::context::QuirksMode::NoQuirks,
                        &mut style::stylesheets::CustomMediaEvaluator::none(),
                    )),
                    _ => None,
                })
                .collect(),
        )
    }

    fn parse_media(&self) -> Option<style::stylesheets::Stylesheet> {
        use style::stylesheets::{AllowImportRules, Origin, Stylesheet, UrlExtraData};
        let mut css = String::new();
        for (source, _) in self.css_sources() {
            let source = crate::layout::strip_comments(&source);
            let lower = source.to_ascii_lowercase();
            if lower.contains("@import") || lower.contains("@custom-media") {
                return None;
            }
            for (at, _) in lower.match_indices("@media") {
                let prelude = &source[at + "@media".len()..];
                let end = prelude.find(['{', ';'])?;
                css.push_str(&format!("@media {} {{}}\n", &prelude[..end]));
            }
        }
        for id in self.elements() {
            let node = self.doc.get_node(id)?;
            if let Some(media) = node.attr(blitz_dom::local_name!("media")) {
                css.push_str(&format!("@media {media} {{}}\n"));
            }
        }
        let lock = style::shared_lock::SharedRwLock::new();
        let url = UrlExtraData::from(url::Url::parse("about:blank").ok()?);
        Some(Stylesheet::from_str(
            &css,
            url,
            Origin::Author,
            ServoArc::new(lock.wrap(style::media_queries::MediaList::empty())),
            lock,
            None,
            None,
            style::context::QuirksMode::NoQuirks,
            AllowImportRules::No,
        ))
    }

    /// A hash of every element's attributes, in tree order.
    pub(crate) fn attributes_fingerprint(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::hash::DefaultHasher::new();
        for id in self.elements() {
            let Some(data) = self.doc.get_node(id).and_then(|n| n.element_data()) else {
                continue;
            };
            id.hash(&mut hasher);
            for attr in data.attrs().iter() {
                (&*attr.name.local, &*attr.name.ns, &*attr.value).hash(&mut hasher);
            }
        }
        hasher.finish()
    }

    /// Resolve, then move the animation clock far ahead until transitions
    /// and animations end: a page as it looks once left alone.
    fn settle(&mut self, resolve: impl Fn(&mut BaseDocument, f64)) {
        resolve(&mut self.doc, self.clock);
        for _ in 0..2 {
            if !self.doc.is_animating() {
                break;
            }
            self.clock += 1e6;
            resolve(&mut self.doc, self.clock);
        }
    }

    fn ancestors(&self, node: Option<NodeId>) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut current = node
            .and_then(|id| self.doc.get_node(id))
            .and_then(|n| n.parent);
        while let Some(id) = current {
            let Some(node) = self.doc.get_node(id) else {
                break;
            };
            if node.is_element() {
                out.push(id);
            }
            current = node.parent;
        }
        out
    }

    /// Every element's primary, `::before` and `::after` styles. A restyle
    /// replaces the handle of each element it touches.
    pub(crate) fn styles(&self) -> Vec<(NodeId, Styles)> {
        let mut out = Vec::new();
        let mut stack = vec![self.doc.root_node().id];
        while let Some(id) = stack.pop() {
            let Some(node) = self.doc.get_node(id) else {
                continue;
            };
            stack.extend(node.children.iter().copied());
            if let Some(styles) = styles_of(node) {
                out.push((id, styles));
            }
        }
        out
    }

    /// Whether `node` still has the styles of `before`, compared by handle.
    pub(crate) fn unchanged(&self, node: NodeId, before: &Styles) -> bool {
        use style::selector_parser::PseudoElement;
        let Some(data) = self.doc.get_node(node).and_then(|n| n.element_data()) else {
            return false;
        };
        let Some(stylo) = data.stylo_element_data.get() else {
            return false;
        };
        let styles = &stylo.styles;
        let same =
            |a: Option<&ServoArc<ComputedValues>>, b: &Option<ServoArc<ComputedValues>>| match (
                a, b,
            ) {
                (Some(a), Some(b)) => ServoArc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            };
        same(styles.get_primary(), &before[0])
            && same(styles.pseudos.get(&PseudoElement::Before), &before[1])
            && same(styles.pseudos.get(&PseudoElement::After), &before[2])
    }

    pub(crate) fn styles_of(&self, node: NodeId) -> Option<Styles> {
        styles_of(self.doc.get_node(node)?)
    }

    fn elements(&self) -> Vec<NodeId> {
        let mut ids = Vec::new();
        let mut stack = vec![self.doc.root_node().id];
        while let Some(id) = stack.pop() {
            let Some(node) = self.doc.get_node(id) else {
                continue;
            };
            if node.is_element() {
                ids.push(id);
            }
            stack.extend(node.children.iter().copied());
        }
        ids
    }

    pub(crate) fn set_flags(&mut self, flags: stylo_dom::ElementState, on: bool) {
        for id in self.elements() {
            self.doc.snapshot_node_and(id, flags, |node| {
                if let Some(data) = node.element_data_mut() {
                    data.element_state.set(flags, on);
                }
                node.mark_ancestors_dirty();
            });
        }
        self.restyle_for_has(flags, None);
    }

    /// Stylo leaves `:has()` invalidation to the embedder and Blitz does none,
    /// so a state change restyles the parent of every element whose `:has()`
    /// reads that state, with its subtree: the subject is that element, below
    /// or beside it. A `:has()` reading only other states matches as before.
    /// With `moved`, only the elements whose state changed can flip a `:has()`.
    fn restyle_for_has(&mut self, flags: stylo_dom::ElementState, moved: Option<&[NodeId]>) {
        use stylo_dom::ElementState as S;
        let reach = moved.map(|nodes| {
            let mut reach = HashSet::new();
            for &node in nodes {
                self.has_reach(node, &mut reach);
            }
            reach
        });
        for (i, state) in [S::HOVER, S::FOCUS, S::ACTIVE].into_iter().enumerate() {
            if !flags.intersects(state) {
                continue;
            }
            let scopes = match self.has_scopes[i].take() {
                Some(scopes) => scopes,
                None => self.has_scopes(&[STATES[i]]),
            };
            for &(anchor, scope) in &scopes {
                if let (Some(reach), Some(anchor)) = (&reach, anchor)
                    && !reach.contains(&anchor)
                {
                    continue;
                }
                if let Some(node) = self.doc.get_node_mut(scope) {
                    node.set_restyle_hint(
                        style::invalidation::element::restyle_hints::RestyleHint::restyle_subtree(),
                    );
                }
            }
            self.has_scopes[i] = Some(scopes);
        }
    }

    /// The elements whose `:has()` sees `node`: its ancestors, and the earlier
    /// siblings of it and of each ancestor.
    fn has_reach(&self, node: NodeId, out: &mut HashSet<NodeId>) {
        let mut current = node;
        while let Some(parent) = self.doc.get_node(current).and_then(|n| n.parent) {
            let Some(p) = self.doc.get_node(parent) else {
                break;
            };
            out.extend(p.children.iter().copied().take_while(|&c| c != current));
            out.insert(parent);
            current = parent;
        }
    }

    fn has_scopes(&self, states: &[&str]) -> Vec<HasScope> {
        let root = || {
            self.doc
                .try_root_element()
                .map(|n| (None, n.id))
                .into_iter()
                .collect()
        };
        let mut out = Vec::new();
        for (css, _) in self.css_sources() {
            if !has_on(&css, states) {
                continue;
            }
            for prelude in nested_selectors(&css) {
                for selector in split_top_level(&prelude, ',') {
                    if !has_on(selector, states) {
                        continue;
                    }
                    let Some(anchor) = has_anchor(selector) else {
                        continue;
                    };
                    let Some(anchor) = anchor else {
                        return root();
                    };
                    let Ok(nodes) = self.doc.query_selector_all(&anchor) else {
                        return root();
                    };
                    out.extend(
                        nodes
                            .into_iter()
                            .filter_map(|id| Some((Some(id), self.doc.get_node(id)?.parent?))),
                    );
                }
            }
        }
        out.sort();
        out.dedup();
        out
    }

    /// `(key, label)` of every entry. A restyle can add or drop pseudo-elements,
    /// so the names are kept only while their inputs fingerprint the same.
    pub fn names(&self) -> &HashMap<NodeId, (String, String)> {
        &self
            .names
            .get_or_init(|| {
                let fingerprint = name_fingerprint(&self.doc);
                let stale = self.stale_names.lock().unwrap().take();
                if let Some(stale) = stale.filter(|s| s.fingerprint == fingerprint && name_cache())
                {
                    return stale;
                }
                let mut entries = Vec::new();
                walk(
                    &self.doc,
                    self.doc.root_node(),
                    ["", "", ""],
                    false,
                    &mut entries,
                );
                Names {
                    fingerprint,
                    map: entries
                        .into_iter()
                        .map(|e| (e.node, (e.key, e.label)))
                        .collect(),
                }
            })
            .map
    }

    fn forget_names(&mut self) {
        if let Some(names) = self.names.take() {
            *self.stale_names.get_mut().unwrap() = Some(names);
        }
    }

    pub fn entries(&self) -> Vec<Entry> {
        let mut out = Vec::new();
        walk(
            &self.doc,
            self.doc.root_node(),
            ["", "", ""],
            true,
            &mut out,
        );
        out
    }

    /// The node's computed values. Elements inside a `display: none` subtree are
    /// skipped by the style traversal, so theirs are computed on demand.
    pub fn computed(&self, node: NodeId) -> Option<ServoArc<ComputedValues>> {
        match self.doc.get_node(node)?.primary_styles() {
            Some(styles) => Some(ServoArc::clone(&styles)),
            None => self.doc.resolve_undisplayed_style(node),
        }
    }

    /// The value `getComputedStyle()` would return, using layout for used values.
    pub fn used(&self, node: NodeId, property: Property) -> String {
        self.strip_origin(self.doc.resolved_style_value(node, property.name))
    }

    pub fn strip_origin(&self, value: String) -> String {
        match &self.origin_url {
            Some(prefix) if value.contains(prefix.as_str()) => {
                value.replace(prefix.as_str(), "url(\"/")
            }
            _ => value,
        }
    }
}

const TEST_IDS: [&str; 5] = [
    "data-testid",
    "data-test-id",
    "data-test",
    "data-cy",
    "data-qa",
];

fn attr<'a>(node: &'a Node, name: &str) -> Option<&'a str> {
    node.element_data()?
        .attrs()
        .iter()
        .find(|a| &*a.name.local == name)
        .map(|a| a.value.as_ref())
        .filter(|v: &&str| !v.is_empty())
}

fn classes(node: &Node) -> impl Iterator<Item = &str> {
    attr(node, "class")
        .into_iter()
        .flat_map(str::split_ascii_whitespace)
}

/// Tag, hash-free classes and role: what tells an element from its siblings.
fn signature(node: &Node, tag: &str, hashes: &crate::hashes::Hashes) -> String {
    let mut out = tag.to_string();
    for c in classes(node) {
        if let Some(c) = hashes.class(c) {
            out.push('.');
            out.push_str(&c);
        }
    }
    if let Some(role) = attr(node, "role") {
        out.push_str(&format!("[role={role}]"));
    }
    out
}

/// `[key, label, anchor]` of `parent`; anchors are left empty unless `anchors`.
fn walk(
    doc: &BaseDocument,
    parent: &Node,
    [key, label, anchor]: [&str; 3],
    anchors: bool,
    out: &mut Vec<Entry>,
) {
    let hashes = crate::hashes::Hashes::defaults();
    let children: Vec<(&Node, &str)> = parent
        .children
        .iter()
        .filter_map(|&id| doc.get_node(id))
        .filter_map(|child| Some((child, &*child.element_data()?.name.local)))
        .collect();
    let signatures: Vec<String> = if anchors {
        children
            .iter()
            .map(|&(child, tag)| signature(child, tag, hashes))
            .collect()
    } else {
        Vec::new()
    };
    let mut seen: Vec<(&str, usize)> = Vec::new();
    for (position, &(child, tag)) in children.iter().enumerate() {
        let index = match seen.iter_mut().find(|(t, _)| *t == tag) {
            Some((_, n)) => {
                *n += 1;
                *n
            }
            None => {
                seen.push((tag, 1));
                1
            }
        };
        let child_key = format!("{key}/{tag}[{index}]");
        let mut step = tag.to_string();
        if let Some(id) = child.attr(blitz_dom::local_name!("id")) {
            step.push('#');
            step.push_str(id);
        }
        for c in classes(child) {
            step.push('.');
            step.push_str(c);
        }
        if index > 1 {
            step.push_str(&format!("[{index}]"));
        }
        let child_label = if label.is_empty() {
            step
        } else {
            format!("{label} > {step}")
        };
        let child_anchor = if !anchors {
            String::new()
        } else if let Some(id) = attr(child, "id") {
            format!("{tag}#{id}")
        } else if let Some((name, value)) =
            TEST_IDS.iter().find_map(|n| attr(child, n).map(|v| (n, v)))
        {
            format!("{tag}[{name}={value:?}]")
        } else {
            let mut step = tag.to_string();
            for c in classes(child) {
                step.push('.');
                step.push_str(c);
            }
            if let Some(role) = attr(child, "role") {
                step.push_str(&format!("[role={role}]"));
            }
            if signatures[..position].contains(&signatures[position]) {
                step.push_str(&format!(":nth-of-type({index})"));
            }
            if anchor.is_empty() {
                step
            } else {
                format!("{anchor} > {step}")
            }
        };
        let pseudos =
            [("::before", child.before()), ("::after", child.after())].map(|(pseudo, id)| {
                id.map(|node| Entry {
                    key: format!("{child_key}{pseudo}"),
                    label: format!("{child_label}{pseudo}"),
                    anchor: if anchors {
                        format!("{child_anchor}{pseudo}")
                    } else {
                        String::new()
                    },
                    node,
                })
            });
        let at = out.len();
        out.push(Entry {
            key: child_key,
            label: child_label,
            anchor: child_anchor,
            node: child.id,
        });
        out.extend(pseudos.into_iter().flatten());
        let entry = &mut out[at];
        let names = [
            std::mem::take(&mut entry.key),
            std::mem::take(&mut entry.label),
            std::mem::take(&mut entry.anchor),
        ];
        walk(doc, child, [&names[0], &names[1], &names[2]], anchors, out);
        let [key, label, anchor] = names;
        let entry = &mut out[at];
        (entry.key, entry.label, entry.anchor) = (key, label, anchor);
    }
}

const STATES: [&str; 3] = [":hover", ":focus", ":active"];

/// Whether a `:has()` argument in `css` holds one of `states`.
fn has_on(css: &str, states: &[&str]) -> bool {
    let lower = css.to_ascii_lowercase();
    lower
        .match_indices(":has(")
        .any(|(at, m)| state_in(&lower[at + m.len()..], states))
}

/// Whether the parenthesised argument opening `arg` holds one of `states`.
fn state_in(arg: &str, states: &[&str]) -> bool {
    let end = closing(arg).unwrap_or(arg.len());
    states.iter().any(|s| arg[..end].contains(s))
}

/// The byte index of the `)` closing an argument whose `(` precedes `arg`.
fn closing(arg: &str) -> Option<usize> {
    let mut depth = 1;
    arg.char_indices().find_map(|(i, c)| {
        depth += match c {
            '(' => 1,
            ')' => -1,
            _ => 0,
        };
        (depth == 0).then_some(i)
    })
}

/// The selector list of every style rule, nested ones resolved against
/// their parent: `&` becomes the parent, a selector without `&` its descendant.
fn nested_selectors(css: &str) -> Vec<String> {
    let css = crate::layout::strip_comments(css);
    let mut out = Vec::new();
    let mut open: Vec<Option<String>> = Vec::new();
    let mut start = 0;
    for (i, c) in css.char_indices() {
        match c {
            '{' => {
                let prelude = css[start..i].trim();
                let parent = open.iter().rev().find_map(|p| p.as_ref());
                let resolved = if prelude.starts_with('@') || prelude.is_empty() {
                    parent.cloned()
                } else {
                    Some(match parent {
                        Some(parent) => {
                            let parent = if split_top_level(parent, ',').len() > 1 {
                                format!(":is({parent})")
                            } else {
                                parent.clone()
                            };
                            split_top_level(prelude, ',')
                                .iter()
                                .map(|s| {
                                    let s = s.trim();
                                    if s.contains('&') {
                                        s.replace('&', &parent)
                                    } else {
                                        format!("{parent} {s}")
                                    }
                                })
                                .collect::<Vec<_>>()
                                .join(", ")
                        }
                        None => prelude.to_string(),
                    })
                };
                let style = !prelude.starts_with('@') && !prelude.is_empty();
                open.push(resolved.filter(|_| style));
                start = i + 1;
            }
            '}' => {
                if let Some(Some(selector)) = open.pop() {
                    out.push(selector);
                }
                start = i + 1;
            }
            ';' => start = i + 1,
            _ => {}
        }
    }
    out
}

fn split_top_level(list: &str, at: char) -> Vec<&str> {
    let (mut out, mut depth, mut start) = (Vec::new(), 0, 0);
    for (i, c) in list.char_indices() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            c if c == at && depth == 0 => {
                out.push(&list[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&list[start..]);
    out
}

/// For a selector whose `:has()` reads a state, the elements holding that
/// `:has()`: the selector up to its compound, without any `:has()`. `None`
/// inside when that cannot be told apart from the state itself.
fn has_anchor(selector: &str) -> Option<Option<String>> {
    let lower = selector.to_ascii_lowercase();
    let (at, _) = lower
        .match_indices(":has(")
        .find(|(at, m)| state_in(&lower[at + m.len()..], &STATES))?;
    let depth = lower[..at].matches('(').count() - lower[..at].matches(')').count();
    let after = at + ":has(".len() + closing(&lower[at + 5..])? + 1;
    let end = lower[after..]
        .char_indices()
        .scan(0i32, |depth, (i, c)| {
            *depth += match c {
                '(' | '[' => 1,
                ')' | ']' => -1,
                _ => 0,
            };
            Some((i, c, *depth))
        })
        .find(|&(_, c, d)| d <= 0 && (c.is_whitespace() || "><+~".contains(c)))
        .map_or(lower.len(), |(i, _, _)| after + i);
    let mut prefix = String::new();
    let mut rest = &selector[..end];
    while let Some(i) = rest.to_ascii_lowercase().find(":has(") {
        prefix.push_str(&rest[..i]);
        let tail = &rest[i + 5..];
        rest = &tail[closing(tail).map_or(tail.len(), |c| c + 1)..];
    }
    prefix.push_str(rest);
    let lower = prefix.to_ascii_lowercase();
    let element = lower.find("::").or_else(|| {
        [":before", ":after", ":first-line", ":first-letter"]
            .iter()
            .find_map(|p| lower.strip_suffix(p).map(str::len))
    });
    if let Some(at) = element {
        prefix.truncate(at);
    }
    if depth > 0
        || prefix.contains('&')
        || STATES
            .iter()
            .any(|s| prefix.to_ascii_lowercase().contains(s))
    {
        return Some(None);
    }
    let kept = prefix.trim_end();
    let open = kept.is_empty() || kept.len() < prefix.len() || kept.ends_with(['>', '+', '~']);
    Some(Some(if open {
        format!("{kept} *").trim_start().to_string()
    } else {
        kept.to_string()
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_rules_resolve_against_their_parent() {
        assert_eq!(
            nested_selectors(
                ".f { color: red; &:has(input:focus) > .l { x: 1 } @media (width > 1px) { .h:has(a:hover) { y: 2 } } } .a, .b { & .c {} }"
            ),
            [
                ".f:has(input:focus) > .l",
                ".f .h:has(a:hover)",
                ".f",
                ":is(.a, .b) .c",
                ".a, .b"
            ]
        );
    }

    #[test]
    fn a_state_restyles_only_the_has_that_read_it() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("index.html"),
            "<!doctype html><style>
             .s:active:is(:has(.a:active)) { color: red }
             .f:has(input:focus) .hint { color: red }
             .n { &:has(input:focus) > .l { color: red } }
             .g:has(:focus)::after { content: 'x' }
             </style><div class=s><a class=a href=#x>x</a></div>
             <div class=f><input><p class=hint>h</p></div>
             <div class=n><input><p class=l>l</p></div><div class=g><a href=#g>g</a></div>",
        )
        .unwrap();
        let source = Source::Dir {
            root: dir.path().into(),
            base: String::new(),
        };
        let page = Page::load(&source, Path::new("index.html"), None).unwrap();
        let root = page.doc.try_root_element().unwrap().id;
        let f = page.doc.query_selector(".f").unwrap().unwrap();
        let parent = page.doc.get_node(f).unwrap().parent.unwrap();
        let scopes = |states: &[&str]| -> Vec<NodeId> {
            let mut scopes: Vec<NodeId> = page.has_scopes(states).iter().map(|s| s.1).collect();
            scopes.dedup();
            scopes
        };
        assert_eq!(scopes(&[":focus"]), [parent]);
        assert_eq!(scopes(&[":active"]), [root]);
        assert_eq!(scopes(&STATES), [root]);
    }

    #[test]
    fn pages_share_a_linked_stylesheet_parsed_once() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("kit.css"), "p { color: rgb(1, 2, 3) }").unwrap();
        std::fs::write(dir.path().join("wide.css"), "p { color: rgb(4, 5, 6) }").unwrap();
        let page = |name: &str, html: &str| {
            std::fs::write(dir.path().join(name), html).unwrap();
            let source = Source::Dir {
                root: dir.path().into(),
                base: String::new(),
            };
            let mut page = Page::load(&source, Path::new(name), None).unwrap();
            page.resolve_at(Size {
                width: 600,
                height: 600,
            });
            page
        };
        let color = |page: &Page| {
            let p = page.doc.query_selector("p").unwrap().unwrap();
            page.doc.resolved_style_value(p, "color")
        };
        let contents = |page: &Page| {
            let link = page.doc.query_selector("link").unwrap().unwrap();
            let Some(blitz_dom::node::SpecialElementData::Stylesheet(sheet)) = page
                .doc
                .get_node(link)
                .and_then(|n| n.element_data())
                .map(|d| &d.special_data)
            else {
                panic!("no stylesheet on the link");
            };
            let lock = &sheet.0.shared_lock;
            ServoArc::clone(sheet.0.contents.read_with(&lock.read()))
        };
        let a = page("a.html", "<link rel=stylesheet href=kit.css><p>a</p>");
        let b = page(
            "b.html",
            "<link rel=stylesheet href=kit.css><link rel=stylesheet href=kit.css><p>b</p>",
        );
        assert_eq!(color(&a), "rgb(1, 2, 3)");
        assert_eq!(color(&b), "rgb(1, 2, 3)");
        assert!(ServoArc::ptr_eq(&contents(&a), &contents(&b)));
        let mut c = page(
            "c.html",
            "<link rel=stylesheet href=kit.css><link rel=stylesheet href=wide.css media='(min-width: 700px)'><p>c</p>",
        );
        assert_eq!(color(&c), "rgb(1, 2, 3)");
        c.resolve_at(Size {
            width: 800,
            height: 600,
        });
        assert_eq!(color(&c), "rgb(4, 5, 6)");
        std::fs::write(
            dir.path().join("imports.css"),
            "@import 'kit.css'; p { background: rgb(7, 8, 9) }",
        )
        .unwrap();
        for html in [
            "<link rel=stylesheet href=imports.css><link rel=stylesheet href=kit.css><p>d</p>",
            "<link rel=stylesheet href=kit.css><link rel=stylesheet href=imports.css><p>d</p>",
        ] {
            let d = page("d.html", html);
            assert_eq!(color(&d), "rgb(1, 2, 3)", "{html}");
        }
        let e = page(
            "e.html",
            "<style>@import 'wide.css';</style><link rel=stylesheet href=kit.css><p>e</p>",
        );
        assert_eq!(color(&e), "rgb(1, 2, 3)");
    }

    #[test]
    fn same_values_reads_every_computed_value() {
        assert_eq!(
            std::mem::size_of::<ComputedValues>(),
            232,
            "a Stylo upgrade changed ComputedValues: compare its new fields in same_values"
        );
    }

    #[test]
    fn focus_restyles_only_the_has_it_can_flip() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("index.html"),
            "<!doctype html><style>
             .f:has(input:focus) .hint { color: red }
             .g:has(+ .h a:focus) { color: blue }
             </style><section><div class=f><input><p class=hint>h</p></div></section>
             <section><div class=g><p class=x>x</p></div><div class=h><a href=#h>h</a></div></section>",
        )
        .unwrap();
        let source = Source::Dir {
            root: dir.path().into(),
            base: String::new(),
        };
        let mut page = Page::load(&source, Path::new("index.html"), None).unwrap();
        page.resolve_at(Size {
            width: 800,
            height: 600,
        });
        page.focus_only(None);
        let node = |s: &str| page.doc.query_selector(s).unwrap().unwrap();
        let (input, link, hint, x, g) = (
            node("input"),
            node("a"),
            node(".hint"),
            node(".x"),
            node(".g"),
        );
        let before = page.styles_of(x).unwrap();
        page.focus_only(Some(input));
        assert!(page.unchanged(x, &before), ".g cannot see the input");
        let red = page.doc.resolved_style_value(hint, "color");
        let hint_before = page.styles_of(hint).unwrap();
        page.focus_only(Some(link));
        assert!(!page.unchanged(hint, &hint_before), "the input lost focus");
        assert_ne!(page.doc.resolved_style_value(hint, "color"), red);
        let blue = page.doc.resolved_style_value(g, "color");
        page.focus_only(None);
        assert_ne!(page.doc.resolved_style_value(g, "color"), blue);
    }

    #[test]
    fn has_anchor_is_the_compound_holding_a_stateful_has() {
        let anchor = |s: &str| has_anchor(s).map(|a| a.unwrap_or_else(|| "ROOT".into()));
        assert_eq!(
            anchor(".m details:has(>summary:hover):not(:where(.x *))").as_deref(),
            Some(".m details:not(:where(.x *))")
        );
        assert_eq!(anchor(".f:has(input:focus) .hint").as_deref(), Some(".f"));
        assert_eq!(anchor(".x > :has(a:hover) + p").as_deref(), Some(".x > *"));
        assert_eq!(anchor(":has(a:active)").as_deref(), Some("*"));
        assert_eq!(anchor(".a :HAS(b:Hover)").as_deref(), Some(".a *"));
        assert_eq!(anchor(":is(.a:has(b:hover)) c").as_deref(), Some("ROOT"));
        assert_eq!(anchor(".a:hover:has(b:focus)").as_deref(), Some("ROOT"));
        assert_eq!(anchor(".field:has(> .label + .wrap) > .label"), None);
        assert_eq!(
            anchor(".ig:has(:focus-visible)::after").as_deref(),
            Some(".ig")
        );
        assert_eq!(anchor(".a:has(b:focus):Before").as_deref(), Some(".a"));
        assert_eq!(anchor(":has(b:focus)::after").as_deref(), Some("*"));
        assert_eq!(
            anchor("&:has(input:focus) > .label").as_deref(),
            Some("ROOT")
        );
        assert!(!has_on(".field:has(> .label + .wrap) > .label {}", &STATES));
        assert!(has_on("a{} .f:has(input:is(:focus, [x=on])) b {}", &STATES));
        assert!(has_on(".s:active:is(:has(.m:focus)) {}", &[":focus"]));
        assert!(!has_on(
            ".s:active:is(:has(.a:active)), .t:has(> a:hover) {}",
            &[":focus"]
        ));
    }
}
