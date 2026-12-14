//! What assistive technology announces, from the DOM and computed style:
//! roles and accessible names (https://www.w3.org/TR/accname-1.2/,
//! https://www.w3.org/TR/html-aam-1.0/), ARIA validity and page structure.

use std::collections::{HashMap, HashSet};

use blitz_dom::{CopyStyleGetters, Node, NodeId};
use style::computed_values::visibility::T as Visibility;

use crate::geometry::Model;
use crate::layout::{Detail, Hit, Options, Rule, Severity};
use crate::page::Page;

fn attr<'a>(node: &'a Node, name: &str) -> Option<&'a str> {
    node.element_data()?
        .attrs()
        .iter()
        .find(|a| &*a.name.local == name)
        .map(|a| a.value.as_ref())
}

fn tag(node: &Node) -> &str {
    node.element_data().map_or("", |d| &d.name.local)
}

fn normalize(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Roles defined by WAI-ARIA 1.2, without the abstract ones.
const ROLES: &[&str] = &[
    "alert",
    "alertdialog",
    "application",
    "article",
    "banner",
    "blockquote",
    "button",
    "caption",
    "cell",
    "checkbox",
    "code",
    "columnheader",
    "combobox",
    "complementary",
    "contentinfo",
    "definition",
    "deletion",
    "dialog",
    "directory",
    "document",
    "emphasis",
    "feed",
    "figure",
    "form",
    "generic",
    "grid",
    "gridcell",
    "group",
    "heading",
    "img",
    "insertion",
    "link",
    "list",
    "listbox",
    "listitem",
    "log",
    "main",
    "marquee",
    "math",
    "menu",
    "menubar",
    "menuitem",
    "menuitemcheckbox",
    "menuitemradio",
    "meter",
    "navigation",
    "none",
    "note",
    "option",
    "paragraph",
    "presentation",
    "progressbar",
    "radio",
    "radiogroup",
    "region",
    "row",
    "rowgroup",
    "rowheader",
    "scrollbar",
    "search",
    "searchbox",
    "separator",
    "slider",
    "spinbutton",
    "status",
    "strong",
    "subscript",
    "superscript",
    "switch",
    "tab",
    "table",
    "tablist",
    "tabpanel",
    "term",
    "textbox",
    "time",
    "timer",
    "toolbar",
    "tooltip",
    "tree",
    "treegrid",
    "treeitem",
];

/// Roles a widget must have a name for (WCAG 4.1.2).
const NAMED: &[&str] = &[
    "button",
    "checkbox",
    "combobox",
    "link",
    "listbox",
    "menuitem",
    "menuitemcheckbox",
    "menuitemradio",
    "option",
    "radio",
    "searchbox",
    "slider",
    "spinbutton",
    "switch",
    "tab",
    "textbox",
    "treeitem",
    "img",
    "meter",
    "progressbar",
    "dialog",
    "alertdialog",
];

/// User interface components, which WCAG 2.5.3 applies to.
const WIDGETS: &[&str] = &[
    "button",
    "checkbox",
    "combobox",
    "link",
    "menuitem",
    "menuitemcheckbox",
    "menuitemradio",
    "option",
    "radio",
    "searchbox",
    "slider",
    "spinbutton",
    "switch",
    "tab",
    "textbox",
    "treeitem",
];

/// Roles whose name comes from their content (accname 1.2, "name from content").
const FROM_CONTENT: &[&str] = &[
    "button",
    "cell",
    "checkbox",
    "columnheader",
    "gridcell",
    "heading",
    "link",
    "menuitem",
    "menuitemcheckbox",
    "menuitemradio",
    "option",
    "radio",
    "row",
    "rowheader",
    "switch",
    "tab",
    "tooltip",
    "treeitem",
];

/// https://www.w3.org/TR/wai-aria-1.2/#requiredState, for explicit roles.
const REQUIRED: &[(&str, &[&str])] = &[
    ("checkbox", &["aria-checked"]),
    ("combobox", &["aria-expanded"]),
    ("heading", &["aria-level"]),
    ("menuitemcheckbox", &["aria-checked"]),
    ("menuitemradio", &["aria-checked"]),
    ("meter", &["aria-valuenow"]),
    ("option", &["aria-selected"]),
    ("radio", &["aria-checked"]),
    ("scrollbar", &["aria-controls", "aria-valuenow"]),
    ("slider", &["aria-valuenow"]),
    ("switch", &["aria-checked"]),
];

/// https://www.w3.org/TR/wai-aria-1.2/#scope
const CONTEXT: &[(&str, &[&str])] = &[
    ("cell", &["row"]),
    ("columnheader", &["row"]),
    ("gridcell", &["row"]),
    ("listitem", &["list", "directory"]),
    ("menuitem", &["menu", "menubar", "group"]),
    ("menuitemcheckbox", &["menu", "menubar", "group"]),
    ("menuitemradio", &["menu", "menubar", "group"]),
    ("option", &["listbox", "group", "combobox"]),
    ("row", &["table", "grid", "treegrid", "rowgroup"]),
    ("rowgroup", &["table", "grid", "treegrid"]),
    ("rowheader", &["row"]),
    ("tab", &["tablist"]),
    ("treeitem", &["tree", "group"]),
];

const ID_REFS: &[&str] = &[
    "aria-labelledby",
    "aria-describedby",
    "aria-controls",
    "aria-owns",
    "aria-activedescendant",
    "aria-errormessage",
    "aria-details",
    "aria-flowto",
];

const TEXT_INPUTS: &[&str] = &[
    "text", "email", "tel", "url", "password", "number", "search",
];

pub(crate) struct Tree<'p> {
    page: &'p Page,
    ids: HashMap<String, Vec<NodeId>>,
    labels: HashMap<NodeId, Vec<NodeId>>,
}

