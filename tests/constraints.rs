use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

const WIDTHS: &str = "320x900,639x900,640x900,641x900,1440x900";

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

struct Run {
    code: i32,
    report: Value,
    stdout: String,
    stderr: String,
}

fn cssdiff(args: &[&str]) -> Run {
    let out = Command::new(env!("CARGO_BIN_EXE_cssdiff"))
        .args(args)
        .output()
        .unwrap();
    Run {
        code: out.status.code().unwrap(),
        report: serde_json::from_slice(&out.stdout).unwrap_or(Value::Null),
        stdout: String::from_utf8(out.stdout).unwrap(),
        stderr: String::from_utf8(out.stderr).unwrap(),
    }
}

/// `(rule, element, subject, condition)` of every finding.
fn found(run: &Run) -> Vec<(String, String, String, Option<String>)> {
    run.report["pages"]
        .as_array()
        .unwrap_or(&Vec::new())
        .iter()
        .flat_map(|p| p["findings"].as_array().unwrap().clone())
        .map(|f| {
            let s = |k: &str| f[k].as_str().unwrap().to_string();
            (
                s("rule"),
                s("element"),
                s("subject"),
                f["condition"].as_str().map(str::to_string),
            )
        })
        .collect()
}

fn of_rule(run: &Run, rule: &str) -> Vec<(String, String, Option<String>)> {
    found(run)
        .into_iter()
        .filter(|f| f.0 == rule)
        .map(|(_, element, subject, condition)| (element, subject, condition))
        .collect()
}

struct Site {
    dir: tempfile::TempDir,
}

