use blitz_dom::{LocalName, Namespace, NodeId, QualName};

use crate::page::Page;

const SKIP: [&str; 9] = [
    "head", "script", "style", "template", "svg", "math", "textarea", "noscript", "title",
];

fn text_nodes(page: &Page) -> Vec<(NodeId, String)> {
    let doc = &page.doc;
    let mut out = Vec::new();
    let mut stack = vec![doc.root_node().id];
    while let Some(id) = stack.pop() {
        let Some(node) = doc.get_node(id) else {
            continue;
        };
        if let Some(data) = node.element_data()
            && SKIP.contains(&&*data.name.local)
        {
            continue;
        }
        if node.is_text_node() {
            let text = node.text_content();
            if text.chars().any(char::is_alphanumeric) {
                out.push((id, text));
            }
            continue;
        }
        stack.extend(node.children.iter().rev().copied());
    }
    out
}

pub fn long(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.chars().count() >= 40 {
        return None;
    }
    let mut out = trimmed.to_string();
    while out.chars().count() < 100 {
        out.push(' ');
        out.push_str(trimmed);
    }
    let cut: String = out.chars().take(100).collect();
    Some(keep_spaces(text, cut.trim_end()))
}

fn keep_spaces(original: &str, new: &str) -> String {
    let lead = &original[..original.len() - original.trim_start().len()];
    let trail = &original[original.trim_end().len()..];
    format!("{lead}{new}{trail}")
}

/// Growth of a translated string by its English length, from IBM's guidance
/// quoted by the W3C (https://www.w3.org/International/articles/article-text-size.en):
/// the upper bound of each range.
fn expansion(chars: usize) -> f32 {
    match chars {
        0..=10 => 3.0,
        11..=20 => 2.0,
        21..=30 => 1.8,
        31..=50 => 1.6,
        51..=70 => 1.7,
        _ => 1.3,
    }
}

const FILLER: &[&str] = &[
    "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
];

/// Accented, expanded and bracketed, like Android's en-XA pseudolocale
/// (https://developer.android.com/guide/topics/resources/pseudolocales).
pub fn pseudo(text: &str) -> Option<String> {
    let trimmed = text.trim();
    let n = trimmed.chars().count();
    let accented: String = trimmed
        .chars()
        .map(|c| match c {
            'a' => 'á',
            'e' => 'é',
            'i' => 'í',
            'o' => 'ö',
            'u' => 'ü',
            'c' => 'ç',
            'n' => 'ñ',
            'A' => 'Å',
            'E' => 'É',
            'I' => 'Î',
            'O' => 'Ö',
            'U' => 'Û',
            'C' => 'Ç',
            'N' => 'Ñ',
            c => c,
        })
        .collect();
    let target = (n as f32 * expansion(n)).ceil() as usize;
    let mut out = format!("[{accented}");
    let mut i = 0;
    while out.chars().count() + 1 < target {
        out.push(' ');
        out.push_str(FILLER[i % FILLER.len()]);
        i += 1;
    }
    out.push(']');
    Some(keep_spaces(text, &out))
}

const JAPANESE: &str = "設定を保存すると次回からこの内容で表示されます";

/// Japanese with no spaces, half as many characters: CJK glyphs are about
/// twice as wide, and lines break between any two of them.
pub fn cjk(text: &str) -> Option<String> {
    let n = (text.trim().chars().count() / 2).max(1);
    let out: String = JAPANESE.chars().cycle().take(n).collect();
    Some(keep_spaces(text, &out))
}

/// Every number grown to ten digits.
pub fn numbers(text: &str) -> Option<String> {
    if !text.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if !c.is_ascii_digit() {
            out.push(c);
            continue;
        }
        while chars
            .peek()
            .is_some_and(|d| d.is_ascii_digit() || matches!(d, ',' | '.'))
        {
            chars.next();
        }
        out.push_str("9,876,543,210");
    }
    Some(out)
}

pub fn rewrite_text(page: &mut Page, f: fn(&str) -> Option<String>) {
    let nodes = text_nodes(page);
    let mut mutator = page.doc.mutate();
    for (id, text) in nodes {
        if let Some(new) = f(&text) {
            mutator.set_node_text(id, &new);
        }
    }
}