impl<'p> Tree<'p> {
    pub(crate) fn new(page: &'p Page) -> Tree<'p> {
        let mut ids: HashMap<String, Vec<NodeId>> = HashMap::new();
        let mut label_for: Vec<(NodeId, String)> = Vec::new();
        let mut wrapping: Vec<NodeId> = Vec::new();
        for entry in page.entries() {
            let Some(node) = page.doc.get_node(entry.node) else {
                continue;
            };
            if !node.is_element()
                || entry.key.ends_with("::before")
                || entry.key.ends_with("::after")
            {
                continue;
            }
            if let Some(id) = attr(node, "id").filter(|v| !v.is_empty()) {
                ids.entry(id.to_string()).or_default().push(node.id);
            }
            if tag(node) == "label" {
                match attr(node, "for") {
                    Some(target) => label_for.push((node.id, target.to_string())),
                    None => wrapping.push(node.id),
                }
            }
        }
        let mut labels: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
        for (label, target) in label_for {
            if let Some(&control) = ids.get(&target).and_then(|v| v.first()) {
                labels.entry(control).or_default().push(label);
            }
        }
        let mut tree = Tree { page, ids, labels };
        for label in wrapping {
            if let Some(control) = tree.first_labelable(label) {
                tree.labels.entry(control).or_default().push(label);
            }
        }
        tree
    }

    fn node(&self, id: NodeId) -> Option<&'p Node> {
        self.page.doc.get_node(id)
    }

    fn first_labelable(&self, label: NodeId) -> Option<NodeId> {
        let mut stack: Vec<NodeId> = self.node(label)?.children.iter().rev().copied().collect();
        while let Some(id) = stack.pop() {
            let node = self.node(id)?;
            if labelable(node) {
                return Some(id);
            }
            stack.extend(node.children.iter().rev());
        }
        None
    }

    /// `display: none` (itself or an ancestor: Blitz leaves such elements
    /// unstyled), `visibility: hidden`, or the `hidden` attribute.
    fn css_hidden(&self, id: NodeId) -> bool {
        match self.node(id).and_then(|n| n.primary_styles()) {
            Some(s) => s.get_box().display.is_none() || s.clone_visibility() != Visibility::Visible,
            None => self.node(id).is_some_and(Node::is_element),
        }
    }

    /// Left out of the accessibility tree: hidden by CSS, `aria-hidden`, `inert`.
    pub(crate) fn excluded(&self, id: NodeId) -> bool {
        self.css_hidden(id) || aria_hidden(self.page, id)
    }

    pub(crate) fn role(&self, id: NodeId) -> Option<String> {
        let node = self.node(id)?;
        if let Some(explicit) = attr(node, "role") {
            let first = explicit
                .split_ascii_whitespace()
                .map(str::to_ascii_lowercase)
                .find(|r| ROLES.contains(&r.as_str()));
            if first.is_some() {
                return first;
            }
        }
        implicit_role(node, self)
    }

    fn ids(&self, refs: &str) -> Vec<NodeId> {
        refs.split_ascii_whitespace()
            .filter_map(|id| self.ids.get(id).and_then(|v| v.first().copied()))
            .collect()
    }

    pub(crate) fn name(&self, id: NodeId) -> String {
        let mut visited = HashSet::new();
        normalize(&self.compute(id, false, false, &mut visited))
    }

