//! `:lang()` never matches in Blitz. Every element is tagged with the language
//! it inherits, in [`ATTR`], and `:lang(x)` is rewritten to `[ATTR|="x" i]`,
//! which keeps the selector's specificity and its nearest-ancestor semantics.

use std::borrow::Cow;

use blitz_dom::{BaseDocument, LocalName, Namespace, NodeId, QualName};

pub const ATTR: &str = "data-cssdiff-lang";

pub fn tag(doc: &mut BaseDocument) {
    let mut tags = Vec::new();
    let mut stack = vec![(doc.root_node().id, None::<String>)];
    while let Some((id, inherited)) = stack.pop() {
        let Some(node) = doc.get_node(id) else {
            continue;
        };
        let lang = node
            .attr(blitz_dom::local_name!("lang"))
            .map(str::to_string)
            .or(inherited);
        if node.is_element()
            && let Some(lang) = &lang
        {
            tags.push((id, lang.clone()));
        }
        stack.extend(node.children.iter().map(|&c| (c, lang.clone())));
    }
    let mut mutator = doc.mutate();
    for (id, lang) in tags {
        mutator.set_attribute(
            id,
            QualName::new(None, Namespace::from(""), LocalName::from(ATTR)),
            &lang,
        );
    }
}

pub fn of(doc: &BaseDocument, node: NodeId) -> Option<&str> {
    let mut current = Some(node);
    while let Some(id) = current {
        let node = doc.get_node(id)?;
        if let Some(lang) = node.attr(blitz_dom::local_name!("lang")) {
            return Some(lang);
        }
        current = node.layout_parent.get().or(node.parent);
    }
    None
}

/// Only the form Chrome accepts, a single unquoted range, is rewritten.
pub fn rewrite_css(css: &str) -> Cow<'_, str> {
    const PSEUDO: &str = ":lang(";
    let lower = css.to_ascii_lowercase();
    if !lower.contains(PSEUDO) {
        return Cow::Borrowed(css);
    }
    let mut out = String::with_capacity(css.len());
    let mut copied = 0;
    let mut from = 0;
    while let Some(i) = lower[from..].find(PSEUDO) {
        let start = from + i;
        let args = start + PSEUDO.len();
        let Some(len) = css[args..].find(')') else {
            break;
        };
        let end = args + len + 1;
        if let Some(selector) = attribute_selector(&css[args..end - 1]) {
            out.push_str(&css[copied..start]);
            out.push_str(&selector);
            copied = end;
        }
        from = end;
    }
    out.push_str(&css[copied..]);
    Cow::Owned(out)
}

fn attribute_selector(range: &str) -> Option<String> {
    let range = range.trim();
    (!range.is_empty() && range.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        .then(|| format!("[{ATTR}|=\"{range}\" i]"))
}

pub fn rewrite_style_elements<'a>(
    html: &'a str,
    rewrite: impl Fn(&str) -> Cow<'_, str>,
) -> Cow<'a, str> {
    let lower = html.to_ascii_lowercase();
    if !lower.contains("<style") {
        return Cow::Borrowed(html);
    }
    let mut out = String::with_capacity(html.len());
    let mut copied = 0;
    let mut from = 0;
    while let Some(i) = lower[from..].find("<style") {
        let tag = from + i;
        let after = lower.as_bytes().get(tag + 6).copied();
        from = tag + 6;
        if !matches!(
            after,
            Some(b'>' | b'/') | Some(b' ' | b'\t' | b'\n' | b'\r' | b'\x0c')
        ) {
            continue;
        }
        let Some(open_end) = lower[tag..].find('>').map(|j| tag + j + 1) else {
            break;
        };
        let close = lower[open_end..]
            .find("</style")
            .map_or(html.len(), |j| open_end + j);
        out.push_str(&html[copied..open_end]);
        out.push_str(&rewrite(&html[open_end..close]));
        copied = close;
        from = close;
    }
    out.push_str(&html[copied..]);
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_ranges_become_attribute_selectors() {
        assert_eq!(
            rewrite_css(":LANG(ko) p, a:not(:lang( fr-CA )) {}"),
            "[data-cssdiff-lang|=\"ko\" i] p, a:not([data-cssdiff-lang|=\"fr-CA\" i]) {}"
        );
    }

    #[test]
    fn forms_chrome_rejects_are_left_alone() {
        let css = ":lang(ko, ja) p, :lang(\"ko\") a, :lang(\"*-KR\") b {}";
        assert_eq!(rewrite_css(css), css);
    }

    #[test]
    fn only_style_elements_are_rewritten() {
        let html = "<p>:lang(ko)</p><STYLE media=all>:lang(ko){}</STYLE><stylesheet>:lang(ko)";
        assert_eq!(
            rewrite_style_elements(html, rewrite_css),
            "<p>:lang(ko)</p><STYLE media=all>[data-cssdiff-lang|=\"ko\" i]{}</STYLE><stylesheet>:lang(ko)"
        );
    }
}
