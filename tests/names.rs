use std::path::Path;
use std::process::Command;

use cssdiff::Size;
use cssdiff::page::{Page, Source, State};

const HTML: &str = r#"<!doctype html><html><head><meta charset="utf-8"><style>
:root { --fg: #222; --bg: #fff; }
:root.dark, :root[data-theme=night] { --fg: #ddd; --bg: #111; }
body { margin: 0; color: var(--fg); background: var(--bg); }
.card { width: 320px; padding: 8px; }
.card:hover::after { content: "more"; color: #bbb; }
.card a:focus { outline: 2px solid #ccc; }
@media (max-width: 500px) { .card::before { content: "narrow"; color: #eee; } }
</style></head><body>
<main id=m><div class=card><a href=#x>Card one</a></div><div class="card two"><a href=#y>Card two</a></div></main>
</body></html>"#;

fn site() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("index.html"), HTML).unwrap();
    dir
}

fn load(dir: &Path) -> Page {
    let source = Source::Dir {
        root: dir.to_path_buf(),
        base: String::new(),
    };
    let mut page = Page::load(&source, Path::new("index.html"), None).unwrap();
    page.resolve_at(Size {
        width: 1000,
        height: 800,
    });
    page
}

fn sorted(page: &Page) -> Vec<(String, String)> {
    let mut names: Vec<_> = page.names().values().cloned().collect();
    names.sort();
    names
}

#[test]
fn names_survive_a_restyle_that_keeps_their_inputs() {
    let dir = site();
    let mut page = load(dir.path());
    let before = sorted(&page);
    let buffer = page.names().values().next().unwrap().0.as_ptr();
    page.restyle_damaged();
    assert_eq!(sorted(&page), before);
    assert!(
        page.names().values().any(|(key, _)| key.as_ptr() == buffer),
        "names were rebuilt"
    );
}

#[test]
fn names_follow_pseudo_elements_and_classes_across_restyles() {
    let dir = site();
    let mut page = load(dir.path());
    let has = |page: &Page, label: &str| page.names().values().any(|(_, l)| l == label);
    assert!(!has(&page, "html > body > main#m > div.card::after"));
    page.force_state(State::Hover, true);
    assert!(has(&page, "html > body > main#m > div.card::after"));
    assert!(has(&page, "html > body > main#m > div.card.two[2]::after"));
    page.force_state(State::Hover, false);
    assert!(!has(&page, "html > body > main#m > div.card::after"));
    page.resolve_at(Size {
        width: 400,
        height: 800,
    });
    assert!(has(&page, "html > body > main#m > div.card::before"));
    page.set_root_attr("class", Some("dark"));
    page.restyle();
    assert!(has(&page, "html.dark"));
    assert_eq!(sorted(&page), sorted(&load_fresh(dir.path(), 400, "dark")));
}

fn load_fresh(dir: &Path, width: u32, class: &str) -> Page {
    let source = Source::Dir {
        root: dir.to_path_buf(),
        base: String::new(),
    };
    let mut page = Page::load(&source, Path::new("index.html"), None).unwrap();
    page.set_root_attr("class", Some(class));
    page.resolve_at(Size { width, height: 800 });
    page
}

#[test]
fn layout_output_is_identical_with_and_without_the_name_cache() {
    let dir = site();
    let run = |cache: bool| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_cssdiff"));
        command.args([
            "layout",
            "--json",
            "-v",
            "400x800,1000x800",
            "--theme",
            "dark,night:data-theme=night",
            "--state",
            "hover,focus,active",
        ]);
        command.arg(dir.path());
        if !cache {
            command.env("CSSDIFF_NO_NAME_CACHE", "1");
        }
        let out = command.output().unwrap();
        assert!(out.status.code().is_some(), "{out:?}");
        out.stdout
    };
    let cached = run(true);
    assert!(String::from_utf8_lossy(&cached).contains("div.card"));
    assert_eq!(
        String::from_utf8(cached).unwrap(),
        String::from_utf8(run(false)).unwrap()
    );
}