    fn compute(
        &self,
        id: NodeId,
        labelledby: bool,
        content: bool,
        visited: &mut HashSet<NodeId>,
    ) -> String {
        let Some(node) = self.node(id) else {
            return String::new();
        };
        if node.is_text_node() {
            return node.text_content();
        }
        if !node.is_element() || !visited.insert(id) {
            return String::new();
        }
        // #step2A
        if !labelledby && self.excluded(id) {
            return String::new();
        }
        // #step2B
        if !labelledby && let Some(refs) = attr(node, "aria-labelledby") {
            let parts: Vec<String> = self
                .ids(refs)
                .into_iter()
                .map(|r| self.compute(r, true, false, visited))
                .filter(|t| !t.trim().is_empty())
                .collect();
            if !parts.is_empty() {
                return parts.join(" ");
            }
        }
        let role = self.role(id).unwrap_or_default();
        // #step2C
        if content || labelledby {
            match role.as_str() {
                "textbox" | "searchbox" => {
                    return attr(node, "value").unwrap_or("").to_string();
                }
                "combobox" | "listbox" if tag(node) == "select" => {
                    return self.selected_option(node);
                }
                "slider" | "spinbutton" | "progressbar" | "meter" => {
                    if let Some(v) = attr(node, "aria-valuetext").or(attr(node, "aria-valuenow")) {
                        return v.to_string();
                    }
                }
                _ => {}
            }
        }
        // #step2D
        if let Some(label) = attr(node, "aria-label").filter(|l| !l.trim().is_empty()) {
            return label.to_string();
        }
        // #step2E, per HTML-AAM
        if role != "presentation"
            && role != "none"
            && let Some(native) = self.native_name(node, visited)
        {
            return native;
        }
        // #step2F
        if content || labelledby || FROM_CONTENT.contains(&role.as_str()) {
            let text = self.content_name(node, labelledby, visited);
            if !text.trim().is_empty() {
                return text;
            }
        }
        // #step2I
        attr(node, "title").unwrap_or("").to_string()
    }

    fn selected_option(&self, select: &Node) -> String {
        let mut first = None;
        let mut stack: Vec<NodeId> = select.children.iter().rev().copied().collect();
        while let Some(id) = stack.pop() {
            let Some(n) = self.node(id) else { continue };
            if tag(n) == "option" {
                if attr(n, "selected").is_some() {
                    return normalize(&n.text_content());
                }
                first.get_or_insert_with(|| normalize(&n.text_content()));
            }
            stack.extend(n.children.iter().rev());
        }
        first.unwrap_or_default()
    }

    /// https://www.w3.org/TR/html-aam-1.0/#accessible-name-computations-by-html-element
    fn native_name(&self, node: &Node, visited: &mut HashSet<NodeId>) -> Option<String> {
        let non_empty = |s: String| (!s.trim().is_empty()).then_some(s);
        let from_labels = |visited: &mut HashSet<NodeId>| {
            let labels = self.labels.get(&node.id)?;
            let text: Vec<String> = labels
                .iter()
                .map(|&l| self.compute(l, false, true, visited))
                .collect();
            non_empty(text.join(" "))
        };
        let input_type = attr(node, "type").unwrap_or("text").to_ascii_lowercase();
        match tag(node) {
            "input" => match input_type.as_str() {
                "button" | "submit" | "reset" => from_labels(visited).or_else(|| {
                    Some(match attr(node, "value") {
                        Some(v) => v.to_string(),
                        None if input_type == "submit" => "Submit".into(),
                        None if input_type == "reset" => "Reset".into(),
                        None => String::new(),
                    })
                }),
                "image" => attr(node, "alt")
                    .map(str::to_string)
                    .or_else(|| attr(node, "value").map(str::to_string))
                    .or_else(|| attr(node, "title").map(str::to_string))
                    .or(Some("Submit".into())),
                "hidden" => None,
                _ => from_labels(visited)
                    .or_else(|| attr(node, "title").map(str::to_string).and_then(non_empty))
                    .or_else(|| {
                        attr(node, "placeholder")
                            .map(str::to_string)
                            .and_then(non_empty)
                    }),
            },
            "textarea" | "select" | "meter" | "progress" | "output" => from_labels(visited)
                .or_else(|| attr(node, "title").map(str::to_string).and_then(non_empty))
                .or_else(|| {
                    (tag(node) == "textarea")
                        .then(|| attr(node, "placeholder").map(str::to_string))
                        .flatten()
                        .and_then(non_empty)
                }),
            "button" => from_labels(visited),
            "img" | "area" => attr(node, "alt").map(str::to_string),
            "fieldset" => self.child_named(node, "legend", visited),
            "figure" => self.child_named(node, "figcaption", visited),
            "table" => self.child_named(node, "caption", visited),
            "iframe" => attr(node, "title").map(str::to_string).and_then(non_empty),
            "svg" => self.child_named(node, "title", visited),
            _ => None,
        }
    }

