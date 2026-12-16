use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use blitz_traits::net::{Bytes, NetHandler, NetProvider, Request};

use std::collections::HashMap;
use std::sync::LazyLock;

use style::servo_arc::Arc as ServoArc;
use style::stylesheets::StylesheetContents;

use crate::{container, emulate, lang};

/// Rewritten and parsed stylesheets, by URL and device, with the bytes they
/// came from.
type Parsed = (Vec<u8>, Arc<str>, ServoArc<StylesheetContents>);
type Sheets = HashMap<(String, bool), Vec<Parsed>>;
static SHARED: LazyLock<Mutex<Sheets>> = LazyLock::new(Default::default);

/// The stylesheet at `url` rewritten and parsed once per process, readable
/// by every document. `None` for what Blitz parses differently from text:
/// a byte order mark, `@charset` or `@import`.
fn shared_sheet(
    url: &blitz_traits::net::Url,
    bytes: &[u8],
    touch: bool,
) -> Option<(Arc<str>, ServoArc<StylesheetContents>)> {
    use style::stylesheets::{AllowImportRules, Origin, UrlExtraData};
    let text = std::str::from_utf8(bytes).ok()?;
    if text.starts_with('\u{feff}') || text.contains("@charset") || text.contains("@import") {
        return None;
    }
    let key = (url.to_string(), touch);
    if let Some((_, css, contents)) = SHARED
        .lock()
        .unwrap()
        .get(&key)
        .and_then(|all| all.iter().find(|(raw, _, _)| raw == bytes))
    {
        return Some((css.clone(), contents.clone()));
    }
    let css: Arc<str> = rewrite_css(text, touch).into();
    let contents = StylesheetContents::from_str(
        &css,
        UrlExtraData::from(url.clone()),
        Origin::Author,
        &style::shared_lock::SharedRwLock::read_only(),
        None,
        None,
        style::context::QuirksMode::NoQuirks,
        AllowImportRules::No,
        None,
    );
    let mut shared = SHARED.lock().unwrap();
    let all = shared.entry(key).or_default();
    if let Some((_, css, contents)) = all.iter().find(|(raw, _, _)| raw == bytes) {
        return Some((css.clone(), contents.clone()));
    }
    all.push((bytes.to_vec(), css.clone(), contents.clone()));
    Some((css, contents))
}

/// What a page's providers fetched.
#[derive(Default)]
pub struct Fetched {
    pub stylesheet_warnings: Vec<String>,
    pub font_warnings: Vec<String>,
    /// Bodies of the stylesheets that loaded.
    pub stylesheets: Vec<String>,
    pub touch: bool,
    /// Stylesheets loaded empty, to be attached from the process-wide cache,
    /// by URL.
    pub(crate) shared: HashMap<String, ServoArc<StylesheetContents>>,
    /// The page's stylesheet links: only these are served from the cache.
    pub(crate) links: std::collections::HashSet<String>,
    /// Whether a stylesheet holds `@import`, which can fetch a linked URL.
    imports: bool,
}

pub type SharedFetched = Arc<Mutex<Fetched>>;

fn shared(touch: bool) -> SharedFetched {
    Arc::new(Mutex::new(Fetched {
        touch,
        ..Default::default()
    }))
}

pub fn rewrite_css(css: &str, touch: bool) -> std::borrow::Cow<'_, str> {
    use std::borrow::Cow;
    fn then<'a>(css: Cow<'a, str>, f: fn(&str) -> Cow<'_, str>) -> Cow<'a, str> {
        match f(&css) {
            Cow::Owned(out) => Cow::Owned(out),
            Cow::Borrowed(_) => css,
        }
    }
    let css = then(
        then(lang::rewrite_css(css), emulate::focus),
        container::rewrite,
    );
    if touch {
        then(css, emulate::touch)
    } else {
        css
    }
}

impl Fetched {
    fn record(&mut self, url: &blitz_traits::net::Url, body: Result<Vec<u8>, String>) -> Vec<u8> {
        match body {
            Ok(bytes) => {
                if !self.imports
                    && self.links.contains(url.as_str())
                    && let Some((css, contents)) = shared_sheet(url, &bytes, self.touch)
                {
                    self.stylesheets.push(css.to_string());
                    self.shared.insert(url.to_string(), contents);
                    return Vec::new();
                }
                if !looks_like_font(url)
                    && bytes
                        .windows(b"@import".len())
                        .any(|w| w.eq_ignore_ascii_case(b"@import"))
                {
                    self.imports = true;
                }
                let bytes = match std::str::from_utf8(&bytes) {
                    Ok(text) if !looks_like_font(url) => match rewrite_css(text, self.touch) {
                        std::borrow::Cow::Owned(css) => css.into_bytes(),
                        std::borrow::Cow::Borrowed(_) => bytes,
                    },
                    _ => bytes,
                };
                if looks_like_stylesheet(url) {
                    self.stylesheets
                        .push(String::from_utf8_lossy(&bytes).into_owned());
                }
                bytes
            }
            Err(warning) => {
                if looks_like_stylesheet(url) {
                    self.stylesheet_warnings.push(warning);
                } else if looks_like_font(url) {
                    self.font_warnings.push(warning);
                }
                Vec::new()
            }
        }
    }
}