fn qual(name: &str) -> QualName {
    QualName::new(None, Namespace::from(""), LocalName::from(name))
}

/// Pictures without their source: what a page shows when artwork is missing.
pub fn remove_media(page: &mut Page) {
    let mut targets = Vec::new();
    for entry in page.entries() {
        if let Some(node) = page.doc.get_node(entry.node)
            && let Some(data) = node.element_data()
            && matches!(&*data.name.local, "img" | "source" | "video" | "image")
        {
            targets.push(entry.node);
        }
    }
    let mut mutator = page.doc.mutate();
    for id in targets {
        for name in ["src", "srcset", "poster", "href"] {
            mutator.clear_attribute(id, qual(name));
        }
    }
}

#[derive(Clone, Copy)]
pub enum Count {
    None,
    One,
    Many,
}

/// Runs of two or more adjacent siblings with the same tag and class, and the
/// items of every list and table body: the repeated content of a page.
fn collections(page: &Page) -> Vec<Vec<NodeId>> {
    let doc = &page.doc;
    let mut out = Vec::new();
    let mut stack = vec![doc.root_node().id];
    while let Some(id) = stack.pop() {
        let Some(node) = doc.get_node(id) else {
            continue;
        };
        if let Some(data) = node.element_data()
            && SKIP.contains(&&*data.name.local)
        {
            continue;
        }
        let list = node
            .element_data()
            .is_some_and(|d| matches!(&*d.name.local, "ul" | "ol" | "menu" | "tbody"));
        let children: Vec<(NodeId, String)> = node
            .children
            .iter()
            .filter_map(|&c| {
                let child = doc.get_node(c)?;
                let data = child.element_data()?;
                let class = data
                    .attrs()
                    .iter()
                    .find(|a| &*a.name.local == "class")
                    .map(|a| a.value.to_string())
                    .unwrap_or_default();
                Some((c, format!("{}.{class}", data.name.local)))
            })
            .collect();
        for run in children.chunk_by(|a, b| a.1 == b.1) {
            if run.len() >= 2 || (list && !run.is_empty()) {
                out.push(run.iter().map(|(id, _)| *id).collect());
            }
        }
        stack.extend(node.children.iter().copied());
    }
    out
}

pub fn set_count(page: &mut Page, count: Count) {
    let runs = collections(page);
    let mut mutator = page.doc.mutate();
    for run in runs {
        match count {
            Count::None => run.iter().for_each(|&id| mutator.remove_node(id)),
            Count::One => run[1..].iter().for_each(|&id| mutator.remove_node(id)),
            Count::Many => {
                let clones: Vec<NodeId> = (run.len()..20)
                    .map(|_| mutator.deep_clone_node(run[0]))
                    .collect();
                if let Some(&last) = run.last() {
                    mutator.insert_nodes_after(last, &clones);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_text_reaches_100_characters() {
        let out = long(" Save ").unwrap();
        assert!((99..=100).contains(&out.trim().chars().count()), "{out}");
        assert!(out.starts_with(" Save Save") && out.ends_with(' '));
        assert_eq!(long(&"x".repeat(40)), None);
    }

    #[test]
    fn pseudo_localisation_grows_by_the_w3c_ratios() {
        let short = pseudo("Save").unwrap();
        assert!(
            short.starts_with("[Sávé") && short.ends_with(']'),
            "{short}"
        );
        assert!(short.chars().count() >= 12, "{short}");
        let sentence = "Your changes are saved to every device you sign in to.";
        let grown = pseudo(sentence).unwrap();
        assert!(
            grown.chars().count() >= (sentence.len() as f32 * 1.7) as usize,
            "{grown}"
        );
    }

    #[test]
    fn numbers_and_cjk() {
        assert_eq!(
            numbers("Total: 42 items, 1.5 GB").unwrap(),
            "Total: 9,876,543,210 items, 9,876,543,210 GB"
        );
        assert_eq!(numbers("none"), None);
        let ja = cjk("Settings page").unwrap();
        assert_eq!(ja.chars().count(), 6);
        assert!(!ja.contains(' '));
    }
}