    fn child_named(
        &self,
        node: &Node,
        child: &str,
        visited: &mut HashSet<NodeId>,
    ) -> Option<String> {
        let id = node
            .children
            .iter()
            .copied()
            .find(|&c| self.node(c).is_some_and(|n| tag(n) == child))?;
        let text = self.compute(id, false, true, visited);
        (!text.trim().is_empty()).then_some(text)
    }

    fn content_name(&self, node: &Node, labelledby: bool, visited: &mut HashSet<NodeId>) -> String {
        let mut out = String::new();
        let mut push = |text: &str, block: bool| {
            if block {
                out.push(' ');
            }
            out.push_str(text);
            if block {
                out.push(' ');
            }
        };
        if let Some(before) = node.before() {
            push(&self.pseudo_text(before), false);
        }
        for &child in node.children.iter() {
            let Some(c) = self.node(child) else { continue };
            if c.is_element() && !labelledby && self.excluded(child) {
                continue;
            }
            if tag(c) == "br" {
                push(" ", false);
                continue;
            }
            let block = c.is_element()
                && self
                    .page
                    .computed(child)
                    .is_some_and(|s| !s.get_box().display.is_inline_flow());

            let text = self.compute(child, labelledby, true, visited);
            push(&text, block);
        }
        if let Some(after) = node.after() {
            push(&self.pseudo_text(after), false);
        }
        out
    }

    fn pseudo_text(&self, pseudo: NodeId) -> String {
        self.node(pseudo)
            .map(|n| n.text_content())
            .unwrap_or_default()
    }

    pub(crate) fn uses_aria_label(&self, id: NodeId) -> bool {
        self.node(id).is_some_and(|n| {
            attr(n, "aria-labelledby").is_some_and(|r| !self.ids(r).is_empty())
                || attr(n, "aria-label").is_some_and(|l| !l.trim().is_empty())
        })
    }
}

fn labelable(node: &Node) -> bool {
    match tag(node) {
        "button" | "meter" | "output" | "progress" | "select" | "textarea" => true,
        "input" => attr(node, "type").is_none_or(|t| !t.eq_ignore_ascii_case("hidden")),
        _ => false,
    }
}

fn implicit_role(node: &Node, tree: &Tree) -> Option<String> {
    let has = |name: &str| attr(node, name).is_some();
    let in_sectioning = || {
        let mut current = node.parent;
        while let Some(i) = current {
            let Some(n) = tree.node(i) else { break };
            if matches!(tag(n), "article" | "aside" | "main" | "nav" | "section") {
                return true;
            }
            current = n.parent;
        }
        false
    };
    let role = match tag(node) {
        "a" | "area" if has("href") => "link",
        "article" => "article",
        "aside" => "complementary",
        "button" => "button",
        "dialog" => "dialog",
        "details" | "fieldset" | "optgroup" => "group",
        "figure" => "figure",
        "footer" if !in_sectioning() => "contentinfo",
        "form" => "form",
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => "heading",
        "header" if !in_sectioning() => "banner",
        "hr" => "separator",
        "img" => match attr(node, "alt") {
            Some("") => "presentation",
            _ => "img",
        },
        "input" => match attr(node, "type")
            .unwrap_or("text")
            .to_ascii_lowercase()
            .as_str()
        {
            "button" | "image" | "reset" | "submit" => "button",
            "checkbox" => "checkbox",
            "radio" => "radio",
            "range" => "slider",
            "number" => "spinbutton",
            "search" if !has("list") => "searchbox",
            "hidden" => return None,
            t if TEXT_INPUTS.contains(&t) && has("list") => "combobox",
            t if TEXT_INPUTS.contains(&t) => "textbox",
            _ => return None,
        },
        "li" => "listitem",
        "main" => "main",
        "menu" | "ol" | "ul" => "list",
        "meter" => "meter",
        "nav" => "navigation",
        "option" => "option",
        "progress" => "progressbar",
        "search" => "search",
        "section" if has("aria-label") || has("aria-labelledby") => "region",
        "select" => {
            let size = attr(node, "size")
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(0);
            if has("multiple") || size > 1 {
                "listbox"
            } else {
                "combobox"
            }
        }
        "summary" => "button",
        "table" => "table",
        "tbody" | "thead" | "tfoot" => "rowgroup",
        "td" => "cell",
        "textarea" => "textbox",
        "th" => "columnheader",
        "tr" => "row",
        "svg" if has("aria-label") || has("aria-labelledby") => "img",
        "iframe" => "iframe",
        _ => return None,
    };
    Some(role.to_string())
}

