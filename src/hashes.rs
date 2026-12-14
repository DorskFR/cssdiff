use anyhow::{Result, bail};

/// `#` is the hash and is removed, `*` is kept. A pattern without `*` drops
/// the whole name. Patterns starting with `data-` match attribute names.
pub const DEFAULTS: [&str; 6] = [
    "svelte-#",
    "astro-#",
    "_*_#",
    "*_*__#",
    "data-v-#",
    "data-astro-cid-#",
];

#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    Literal(String),
    Keep,
    Hash,
}

#[derive(Debug, Clone)]
struct Pattern {
    source: String,
    parts: Vec<Part>,
}

impl Pattern {
    fn parse(source: &str) -> Result<Pattern> {
        let mut parts = Vec::new();
        for c in source.chars() {
            match c {
                '*' | '#' => {
                    if matches!(parts.last(), Some(Part::Keep | Part::Hash)) {
                        bail!(
                            "hash class pattern {source:?}: `*` and `#` must be separated by text"
                        );
                    }
                    parts.push(if c == '*' { Part::Keep } else { Part::Hash });
                }
                c if name_char(c) => match parts.last_mut() {
                    Some(Part::Literal(s)) => s.push(c),
                    _ => parts.push(Part::Literal(c.to_string())),
                },
                c => bail!("hash class pattern {source:?}: {c:?} is not allowed in a class name"),
            }
        }
        if !parts.contains(&Part::Hash) {
            bail!("hash class pattern {source:?}: `#` marks the hash and is required");
        }
        Ok(Pattern {
            source: source.to_string(),
            parts,
        })
    }

    fn attribute(&self) -> bool {
        self.source.starts_with("data-")
    }

    fn apply(&self, name: &str) -> Option<String> {
        let mut kept = Vec::new();
        if !matches(&self.parts, name, &mut kept) {
            return None;
        }
        if !self.parts.contains(&Part::Keep) {
            return Some(String::new());
        }
        Some(
            kept.concat()
                .trim_matches(|c| c == '_' || c == '-')
                .to_string(),
        )
    }
}

fn name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-' || !c.is_ascii()
}

fn matches<'a>(parts: &[Part], name: &'a str, kept: &mut Vec<&'a str>) -> bool {
    let Some((first, rest)) = parts.split_first() else {
        return name.is_empty();
    };
    match first {
        Part::Literal(lit) => {
            let Some(tail) = name.strip_prefix(lit.as_str()) else {
                return false;
            };
            kept.push(&name[..lit.len()]);
            if matches(rest, tail, kept) {
                return true;
            }
            kept.pop();
            false
        }
        Part::Keep | Part::Hash => {
            let ends: Vec<usize> = name.char_indices().map(|(i, c)| i + c.len_utf8()).collect();
            let lazy = *first == Part::Keep;
            let order: Vec<usize> = if lazy {
                ends
            } else {
                ends.into_iter().rev().collect()
            };
            for end in order {
                if *first == Part::Keep {
                    kept.push(&name[..end]);
                }
                if matches(rest, &name[end..], kept) {
                    return true;
                }
                if *first == Part::Keep {
                    kept.pop();
                }
            }
            false
        }
    }
}

#[derive(Debug, Clone)]
pub struct Hashes {
    patterns: Vec<Pattern>,
}

impl Default for Hashes {
    fn default() -> Hashes {
        Hashes {
            patterns: DEFAULTS
                .iter()
                .map(|p| Pattern::parse(p).expect("default patterns parse"))
                .collect(),
        }
    }
}

static DEFAULT: std::sync::LazyLock<Hashes> = std::sync::LazyLock::new(Hashes::default);

impl Hashes {
    pub fn defaults() -> &'static Hashes {
        &DEFAULT
    }

    pub fn new(extra: &[String]) -> Result<Hashes> {
        let mut out = Hashes::default();
        out.extend(extra)?;
        Ok(out)
    }

    pub fn extend(&mut self, extra: &[String]) -> Result<()> {
        for p in extra {
            if !self.patterns.iter().any(|q| q.source == *p) {
                self.patterns.push(Pattern::parse(p)?);
            }
        }
        Ok(())
    }

    pub fn extra(&self) -> Vec<String> {
        self.patterns
            .iter()
            .map(|p| p.source.clone())
            .filter(|p| !DEFAULTS.contains(&p.as_str()))
            .collect()
    }

    fn rename(&self, name: &str, attribute: bool) -> Option<String> {
        self.patterns
            .iter()
            .filter(|p| p.attribute() == attribute)
            .find_map(|p| p.apply(name))
    }

    pub fn class(&self, name: &str) -> Option<String> {
        match self.rename(name, false) {
            Some(s) if s.is_empty() => None,
            Some(s) => Some(s),
            None => Some(name.to_string()),
        }
    }

    pub fn normalise(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(c) = rest.chars().next() {
            if !name_char(c) {
                out.push(c);
                rest = &rest[c.len_utf8()..];
                continue;
            }
            let end = rest.find(|c| !name_char(c)).unwrap_or(rest.len());
            let (name, tail) = rest.split_at(end);
            rest = tail;
            if out.ends_with('.') {
                match self.rename(name, false) {
                    Some(s) if s.is_empty() => {
                        out.pop();
                    }
                    Some(s) => out.push_str(&s),
                    None => out.push_str(name),
                }
                continue;
            }
            match self.rename(name, true) {
                Some(_) if out.ends_with('[') => {
                    out.pop();
                    rest = rest.find(']').map_or("", |i| &rest[i + 1..]);
                }
                Some(_) => {}
                None => out.push_str(name),
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn norm(text: &str) -> String {
        Hashes::default().normalise(text)
    }

    #[test]
    fn svelte_classes_go() {
        assert_eq!(
            norm("overlaps html > body > div.card.svelte-1n46o8q > p"),
            "overlaps html > body > div.card > p"
        );
        assert_eq!(norm("button.svelte-xyzab"), "button");
    }

    #[test]
    fn css_module_hashes_go_and_the_local_name_stays() {
        assert_eq!(norm("div._card_1lqx6_1"), "div.card");
        assert_eq!(norm("a.Button_primary__3xQ7v"), "a.Button_primary");
        assert_eq!(norm("a.Button__primary___3xQ7v"), "a.Button__primary");
        assert_eq!(
            norm("li.card__title.card__title--big"),
            "li.card__title.card__title--big",
            "BEM names are not hashes"
        );
    }

    #[test]
    fn vue_and_astro_attributes_and_astro_classes_go() {
        assert_eq!(norm("p[data-v-7ba5bd90] > a"), "p > a");
        assert_eq!(norm("section[data-astro-cid-j7pv25f6]"), "section");
        assert_eq!(norm("h1.title.astro-J7PV25F6"), "h1.title");
        assert_eq!(norm("a[data-testid=\"save\"]"), "a[data-testid=\"save\"]");
    }

    #[test]
    fn words_outside_class_names_are_kept() {
        assert_eq!(
            norm("same text as \"svelte-kit rocks\""),
            "same text as \"svelte-kit rocks\""
        );
    }

    #[test]
    fn extra_patterns_add_to_the_defaults() {
        let h = Hashes::new(&["css-#".into(), "*-#".into()]).unwrap();
        assert_eq!(h.normalise("div.css-1x2y3z.svelte-abc"), "div");
        assert_eq!(h.extra(), ["css-#", "*-#"]);
        assert!(Hashes::new(&["css-x".into()]).is_err());
        assert!(Hashes::new(&["*#".into()]).is_err());
        assert!(Hashes::new(&["a.#".into()]).is_err());
    }
}