/// Serves `file:///…` URLs from `root`, so root-relative and relative hrefs in a
/// built site resolve against the site directory. Anything else resolves to an
/// empty body, because a fetch that never completes blocks the document's
/// render forever.
pub struct FileNetProvider {
    root: PathBuf,
    base: String,
    fetched: SharedFetched,
}

impl FileNetProvider {
    /// `base` is the URL path prefix the site is served under (`/docs`), which
    /// is stripped before mapping a URL onto `root`.
    pub fn new(root: PathBuf, base: &str, touch: bool) -> (Self, SharedFetched) {
        let fetched = shared(touch);
        (
            Self {
                root,
                base: crate::page::path_prefix(base),
                fetched: fetched.clone(),
            },
            fetched,
        )
    }

    fn read(&self, request: &Request) -> Result<Vec<u8>, String> {
        let url = &request.url;
        if url.scheme() != "file" {
            return Err(format!("not fetched (only local files are loaded): {url}"));
        }
        let path = url
            .to_file_path()
            .map_err(|_| format!("invalid file url: {url}"))?;
        let path = path.to_string_lossy();
        let path = path
            .strip_prefix(self.base.as_str())
            .filter(|rest| rest.starts_with('/'))
            .unwrap_or(&path);
        let full = self.root.join(path.trim_start_matches('/'));
        std::fs::read(&full).map_err(|e| format!("cannot read {}: {e}", full.display()))
    }
}

impl NetProvider for FileNetProvider {
    fn fetch(&self, _doc_id: usize, request: Request, handler: Box<dyn NetHandler>) {
        let body = self.read(&request);
        let body = self.fetched.lock().unwrap().record(&request.url, body);
        handler.bytes(request.url.to_string(), Bytes::from(body));
    }
}

/// Fetches `http://` URLs. A failed fetch loads empty, like a missing local file.
pub struct HttpNetProvider {
    agent: ureq::Agent,
    fetched: SharedFetched,
}

impl HttpNetProvider {
    pub fn new(agent: ureq::Agent, touch: bool) -> (Self, SharedFetched) {
        let fetched = shared(touch);
        (
            Self {
                agent,
                fetched: fetched.clone(),
            },
            fetched,
        )
    }
}

impl NetProvider for HttpNetProvider {
    fn fetch(&self, _doc_id: usize, request: Request, handler: Box<dyn NetHandler>) {
        let url = request.url.to_string();
        let body = match get(&self.agent, &url) {
            Ok((200..=299, body, _)) => Ok(body),
            Ok((status, _, _)) => Err(format!("HTTP {status}: {url}")),
            Err(e) => Err(e),
        };
        let body = self.fetched.lock().unwrap().record(&request.url, body);
        handler.bytes(url, Bytes::from(body));
    }
}

/// `(status, body, final url after redirects)`
pub fn get(agent: &ureq::Agent, url: &str) -> Result<(u16, Vec<u8>, String), String> {
    use ureq::ResponseExt;
    let mut response = agent
        .get(url)
        .call()
        .map_err(|e| format!("GET {url}: {e}"))?;
    let status = response.status().as_u16();
    let final_url = response.get_uri().to_string();
    let body = response
        .body_mut()
        .with_config()
        .limit(64 * 1024 * 1024)
        .read_to_vec()
        .map_err(|e| format!("GET {url}: {e}"))?;
    Ok((status, body, final_url))
}

pub fn agent(timeout: std::time::Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .build()
        .into()
}

fn looks_like_font(url: &blitz_traits::net::Url) -> bool {
    match url.scheme() {
        "data" => url.path().starts_with("font/") || url.path().starts_with("application/font"),
        _ => {
            let path = url.path().to_ascii_lowercase();
            [".woff2", ".woff", ".ttf", ".otf", ".ttc"]
                .iter()
                .any(|ext| path.ends_with(ext))
        }
    }
}

fn looks_like_stylesheet(url: &blitz_traits::net::Url) -> bool {
    match url.scheme() {
        "data" => url.path().starts_with("text/css"),
        _ => url.path().ends_with(".css") || url.path().contains("/css"),
    }
}