/// Reached by the Tab key: https://html.spec.whatwg.org/multipage/interaction.html#sequentially-focusable
pub(crate) fn focusable(node: &Node) -> bool {
    if attr(node, "disabled").is_some()
        && matches!(tag(node), "button" | "input" | "select" | "textarea")
    {
        return false;
    }
    if let Some(t) = attr(node, "tabindex") {
        return t.trim().parse::<i32>().is_ok_and(|v| v >= 0);
    }
    match tag(node) {
        "a" | "area" => attr(node, "href").is_some(),
        "button" | "select" | "textarea" | "iframe" | "summary" => true,
        "input" => attr(node, "type").is_none_or(|t| !t.eq_ignore_ascii_case("hidden")),
        _ => attr(node, "contenteditable").is_some_and(|v| v != "false"),
    }
}

fn interactive(node: &Node) -> bool {
    match tag(node) {
        "a" => attr(node, "href").is_some(),
        "audio" | "video" => attr(node, "controls").is_some(),
        "img" => attr(node, "usemap").is_some(),
        "input" => attr(node, "type").is_none_or(|t| !t.eq_ignore_ascii_case("hidden")),
        "button" | "details" | "embed" | "iframe" | "label" | "select" | "textarea" => true,
        _ => attr(node, "tabindex").is_some(),
    }
}

