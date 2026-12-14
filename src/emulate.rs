//! What Blitz cannot evaluate, rewritten in the CSS before Stylo parses it.
//!
//! Its Stylo device is a desktop with a mouse (`pointer: fine`, `hover: hover`)
//! and cannot be changed. For a touch device, the interaction media features
//! (https://www.w3.org/TR/mediaqueries-4/#mf-interaction) become features that
//! are always true or always false.
//!
//! It never matches `:focus-visible` and `:focus-within`. cssdiff focuses as a
//! keyboard does, where `:focus-visible` matches wherever `:focus` does, so it
//! becomes `:focus`. `:focus-within` becomes `:is(:focus, [FOCUS_WITHIN=on])`, of
//! the same specificity, with the attribute `on` on the focused element's ancestors.

use std::borrow::Cow;

pub const FOCUS_WITHIN: &str = "data-cssdiff-focus-within";

const TRUE: &str = "(min-width: 0px)";
const FALSE: &str = "(max-width: 0px)";

fn on_touch(feature: &str) -> Option<bool> {
    let compact: String = feature
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_ascii_lowercase();
    let (name, value) = match compact.split_once(':') {
        Some((n, v)) => (n.to_string(), Some(v.to_string())),
        None => (compact, None),
    };
    let name = name.strip_prefix("any-").unwrap_or(&name);
    match (name, value.as_deref()) {
        ("hover", None | Some("hover")) => Some(false),
        ("hover", Some("none")) => Some(true),
        ("pointer", None | Some("coarse")) => Some(true),
        ("pointer", Some("fine" | "none")) => Some(false),
        _ => None,
    }
}

pub fn touch(css: &str) -> Cow<'_, str> {
    let lower = css.to_ascii_lowercase();
    if !lower.contains("hover") && !lower.contains("pointer") {
        return Cow::Borrowed(css);
    }
    let mut out = String::with_capacity(css.len());
    let mut copied = 0;
    let mut from = 0;
    while let Some(at) = lower[from..].find('@').map(|i| from + i) {
        from = at + 1;
        let rest = &lower[at + 1..];
        if !(rest.starts_with("media") || rest.starts_with("import")) {
            continue;
        }
        let end = lower[at..].find(['{', ';']).map_or(css.len(), |i| at + i);
        let mut cursor = at;
        while let Some(open) = lower[cursor..end].find('(').map(|i| cursor + i) {
            let Some(close) = lower[open..end].find(')').map(|i| open + i) else {
                break;
            };
            let inner = &css[open + 1..close];
            if inner.contains('(') {
                cursor = open + 1;
                continue;
            }
            if let Some(value) = on_touch(inner) {
                out.push_str(&css[copied..open]);
                out.push_str(if value { TRUE } else { FALSE });
                copied = close + 1;
            }
            cursor = close + 1;
        }
        from = end;
    }
    if copied == 0 {
        return Cow::Borrowed(css);
    }
    out.push_str(&css[copied..]);
    Cow::Owned(out)
}

pub fn focus(css: &str) -> Cow<'_, str> {
    let lower = css.to_ascii_lowercase();
    if !lower.contains(":focus-") {
        return Cow::Borrowed(css);
    }
    let mut out = String::with_capacity(css.len());
    let mut copied = 0;
    for (i, _) in lower.match_indices(":focus-") {
        if i < copied {
            continue;
        }
        let rest = &lower[i + 7..];
        let len = if rest.starts_with("visible") {
            7
        } else if rest.starts_with("within") {
            6
        } else {
            continue;
        };
        let end = i + 7 + len;
        if lower[end..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            continue;
        }
        out.push_str(&css[copied..i]);
        if len == 7 {
            out.push_str(":focus");
        } else {
            out.push_str(":is(:focus, [");
            out.push_str(FOCUS_WITHIN);
            out.push_str("=on])");
        }
        copied = end;
    }
    if copied == 0 {
        return Cow::Borrowed(css);
    }
    out.push_str(&css[copied..]);
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interaction_features_evaluate_as_a_phone() {
        assert_eq!(
            touch(
                "@media (hover: hover) and (POINTER:fine) { a {} } @media (any-hover:none), (pointer) { b {} }"
            ),
            "@media (max-width: 0px) and (max-width: 0px) { a {} } @media (min-width: 0px), (min-width: 0px) { b {} }"
        );
    }

    #[test]
    fn other_features_and_selectors_are_left_alone() {
        let css = "@media (min-width: 40em) { a:hover { cursor: pointer } } .pointer:hover {}";
        assert_eq!(touch(css), css);
    }

    #[test]
    fn focus_pseudo_classes_become_matchable() {
        assert_eq!(
            focus("a:FOCUS-VISIBLE, .m:focus-within > ul, b:focus, c:focus-visibleish {}"),
            "a:focus, .m:is(:focus, [data-cssdiff-focus-within=on]) > ul, b:focus, c:focus-visibleish {}"
        );
    }

    #[test]
    fn negation_keeps_its_meaning() {
        assert_eq!(
            touch("@media not all and (hover: hover) { a {} }"),
            "@media not all and (max-width: 0px) { a {} }"
        );
        assert_eq!(
            touch("@import url(\"t.css\") (pointer: coarse);"),
            "@import url(\"t.css\") (min-width: 0px);"
        );
    }
}
