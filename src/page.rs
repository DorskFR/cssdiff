use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result};
use blitz_dom::{BaseDocument, DocumentConfig, Node, NodeId, UserAgentStylesheet};
use blitz_html::HtmlDocument;
use blitz_traits::shell::{ColorScheme, Viewport};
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

/// Chrome's user-agent rules where Blitz's differ.
static CHROME_UA: std::sync::LazyLock<UserAgentStylesheet> =
    std::sync::LazyLock::new(|| UserAgentStylesheet::parse(include_str!("chrome.css")));

pub struct Page {
    pub doc: BaseDocument,
    /// HTTP status of the page, for pages served over HTTP.
    pub status: Option<u16>,
    /// `url("<origin>/`, rewritten to `url("/` so both servers compare equal.
    origin_url: Option<String>,
    pub warnings: Vec<String>,
    pub font_warnings: Vec<String>,
    fetched: SharedFetched,
    names: std::sync::OnceLock<HashMap<NodeId, (String, String)>>,
    scheme: ColorScheme,
    size: Option<Size>,
}

/// An element (or one of its `::before`/`::after` pseudo-elements) that has styles.
pub struct Entry {
    /// Structural path (`/html[1]/body[1]/div[2]`), used to pair elements across
    /// the two versions so that renamed classes still line up.
    pub key: String,
    /// Human-readable path with ids and classes.
    pub label: String,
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
        let html = std::fs::read_to_string(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        let url_path: Vec<String> = relative
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        let (provider, fetched) = FileNetProvider::new(root.to_path_buf(), base, touch);
        let base_url = format!(
            "file://{}/{}",
            base.trim_end_matches('/'),
            url_path.join("/")
        );
        Ok(Self::parse(
            &html,
            base_url,
            Arc::new(provider),
            fetched,
            fonts,
            None,
            None,
        ))
    }

    fn load_http(
        origin: &url::Url,
        agent: &ureq::Agent,
        route: &Path,
        fonts: Option<&FontContext>,
        touch: bool,
    ) -> Result<Page> {
        let url = origin
            .join(&route.to_string_lossy())
            .with_context(|| format!("invalid route {}", route.display()))?;
        let (status, body, final_url) =
            net::get(agent, url.as_str()).map_err(anyhow::Error::msg)?;
        let html = String::from_utf8_lossy(&body);
        let (provider, fetched) = HttpNetProvider::new(agent.clone(), touch);
        Ok(Self::parse(
            &html,
            final_url,
            Arc::new(provider),
            fetched,
            fonts,
            Some(status),
            Some(format!("url(\"{}/", origin.origin().ascii_serialization())),
        ))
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
        let touch = fetched.lock().unwrap().touch;
        let config = DocumentConfig {
            base_url: Some(base_url),
            net_provider: Some(provider),
            font_ctx: fonts.cloned(),
            ua_stylesheets: vec![UserAgentStylesheet::default_sheet(), CHROME_UA.clone()],
            ..Default::default()
        };
        let mut doc = HtmlDocument::from_html(
            &lang::rewrite_style_elements(html, |css| net::rewrite_css(css, touch)),
            config,
        )
        .into_inner();
        lang::tag(&mut doc);
        Page {
            doc,
            status,
            origin_url,
            warnings: Vec::new(),
            font_warnings: Vec::new(),
            fetched,
            names: std::sync::OnceLock::new(),
            scheme: ColorScheme::Light,
            size: None,
        }
    }

    pub fn resolve_at(&mut self, size: Size) {
        self.size = Some(size);
        self.doc
            .set_viewport(Viewport::new(size.width, size.height, 1.0, self.scheme));
        self.doc.resolve(0.0);
        self.names = std::sync::OnceLock::new();
        let mut fetched = self.fetched.lock().unwrap();
        self.warnings.append(&mut fetched.stylesheet_warnings);
        self.font_warnings.append(&mut fetched.font_warnings);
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
        self.doc.resolve(0.0);
        self.names = std::sync::OnceLock::new();
    }

    pub(crate) fn set_flags(&mut self, flags: stylo_dom::ElementState, on: bool) {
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
        for id in ids {
            self.doc.snapshot_node_and(id, flags, |node| {
                if let Some(data) = node.element_data_mut() {
                    data.element_state.set(flags, on);
                }
                node.mark_ancestors_dirty();
            });
        }
    }

    /// `(key, label)` of every entry. Pseudo-elements come and go with the
    /// viewport, so restyling clears it.
    pub fn names(&self) -> &HashMap<NodeId, (String, String)> {
        self.names.get_or_init(|| {
            self.entries()
                .into_iter()
                .map(|e| (e.node, (e.key, e.label)))
                .collect()
        })
    }

    pub fn entries(&self) -> Vec<Entry> {
        let mut out = Vec::new();
        walk(&self.doc, self.doc.root_node(), "", "", &mut out);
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

fn walk(doc: &BaseDocument, parent: &Node, key: &str, label: &str, out: &mut Vec<Entry>) {
    let mut seen: Vec<(&str, usize)> = Vec::new();
    for &child_id in parent.children.iter() {
        let Some(child) = doc.get_node(child_id) else {
            continue;
        };
        let Some(data) = child.element_data() else {
            continue;
        };
        let tag: &str = &data.name.local;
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
        if let Some(class) = child.attr(blitz_dom::local_name!("class")) {
            for c in class.split_ascii_whitespace() {
                step.push('.');
                step.push_str(c);
            }
        }
        if index > 1 {
            step.push_str(&format!("[{index}]"));
        }
        let child_label = if label.is_empty() {
            step
        } else {
            format!("{label} > {step}")
        };

        out.push(Entry {
            key: child_key.clone(),
            label: child_label.clone(),
            node: child_id,
        });
        for (pseudo, id) in [("::before", child.before()), ("::after", child.after())] {
            if let Some(id) = id {
                out.push(Entry {
                    key: format!("{child_key}{pseudo}"),
                    label: format!("{child_label}{pseudo}"),
                    node: id,
                });
            }
        }
        walk(doc, child, &child_key, &child_label, out);
    }
}