pub(crate) fn hits(page: &Page, model: &Model, options: &Options) -> Vec<Hit> {
    let tree = Tree::new(page);
    let names = page.names();
    let mut out: Vec<Hit> = Vec::new();
    let mut push = |rule: Rule, id: NodeId, subject: String| {
        if !options.on(rule) {
            return;
        }
        if let Some((key, label)) = names.get(&id) {
            out.push(Hit {
                rule,
                severity: rule.severity(),
                key: key.clone(),
                label: label.clone(),
                subject,
                margin: None,
                detail: Detail::default(),
            });
        }
    };
    let elements: Vec<NodeId> = page
        .entries()
        .into_iter()
        .filter(|e| !e.key.ends_with("::before") && !e.key.ends_with("::after"))
        .map(|e| e.node)
        .collect();
    let mut headings: Vec<(NodeId, u32)> = Vec::new();
    let mut mains = 0;
    let mut root = None;
    for &id in &elements {
        let Some(node) = page.doc.get_node(id) else {
            continue;
        };
        let t = tag(node);
        if t == "html" {
            root = Some(id);
        }
        if t == "head" || tree.ancestor_tag(id, "head") {
            continue;
        }
        for name in ID_REFS {
            if let Some(refs) = attr(node, name) {
                for r in refs.split_ascii_whitespace() {
                    match tree.ids.get(r).map(Vec::len) {
                        None => push(
                            Rule::AriaRef,
                            id,
                            format!("{name} points to a missing #{r}"),
                        ),
                        Some(n) if n > 1 => push(
                            Rule::AriaRef,
                            id,
                            format!("{name} points to #{r}, which {n} elements share"),
                        ),
                        _ => {}
                    }
                }
            }
        }
        if t == "label"
            && let Some(target) = attr(node, "for")
        {
            match tree.ids.get(target) {
                None => push(
                    Rule::AriaRef,
                    id,
                    format!("for points to a missing #{target}"),
                ),
                Some(v) if !v.iter().any(|&c| tree.node(c).is_some_and(labelable)) => push(
                    Rule::AriaRef,
                    id,
                    format!("for points to #{target}, which is not a form control"),
                ),
                _ => {}
            }
        }
        if let Some(t) = attr(node, "tabindex").and_then(|v| v.trim().parse::<i32>().ok())
            && t > 0
        {
            push(Rule::Tabindex, id, format!("tabindex=\"{t}\""));
        }
        if attr(node, "aria-hidden") == Some("true") && !tree.css_hidden(id) {
            let mut stack = vec![id];
            while let Some(i) = stack.pop() {
                let Some(n) = tree.node(i) else { continue };
                if n.is_element() && focusable(n) && !tree.css_hidden(i) {
                    push(
                        Rule::AriaHiddenFocus,
                        i,
                        "focusable inside aria-hidden=\"true\"".into(),
                    );
                    break;
                }
                stack.extend(n.children.iter().copied());
            }
        }
        if tree.excluded(id) {
            continue;
        }
        if let Some(explicit) = attr(node, "role") {
            let tokens: Vec<String> = explicit
                .split_ascii_whitespace()
                .map(str::to_ascii_lowercase)
                .collect();
            if !tokens.is_empty() && !tokens.iter().any(|r| ROLES.contains(&r.as_str())) {
                push(Rule::AriaRole, id, format!("unknown role \"{explicit}\""));
            }
        }
        let role = tree.role(id);
        if let (Some(r), Some(explicit)) = (&role, attr(node, "role"))
            && explicit.to_ascii_lowercase().contains(r.as_str())
            && let Some((_, required)) = REQUIRED.iter().find(|(name, _)| name == r)
        {
            let native = matches!(
                (r.as_str(), tag(node)),
                ("checkbox" | "radio" | "switch", "input")
                    | ("heading", "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
                    | ("option", "option")
            );
            for a in *required {
                if !native && attr(node, a).is_none() {
                    push(Rule::AriaRole, id, format!("role=\"{r}\" without {a}"));
                }
            }
        }
        if let Some(r) = &role
            && let Some((_, parents)) = CONTEXT.iter().find(|(name, _)| name == r)
            && !tree.context_ok(id, parents)
        {
            push(
                Rule::AriaRole,
                id,
                format!("{r} outside {}", parents.join(" or ")),
            );
        }
        if let Some(r) = &role
            && NAMED.contains(&r.as_str())
        {
            let name = tree.name(id);
            if name.is_empty() {
                if t == "img" && attr(node, "alt").is_none() && !tree.uses_aria_label(id) {
                    push(Rule::ImgAlt, id, "no alt attribute".into());
                } else {
                    push(Rule::NoName, id, format!("{r} with no accessible name"));
                }
            } else if WIDGETS.contains(&r.as_str())
                && tree.uses_aria_label(id)
                && let Some(visible) = tree.visible_label(id, model)
                && !contains_words(&name, &visible)
            {
                push(
                    Rule::LabelInName,
                    id,
                    format!("name \"{name}\" does not contain the visible label \"{visible}\""),
                );
            }
        }
        if t == "iframe" && tree.name(id).is_empty() {
            push(Rule::NoName, id, "iframe with no title".into());
        }
        if matches!(t, "a" | "button") && (t == "button" || attr(node, "href").is_some()) {
            let mut stack: Vec<NodeId> = node.children.iter().copied().collect();
            while let Some(i) = stack.pop() {
                let Some(n) = tree.node(i) else { continue };
                if n.is_element() && interactive(n) {
                    push(
                        Rule::NestedInteractive,
                        i,
                        format!("{} inside {}", tag(n), t),
                    );
                    break;
                }
                stack.extend(n.children.iter().copied());
            }
        }
        if role.as_deref() == Some("heading") {
            let level = attr(node, "aria-level")
                .and_then(|l| l.parse::<u32>().ok())
                .or_else(|| t.strip_prefix('h').and_then(|l| l.parse().ok()))
                .unwrap_or(2);
            headings.push((id, level));
        }
        if role.as_deref() == Some("main") {
            mains += 1;
        }
    }
    for pair in headings.windows(2) {
        let ((_, a), (id, b)) = (pair[0], pair[1]);
        if b > a + 1 {
            push(Rule::HeadingOrder, id, format!("h{b} after h{a}"));
        }
    }
    if let Some(root) = root {
        let node = page.doc.get_node(root);
        if node
            .and_then(|n| attr(n, "lang"))
            .is_none_or(|l| l.trim().is_empty())
        {
            push(Rule::PageLang, root, "<html> without lang".into());
        }
        let titled = elements.iter().any(|&id| {
            page.doc
                .get_node(id)
                .is_some_and(|n| tag(n) == "title" && !n.text_content().trim().is_empty())
        });
        if !titled {
            push(Rule::PageTitle, root, "no <title>".into());
        }
        if mains == 0 {
            push(Rule::Landmarks, root, "no main landmark".into());
        } else if mains > 1 {
            push(Rule::Landmarks, root, format!("{mains} main landmarks"));
        }
    }
    out
}

impl Tree<'_> {
    fn ancestor_tag(&self, id: NodeId, name: &str) -> bool {
        let mut current = self.node(id).and_then(|n| n.parent);
        while let Some(i) = current {
            let Some(n) = self.node(i) else { break };
            if tag(n) == name {
                return true;
            }
            current = n.parent;
        }
        false
    }

    fn context_ok(&self, id: NodeId, parents: &[&str]) -> bool {
        let mut current = self.node(id).and_then(|n| n.parent);
        while let Some(i) = current {
            let Some(n) = self.node(i) else { break };
            if n.is_element() {
                match self.role(i).as_deref() {
                    Some(r) if parents.contains(&r) => return true,
                    None | Some("generic" | "none" | "presentation") => {}
                    Some(_) => return false,
                }
            }
            current = n.parent;
        }
        false
    }

    /// The text a sighted user reads as the control's label.
    fn visible_label(&self, id: NodeId, model: &Model) -> Option<String> {
        let node = self.node(id)?;
        let sources: Vec<NodeId> = if labelable(node) && tag(node) != "button" {
            self.labels.get(&id)?.clone()
        } else {
            vec![id]
        };
        let mut text = String::new();
        for source in sources {
            let mut stack = vec![source];
            while let Some(i) = stack.pop() {
                let Some(n) = self.node(i) else { continue };
                if n.is_text_node() {
                    let shown = n
                        .parent
                        .and_then(|p| model.index.get(&p))
                        .is_some_and(|&e| {
                            let e = &model.elements[e];
                            e.painted
                                && e.hard_clip
                                    .is_none_or(|(c, _)| c.width > 2.0 && c.height > 2.0)
                        });
                    if shown {
                        text.push(' ');
                        text.push_str(&n.text_content());
                    }
                    continue;
                }
                stack.extend(n.children.iter().rev().copied());
            }
        }
        let text = normalize(&text);
        (text.chars().any(char::is_alphanumeric)).then_some(text)
    }
}