impl Site {
    fn new(css: &str, body: &str, config: &str) -> Site {
        let dir = tempfile::tempdir().unwrap();
        let fonts = dir.path().join("fonts");
        std::fs::create_dir_all(&fonts).unwrap();
        for font in ["DejaVuSans-Latin.ttf", "NotoSansJP-Subset.otf"] {
            std::fs::copy(fixtures().join("fonts").join(font), fonts.join(font)).unwrap();
        }
        let html = format!(
            r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><style>
@font-face {{ font-family: "Site"; src: url("fonts/DejaVuSans-Latin.ttf"); }}
@font-face {{ font-family: "Site"; src: url("fonts/NotoSansJP-Subset.otf"); unicode-range: U+3000-9FFF; }}
body {{ margin: 0; font: 16px/1.4 "Site"; }}
button {{ font: inherit; min-width: 44px; min-height: 44px; }}
{css}
</style></head><body>{body}</body></html>"#
        );
        std::fs::write(dir.path().join("index.html"), html).unwrap();
        std::fs::write(dir.path().join("constraints.json"), config).unwrap();
        Site { dir }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn layout(&self, args: &[&str]) -> Run {
        let config = self.path().join("constraints.json");
        let site = self.path().join("index.html");
        let mut all = vec![
            "layout",
            "--json",
            "--config",
            config.to_str().unwrap(),
            "-v",
            WIDTHS,
        ];
        all.extend_from_slice(args);
        all.push(site.to_str().unwrap());
        cssdiff(&all)
    }
}

fn album(file: &str, args: &[&str]) -> Run {
    let dir = fixtures().join("constraints");
    let fonts = fixtures().join("fonts");
    let config = dir.join("album.json");
    let page = dir.join(file);
    let mut all = vec![
        "layout",
        "--json",
        "-v",
        WIDTHS,
        "--font-dir",
        fonts.to_str().unwrap(),
    ];
    all.extend_from_slice(args);
    if !args.contains(&"--no-config") {
        all.extend(["--config", config.to_str().unwrap()]);
    }
    all.retain(|a| *a != "--no-config");
    all.push(page.to_str().unwrap());
    cssdiff(&all)
}

#[test]
fn album_with_equal_heights_still_fails_on_action_rows_and_repeated_title() {
    let good = album("album-good.html", &[]);
    assert_eq!(good.code, 0, "{}\n{}", good.report, good.stderr);
    assert_eq!(found(&good), vec![]);

    let equal = album("album-bad-equal.html", &[]);
    assert_eq!(equal.code, 1, "{}", equal.stderr);
    let rules: Vec<String> = found(&equal).into_iter().map(|f| f.0).collect();
    assert_eq!(rules, ["action-rows", "unique-text"], "{}", equal.report);
    let finding = &equal.report["pages"][0]["findings"][0];
    assert_eq!(finding["element"], "html > body > main");
    assert_eq!(finding["subject"], "4 rows of actions, max 2");
    assert_eq!(finding["role"], "album actions");
    assert_eq!(finding["selector"], "main");
    assert_eq!(finding["measured"], 4.0);
    assert_eq!(finding["allowed"], 2.0);
    assert_eq!(finding["widths"], serde_json::json!([[320, 1440]]));
    assert_eq!(
        of_rule(&equal, "unique-text"),
        [(
            "html > body > main > h1".to_string(),
            "same text as html > body > header > span".to_string(),
            None
        )]
    );

    let bad = album("album-bad.html", &[]);
    let rules: Vec<String> = found(&bad).into_iter().map(|f| f.0).collect();
    assert_eq!(rules, ["action-rows", "unique-text", "row-mismatch"]);

    let only = album("album-bad-equal.html", &["--fail-on", "unique-text"]);
    assert_eq!(only.code, 1);
    let other = album("album-bad-equal.html", &["--fail-on", "contrast"]);
    assert_eq!(other.code, 0, "{}", other.stderr);
    assert!(other.stderr.contains("2 error(s) (2 non-blocking)"));
}

#[test]
fn constraint_rules_need_a_config() {
    let run = album("album-bad-equal.html", &["--no-config"]);
    assert_eq!(run.code, 0, "{}", run.report);
    assert_eq!(found(&run), vec![]);

    let list = cssdiff(&["layout", "--list-rules"]);
    for rule in [
        "action-rows",
        "repeated-action",
        "inset",
        "single-line",
        "unique-text",
    ] {
        assert!(
            list.stdout.contains(&format!("\n{rule:<16} error")),
            "{}",
            list.stdout
        );
    }
    assert!(list.stdout.contains("declared in --config"));
}

#[test]
fn config_errors_name_the_key() {
    let site = Site::new(
        "",
        "<p>a</p>",
        r#"{"constraints": {"action-rows": [{"scope": "main", "max": 2, "maxx": 3}]}}"#,
    );
    let run = site.layout(&[]);
    assert_eq!(run.code, 2);
    assert!(
        run.stderr.contains(
            "constraints.action-rows[0].maxx: unknown key (expected one of: name, scope, max, controls, ignore)"
        ),
        "{}",
        run.stderr
    );
    let site = Site::new(
        "",
        "<p>a</p>",
        r#"{"constraints": {"single-line": [{"selector": "nav a["}]}}"#,
    );
    let run = site.layout(&[]);
    assert_eq!(run.code, 2);
    assert!(
        run.stderr
            .contains("constraints.single-line[0].selector: invalid CSS selector"),
        "{}",
        run.stderr
    );
}

const REPEATED: &str =
    r#"{"constraints": {"repeated-actions": [{"name": "group", "scope": ".g"}]}}"#;

#[test]
fn ten_identical_play_actions_fail_unless_each_has_its_item() {
    let play = "<button>Play</button>".repeat(10);
    let site = Site::new("", &format!("<div class=g>{play}</div>"), REPEATED);
    let run = site.layout(&[]);
    assert_eq!(run.code, 1);
    assert_eq!(
        of_rule(&run, "repeated-action"),
        [(
            "html > body > div.g".to_string(),
            "\"Play\" 10 times, max 1".to_string(),
            None
        )]
    );

    let rows: String = (1..=10)
        .map(|i| format!("<li>Track {i} <button>Play</button></li>"))
        .collect();
    let site = Site::new("", &format!("<ul class=g>{rows}</ul>"), REPEATED);
    let run = site.layout(&[]);
    assert_eq!(of_rule(&run, "repeated-action"), []);

    let tracks = "<div class=track><button>Play</button></div>".repeat(10);
    let site = Site::new("", &format!("<div class=g>{tracks}</div>"), REPEATED);
    assert_eq!(of_rule(&site.layout(&[]), "repeated-action").len(), 1);
    let site = Site::new(
        "",
        &format!("<div class=g>{tracks}</div>"),
        r#"{"constraints": {"repeated-actions": [{"scope": ".g", "item": ".track"}]}}"#,
    );
    assert_eq!(of_rule(&site.layout(&[]), "repeated-action"), []);

    let targets = "<button data-target=a>Play</button><button data-target=b>Play</button>";
    let hidden = "<button>Play</button><button class=copy>Play</button>";
    let site = Site::new(
        ".copy { display: none }",
        &format!("<div class=g>{targets}</div><div class=g>{hidden}</div>"),
        REPEATED,
    );
    assert_eq!(of_rule(&site.layout(&[]), "repeated-action"), []);
}

#[test]
fn four_nested_insets_stack_past_the_max() {
    let config = r#"{"constraints": {"insets": [{"name": "content", "selector": ".c", "min": 16, "max": 24}]}}"#;
    let site = Site::new(
        "body { padding: 0 16px } .pad { padding: 0 16px }",
        "<div class=pad><div class=pad><div class=pad><div class=pad><p class=c>Deep</p></div></div></div></div><p class=c>Gutter</p>",
        config,
    );
    let run = site.layout(&[]);
    assert_eq!(run.code, 1);
    let deep = "html > body > div.pad > div.pad > div.pad > div.pad > p.c".to_string();
    assert_eq!(
        of_rule(&run, "inset"),
        [
            (deep.clone(), "left inset 80px, max 24px".into(), None),
            (deep, "right inset 80px, max 24px".into(), None)
        ]
    );
    let finding = &run.report["pages"][0]["findings"][0];
    assert_eq!(finding["measured"], 80.0);
    assert_eq!(finding["allowed"], 24.0);
    assert_eq!(finding["role"], "content");

    let site = Site::new("", "<p class=c>Flush</p>", config);
    assert_eq!(
        of_rule(&site.layout(&[]), "inset"),
        [
            (
                "html > body > p.c".to_string(),
                "left inset 0px, min 16px".to_string(),
                None
            ),
            (
                "html > body > p.c".to_string(),
                "right inset 0px, min 16px".to_string(),
                None
            )
        ]
    );
}

const NAV: &str = "<nav><a href=/l>Illinois</a></nav>";
const SINGLE: &str =
    r#"{"constraints": {"single-line": [{"name": "nav label", "scope": "nav", "selector": "a"}]}}"#;
const CLIPPED: &str =
    "nav a { display: block; width: 72px; font-size: 20px; white-space: nowrap; overflow: hidden }";

#[test]
fn single_line_label_fails_when_stressed_text_is_clipped() {
    let site = Site::new(CLIPPED, NAV, SINGLE);
    let run = site.layout(&[]);
    assert_eq!(of_rule(&run, "single-line"), [], "{}", run.report);
    for stress in ["long", "cjk"] {
        let run = site.layout(&["--stress", stress]);
        assert_eq!(
            of_rule(&run, "single-line"),
            [(
                "html > body > nav > a".to_string(),
                "clipped by html > body > nav > a".to_string(),
                Some(stress.to_string())
            )],
            "{stress}: {}",
            run.report
        );
        assert_eq!(run.code, 1);
    }
}

#[test]
fn single_line_label_fails_when_stressed_text_wraps() {
    let site = Site::new(
        "nav a { display: block; width: 72px; font-size: 20px }",
        NAV,
        SINGLE,
    );
    assert_eq!(of_rule(&site.layout(&[]), "single-line"), []);
    for stress in ["long", "cjk"] {
        let run = site.layout(&["--stress", stress]);
        let found = of_rule(&run, "single-line");
        assert_eq!(found.len(), 1, "{stress}: {}", run.report);
        assert!(found[0].1.starts_with("wraps onto "), "{found:?}");
        assert_eq!(found[0].2.as_deref(), Some(stress));
    }
}

#[test]
fn truncation_passes_only_where_the_role_allows_it() {
    let css = format!("{CLIPPED} nav a {{ text-overflow: ellipsis }}");
    let site = Site::new(&css, NAV, SINGLE);
    let run = site.layout(&["--stress", "long"]);
    assert_eq!(
        of_rule(&run, "single-line"),
        [(
            "html > body > nav > a".to_string(),
            "truncated by html > body > nav > a".to_string(),
            Some("long".into())
        )]
    );
    let site = Site::new(
        &css,
        NAV,
        r#"{"constraints": {"single-line": [{"scope": "nav", "selector": "a", "truncate": true}]}}"#,
    );
    let run = site.layout(&["--stress", "long,cjk"]);
    assert_eq!(of_rule(&run, "single-line"), [], "{}", run.report);
    assert_eq!(run.code, 0, "{}", run.report);
}

#[test]
fn single_line_text_must_not_run_into_its_icon() {
    let site = Site::new(
        "nav a { display: flex; width: 120px; white-space: nowrap } nav a span { flex: 0 0 40px; min-width: 0 } nav svg { flex: none; width: 20px; height: 20px }",
        "<nav><a href=/l><span>Library</span><svg viewBox='0 0 1 1'></svg></a></nav>",
        r#"{"constraints": {"single-line": [{"selector": "nav a span"}]}}"#,
    );
    let run = site.layout(&[]);
    let found = of_rule(&run, "single-line");
    assert!(
        found
            .iter()
            .any(|f| f.1 == "overlaps html > body > nav > a > svg"),
        "{}",
        run.report
    );
}

fn rows_fixture(name: &str) -> Run {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("fonts")).unwrap();
    std::fs::copy(
        fixtures().join("fonts/DejaVuSans-Latin.ttf"),
        dir.path().join("fonts/DejaVuSans-Latin.ttf"),
    )
    .unwrap();
    std::fs::copy(
        fixtures().join("rows").join(name),
        dir.path().join("index.html"),
    )
    .unwrap();
    let config = fixtures().join("rows/single-line.json");
    let page = dir.path().join("index.html");
    cssdiff(&[
        "layout",
        "--json",
        "--rule",
        "single-line",
        "--config",
        config.to_str().unwrap(),
        "-v",
        "390x844",
        page.to_str().unwrap(),
    ])
}