/// WCAG 2.5.3: the visible words appear in the name, in order.
fn contains_words(name: &str, visible: &str) -> bool {
    let words = |s: &str| -> Vec<String> {
        s.split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(str::to_lowercase)
            .collect()
    };
    let (name, visible) = (words(name), words(visible));
    if visible.is_empty() {
        return true;
    }
    name.windows(visible.len()).any(|w| w == visible.as_slice())
}

pub fn check_page(
    source: &crate::page::Source,
    relative: &std::path::Path,
    viewports: &[crate::page::Size],
    options: &Options,
) -> anyhow::Result<crate::layout::PageLayout> {
    let mut page = Page::load_as(source, relative, None, options.device)?;
    let mut warnings = Vec::new();
    if let Some(status) = page.status.filter(|s| !(200..300).contains(s)) {
        warnings.push(format!("HTTP status {status}"));
    }
    let mut found = Vec::new();
    for (index, &size) in viewports.iter().enumerate() {
        page.resolve_at(size);
        let model = Model::new(&page, size, &[]);
        found.extend(
            hits(&page, &model, options)
                .into_iter()
                .map(|h| (index, None, h)),
        );
        if options.on(Rule::ReadingOrder) {
            found.extend(
                reading_order(&page, &model)
                    .into_iter()
                    .map(|h| (index, None, h)),
            );
        }
    }
    warnings.append(&mut page.warnings);
    Ok(crate::layout::finish(
        &page,
        relative.display().to_string(),
        found,
        &HashMap::new(),
        Vec::new(),
        warnings,
        viewports.len(),
    ))
}

/// Flex and grid containers whose CSS shows their content in another order
/// than the DOM, which screen readers and the Tab key follow.
fn reading_order(page: &Page, model: &Model) -> Vec<Hit> {
    let mut children: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, e) in model.elements.iter().enumerate() {
        if let Some(p) = e.parent
            && e.painted
            && !e.layered
        {
            children.entry(p).or_default().push(i);
        }
    }
    let mut parents: Vec<usize> = children.keys().copied().collect();
    parents.sort_unstable();
    let mut out = Vec::new();
    for parent in parents {
        let e = &model.elements[parent];
        let Some(styles) = page.computed(e.node) else {
            continue;
        };
        let get = |id| {
            styles.computed_value_to_string(style::properties::PropertyDeclarationId::Longhand(id))
        };
        use style::properties::LonghandId as L;
        let display = get(L::Display);
        if !display.contains("flex") && !display.contains("grid") {
            continue;
        }
        let kids: Vec<usize> = children[&parent]
            .iter()
            .copied()
            .filter(|&k| {
                page.doc
                    .get_node(model.elements[k].node)
                    .is_some_and(|n| !n.text_content().trim().is_empty())
            })
            .collect();
        if kids.len() < 2 {
            continue;
        }
        let reorders = get(L::FlexDirection).ends_with("-reverse")
            || get(L::FlexWrap) == "wrap-reverse"
            || get(L::GridAutoFlow).contains("dense")
            || kids.iter().any(|&k| {
                page.computed(model.elements[k].node).is_some_and(|s| {
                    let v = |id| {
                        s.computed_value_to_string(
                            style::properties::PropertyDeclarationId::Longhand(id),
                        )
                    };
                    v(L::Order) != "0"
                        || (display.contains("grid")
                            && (v(L::GridRowStart) != "auto" || v(L::GridColumnStart) != "auto"))
                })
            });
        if !reorders {
            continue;
        }
        let rect = |k: usize| model.elements[k].rect;
        let mut visual = kids.clone();
        visual.sort_by(|&a, &b| {
            let (ra, rb) = (rect(a), rect(b));
            let same_row = ra.y < rb.bottom() && rb.y < ra.bottom();
            if same_row {
                ra.x.total_cmp(&rb.x)
            } else {
                ra.y.total_cmp(&rb.y)
            }
        });
        if visual != kids {
            out.push(Hit {
                rule: Rule::ReadingOrder,
                severity: Severity::Unverified,
                key: e.key.clone(),
                label: e.label.clone(),
                subject: "CSS shows its content in another order than the DOM".into(),
                margin: None,
                detail: Detail::default(),
            });
        }
    }
    out
}