#[test]
fn a_label_and_its_count_side_by_side_are_one_line() {
    let run = rows_fixture("chips.html");
    assert_eq!(of_rule(&run, "single-line"), [], "{}", run.report);
    assert_eq!(run.code, 0, "{}", run.stderr);
}

#[test]
fn a_label_wrapping_beside_its_count_still_fails() {
    let run = rows_fixture("chips-wrap.html");
    let wraps: Vec<(String, String)> = of_rule(&run, "single-line")
        .into_iter()
        .filter(|f| f.1.starts_with("wraps"))
        .map(|f| (f.0, f.1))
        .collect();
    assert_eq!(
        wraps,
        [
            (
                "html > body > div.segments > button".to_string(),
                "wraps onto 3 lines".to_string()
            ),
            (
                "html > body > p > button".to_string(),
                "wraps onto 3 lines".to_string()
            ),
        ],
        "{}",
        run.report
    );
    assert_eq!(run.code, 1);
}

const LABELLED: &str = "<main><button><span class=label>A label long enough to wrap</span></button><button class=icon>An icon button long enough to wrap</button></main>";

#[test]
fn has_selects_like_page_css() {
    let css = "button { width: 80px }";
    let wraps = |config: &str| {
        let run = Site::new(css, LABELLED, config).layout(&[]);
        assert_ne!(run.code, 2, "{}", run.stderr);
        of_rule(&run, "single-line")
            .into_iter()
            .map(|f| (f.0, f.1))
            .collect::<Vec<_>>()
    };
    let first = (
        "html > body > main > button".to_string(),
        "wraps onto 4 lines".to_string(),
    );
    assert_eq!(
        wraps(
            r#"{"constraints": {"single-line": [{"name": "b", "selector": "button:has(.label)"}]}}"#
        ),
        std::slice::from_ref(&first)
    );
    assert_eq!(
        wraps(r#"{"constraints": {"single-line": [{"selector": "button:has(.icon, > .label)"}]}}"#),
        [first]
    );
    let others =
        wraps(r#"{"constraints": {"single-line": [{"selector": "button:not(:has(.label))"}]}}"#);
    assert_eq!(others.len(), 1, "{others:?}");
    assert_eq!(
        others[0].0, "html > body > main > button.icon[2]",
        "{others:?}"
    );
}

#[test]
fn has_scopes_a_constraint() {
    let body = "<nav class=a><a href=/a>Illinois</a></nav><nav class=b><a href=/b><b>Illinois</b></a></nav>";
    let css = "nav a { display: block; width: 72px; font-size: 20px }";
    let scoped = |scope: &str| {
        let config = format!(
            r#"{{"constraints": {{"single-line": [{{"scope": "{scope}", "selector": "a"}}]}}}}"#
        );
        let run = Site::new(css, body, &config).layout(&["--stress", "long"]);
        assert_ne!(run.code, 2, "{}", run.stderr);
        of_rule(&run, "single-line")
            .into_iter()
            .map(|f| f.0)
            .collect::<Vec<_>>()
    };
    assert_eq!(scoped("nav:has(b)"), ["html > body > nav.b[2] > a"]);
    assert_eq!(scoped("nav:not(:has(b))"), ["html > body > nav.a > a"]);
}

fn actions(page: &str, config: &str) -> Run {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("fonts")).unwrap();
    std::fs::copy(
        fixtures().join("fonts/DejaVuSans-Latin.ttf"),
        dir.path().join("fonts/DejaVuSans-Latin.ttf"),
    )
    .unwrap();
    let file = dir.path().join(page);
    std::fs::copy(fixtures().join("actions").join(page), &file).unwrap();
    let path = dir.path().join("constraints.json");
    std::fs::write(&path, config).unwrap();
    cssdiff(&[
        "layout",
        "--json",
        "--rule",
        "action-rows",
        "--config",
        path.to_str().unwrap(),
        "-v",
        WIDTHS,
        file.to_str().unwrap(),
    ])
}

fn action_rows(run: &Run) -> Vec<String> {
    assert_ne!(run.code, 2, "{}", run.stderr);
    of_rule(run, "action-rows")
        .into_iter()
        .map(|f| f.1)
        .collect()
}

fn configured() -> String {
    std::fs::read_to_string(fixtures().join("actions/config.json")).unwrap()
}

#[test]
fn card_links_and_a_nav_list_are_not_action_rows_when_configured() {
    let run = actions("rail.html", &configured());
    assert_eq!(action_rows(&run), Vec::<String>::new(), "{}", run.report);
    assert_eq!(run.code, 0);
}

#[test]
fn three_stacked_button_rows_still_fail_when_configured() {
    let run = actions("stacked.html", &configured());
    assert_eq!(action_rows(&run), ["3 rows of actions, max 2"]);
    assert_eq!(run.code, 1);
}

#[test]
fn action_rows_count_every_target_by_default() {
    let default = r#"{"constraints": {"action-rows": [{"name": "page actions", "scope": "main", "max": 2}]}}"#;
    assert_eq!(
        action_rows(&actions("rail.html", default)),
        ["6 rows of actions, max 2"]
    );
    assert_eq!(
        action_rows(&actions("stacked.html", default)),
        ["3 rows of actions, max 2"]
    );
}

#[test]
fn controls_and_ignore_each_narrow_the_count_and_accept_has() {
    let with = |extra: &str| {
        format!(r#"{{"constraints": {{"action-rows": [{{"scope": "main", "max": 2, {extra}}}]}}}}"#)
    };
    assert_eq!(
        action_rows(&actions("rail.html", &with(r#""controls": "button""#))),
        ["5 rows of actions, max 2"]
    );
    assert_eq!(
        action_rows(&actions(
            "rail.html",
            &with(r#""controls": "button:not(:has(svg))", "ignore": "section:has(> nav)""#)
        )),
        Vec::<String>::new()
    );
    assert_eq!(
        action_rows(&actions("rail.html", &with(r#""ignore": "nav""#))),
        Vec::<String>::new()
    );
    let run = actions("rail.html", &with(r#""ignore": "nav:has(""#));
    assert_eq!(run.code, 2);
    assert!(
        run.stderr
            .contains("constraints.action-rows[0].ignore: invalid CSS selector"),
        "{}",
        run.stderr
    );
}

#[test]
fn controls_drawn_over_artwork_belong_to_it_and_make_no_row() {
    let run = actions("overlay.html", &configured());
    assert_eq!(action_rows(&run), Vec::<String>::new(), "{}", run.report);
    assert_eq!(run.code, 0);
}

#[test]
fn stacked_rows_laid_over_their_own_painted_sheet_still_fail() {
    let run = actions("stacked-sheet.html", &configured());
    assert_eq!(action_rows(&run), ["3 rows of actions, max 2"]);
    assert_eq!(run.code, 1);
}