pub(crate) fn aria_hidden(page: &Page, id: NodeId) -> bool {
    let mut current = Some(id);
    while let Some(i) = current {
        let Some(node) = page.doc.get_node(i) else {
            break;
        };
        if node.is_element()
            && (attr(node, "aria-hidden") == Some("true") || attr(node, "inert").is_some())
        {
            return true;
        }
        current = node.parent;
    }
    false
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct AxNode {
    pub path: String,
    pub element: String,
    pub role: String,
    pub name: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub states: Vec<String>,
    pub depth: usize,
}

impl Tree<'_> {
    fn states(&self, node: &Node, role: &str) -> Vec<String> {
        let mut out = Vec::new();
        let a = |name: &str| attr(node, name);
        if role == "heading" {
            let level = a("aria-level")
                .map(str::to_string)
                .or_else(|| tag(node).strip_prefix('h').map(str::to_string));
            if let Some(level) = level {
                out.push(format!("level {level}"));
            }
        }
        let checked = a("aria-checked").map(str::to_string).or_else(|| {
            (tag(node) == "input").then(|| {
                if a("checked").is_some() {
                    "true"
                } else {
                    "false"
                }
                .to_string()
            })
        });
        if matches!(
            role,
            "checkbox" | "radio" | "switch" | "menuitemcheckbox" | "menuitemradio"
        ) && let Some(c) = checked
        {
            out.push(if c == "true" {
                "checked".into()
            } else {
                "not checked".into()
            });
        }
        if let Some(e) = a("aria-expanded") {
            out.push(if e == "true" { "expanded" } else { "collapsed" }.into());
        } else if tag(node) == "summary"
            && let Some(details) = node.parent.and_then(|p| self.node(p))
        {
            out.push(
                if attr(details, "open").is_some() {
                    "expanded"
                } else {
                    "collapsed"
                }
                .into(),
            );
        }
        for (attribute, state) in [
            ("aria-selected", "selected"),
            ("aria-pressed", "pressed"),
            ("aria-required", "required"),
            ("aria-invalid", "invalid"),
        ] {
            if a(attribute) == Some("true") {
                out.push(state.into());
            }
        }
        if let Some(c) = a("aria-current").filter(|c| *c != "false") {
            out.push(format!("current {c}"));
        }
        let native_disabled = matches!(tag(node), "button" | "input" | "select" | "textarea")
            && a("disabled").is_some();
        if native_disabled || a("aria-disabled") == Some("true") {
            out.push("disabled".into());
        }
        if matches!(tag(node), "input" | "select" | "textarea") && a("required").is_some() {
            out.push("required".into());
        }
        out.dedup();
        out
    }
}

/// The accessibility tree in document order: elements with a role or a name,
/// generic containers flattened away.
pub fn tree(page: &Page) -> Vec<AxNode> {
    let tree = Tree::new(page);
    let names = page.names();
    let mut out = Vec::new();
    walk_tree(&tree, names, page.doc.root_node().id, 0, &mut out);
    out
}

fn walk_tree(
    tree: &Tree,
    names: &HashMap<NodeId, (String, String)>,
    id: NodeId,
    depth: usize,
    out: &mut Vec<AxNode>,
) {
    let Some(node) = tree.node(id) else { return };
    let mut depth = depth;
    if node.is_element() {
        if tag(node) == "head" || tree.excluded(id) {
            return;
        }
        let role = tree
            .role(id)
            .filter(|r| !matches!(r.as_str(), "none" | "presentation" | "generic"));
        if let (Some(role), Some((path, element))) = (role, names.get(&id)) {
            out.push(AxNode {
                path: path.clone(),
                element: element.clone(),
                name: tree.name(id),
                states: tree.states(node, &role),
                role,
                depth,
            });
            depth += 1;
        }
    }
    for &child in node.children.iter() {
        walk_tree(tree, names, child, depth, out);
    }
}
