use std::path::{Path, PathBuf};
use std::process::Command;

use cssdiff::Size;
use cssdiff::lines::{Break, blocks};
use cssdiff::page::{Page, Source};
use serde_json::Value;

mod common;

const TTF: &str = "DejaVuSans-Latin.ttf";
const WOFF2: &str = "DejaVuSans-Latin.woff2";

fn fixture_fonts() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fonts")
}

struct Site {
    dir: tempfile::TempDir,
}

impl Site {
    fn new(files: &[(&str, &str)], fonts: &[&str]) -> Site {
        let dir = tempfile::tempdir().unwrap();
        for (name, content) in files {
            let path = dir.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
        }
        std::fs::create_dir_all(dir.path().join("fonts")).unwrap();
        for font in fonts {
            std::fs::copy(
                fixture_fonts().join(font),
                dir.path().join("fonts").join(font),
            )
            .unwrap();
        }
        Site { dir }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }
}

fn page(css: &str, body: &str) -> String {
    format!(
        r#"<!doctype html><html><head><meta charset="utf-8"><style>
@font-face {{ font-family: "Site"; src: url("fonts/{TTF}"); }}
body {{ margin: 0; font: 16px/1.4 "Site"; }}
{css}
</style></head><body>{body}</body></html>"#
    )
}

struct Run {
    code: i32,
    report: Value,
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
        stderr: String::from_utf8(out.stderr).unwrap(),
    }
}

fn layout(site: &Path, args: &[&str]) -> Run {
    let mut all = vec!["layout", "--json"];
    all.extend_from_slice(args);
    let site = site.to_str().unwrap().to_string();
    all.push(&site);
    cssdiff(&all)
}

/// `(severity, rule, element, subject, widths)`
type Found = (String, String, String, String, Vec<[u64; 2]>);

fn findings(run: &Run) -> Vec<Found> {
    run.report["pages"]
        .as_array()
        .unwrap_or(&Vec::new())
        .iter()
        .flat_map(|p| p["findings"].as_array().unwrap().clone())
        .map(|f| {
            let s = |k: &str| f[k].as_str().unwrap().to_string();
            let widths = f["widths"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| [r[0].as_u64().unwrap(), r[1].as_u64().unwrap()])
                .collect();
            (s("severity"), s("rule"), s("element"), s("subject"), widths)
        })
        .collect()
}

fn rules(run: &Run) -> Vec<(String, String, String)> {
    findings(run)
        .into_iter()
        .map(|(severity, rule, _, subject, _)| (severity, rule, subject))
        .collect()
}

fn lines_of(site: &Path, file: &str, width: u32) -> Vec<(String, Break)> {
    let source = Source::Dir {
        root: site.to_path_buf(),
        base: String::new(),
    };
    let mut page = Page::load(&source, Path::new(file), None).unwrap();
    page.resolve_at(Size { width, height: 800 });
    let blocks = blocks(&page);
    let block = blocks.iter().find(|b| b.label.ends_with("p#t")).unwrap();
    block
        .lines
        .iter()
        .map(|l| (l.text.clone(), l.break_reason))
        .collect()
}

const FRENCH: &str = "Impôts crypto : simplifiés et prises en charge !";

// The expected breaks were checked against Chrome with the same font.
#[test]
fn lines_follow_the_font() {
    let site = Site::new(
        &[(
            "index.html",
            &page("#t{width:180px}", &format!("<p id=t>{FRENCH}</p>")),
        )],
        &[TTF],
    );
    assert_eq!(
        lines_of(site.path(), "index.html", 400),
        vec![
            ("Impôts crypto : ".to_string(), Break::Regular),
            ("simplifiés et prises en ".to_string(), Break::Regular),
            ("charge !".to_string(), Break::None),
        ]
    );
}

#[test]
fn text_without_its_font_has_no_width() {
    let site = Site::new(
        &[(
            "index.html",
            &page("#t{width:180px}", &format!("<p id=t>{FRENCH}</p>")),
        )],
        &[],
    );
    let source = Source::Dir {
        root: site.path().to_path_buf(),
        base: String::new(),
    };
    let mut page = Page::load(&source, Path::new("index.html"), None).unwrap();
    page.resolve_at(Size {
        width: 400,
        height: 800,
    });
    let blocks = blocks(&page);
    assert!(
        blocks
            .iter()
            .find(|b| b.label.ends_with("p#t"))
            .unwrap()
            .has_no_font()
    );
    assert!(
        page.font_warnings.iter().any(|w| w.contains(TTF)),
        "{:?}",
        page.font_warnings
    );
}

#[test]
fn emergency_break_and_split_link_are_reported() {
    let site = Site::new(
        &[(
            "index.html",
            &page(
                "#w{width:120px;overflow-wrap:anywhere} #l{width:90px}",
                "<p id=w>anticonstitutionnellement</p><p id=l>Voir <a href=/x>Modifier l'e-mail</a></p>",
            ),
        )],
        &[TTF],
    );
    let run = layout(site.path(), &["-v", "400x800"]);
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert_eq!(
        rules(&run),
        vec![
            (
                "error".into(),
                "mid-word".into(),
                "anticonstitutionnellement".into()
            ),
            ("warning".into(), "orphan".into(), "l'e-mail".into()),
            (
                "warning".into(),
                "link-split".into(),
                "Modifier l'e-mail".into()
            ),
        ]
    );
}

#[test]
fn woff2_from_a_linked_stylesheet_is_loaded() {
    let css = format!(
        "@font-face{{font-family:Site;src:url(fonts/{WOFF2})}} body{{margin:0;font:16px Site}} p{{width:120px;overflow-wrap:anywhere}}"
    );
    let site = Site::new(
        &[
            (
                "index.html",
                r#"<!doctype html><html><head><link rel="stylesheet" href="app.css"></head><body><p>anticonstitutionnellement</p></body></html>"#,
            ),
            ("app.css", &css),
        ],
        &[WOFF2],
    );
    let run = layout(site.path(), &["-v", "400x800"]);
    assert_eq!(
        rules(&run),
        vec![(
            "error".into(),
            "mid-word".into(),
            "anticonstitutionnellement".into()
        )],
        "{}",
        run.stderr
    );
}

#[test]
fn missing_font_is_a_warning_not_a_pass() {
    let site = Site::new(
        &[(
            "index.html",
            &page(
                "#w{width:120px;overflow-wrap:anywhere}",
                "<p id=w>anticonstitutionnellement</p>",
            ),
        )],
        &[],
    );
    let run = layout(site.path(), &["-v", "400x800"]);
    assert_eq!(run.code, 0);
    assert!(findings(&run).is_empty());
    assert!(
        run.stderr
            .contains("text with no font was only checked for contrast"),
        "{}",
        run.stderr
    );
    assert!(run.stderr.contains(TTF), "{}", run.stderr);
}

#[test]
fn font_dir_supplies_missing_fonts() {
    let html = r#"<!doctype html><html><head><style>body{margin:0;font:16px "Not Installed", sans-serif} p{width:120px;overflow-wrap:anywhere}</style></head><body><p>anticonstitutionnellement</p></body></html>"#;
    let site = Site::new(&[("index.html", html)], &[]);
    let fonts = fixture_fonts();
    let run = layout(
        site.path(),
        &["-v", "400x800", "--font-dir", fonts.to_str().unwrap()],
    );
    assert_eq!(
        rules(&run),
        vec![(
            "error".into(),
            "mid-word".into(),
            "anticonstitutionnellement".into()
        )],
        "{}",
        run.stderr
    );
}

#[test]
fn widths_collapse_into_ranges() {
    let site = Site::new(
        &[(
            "index.html",
            &page(
                "p{width:50vw;overflow-wrap:anywhere}",
                "<p>anticonstitutionnellement</p>",
            ),
        )],
        &[TTF],
    );
    let run = layout(site.path(), &["--widths", "200..500:10"]);
    let f = findings(&run);
    assert_eq!(f.len(), 2, "{f:?}");
    assert_eq!((f[0].0.as_str(), f[0].1.as_str()), ("error", "mid-word"));
    assert_eq!(f[0].4, vec![[200, 400]]);
    assert_eq!(
        (f[1].0.as_str(), f[1].1.as_str()),
        ("uncertain", "mid-word")
    );
    assert_eq!(f[1].4, vec![[410, 410]]);
}

#[test]
fn near_misses_are_uncertain_and_do_not_fail() {
    let site = Site::new(
        &[(
            "index.html",
            &page(
                "#w{width:120px;overflow-wrap:anywhere}",
                "<p id=w>anticonstitutionnellement</p>",
            ),
        )],
        &[TTF],
    );
    let run = layout(site.path(), &["-v", "400x800", "--tolerance", "200"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        rules(&run),
        vec![(
            "uncertain".into(),
            "mid-word".into(),
            "anticonstitutionnellement".into()
        )]
    );
}

#[test]
fn overflow_of_a_line_and_of_the_viewport() {
    let site = Site::new(
        &[(
            "index.html",
            &page(
                "#n{width:60px;white-space:nowrap} #wide{width:600px} #clip{overflow-x:hidden}",
                "<p id=n>Une ligne longue</p><div id=wide></div><div id=clip><div style='width:900px'></div></div>",
            ),
        )],
        &[TTF],
    );
    let run = layout(site.path(), &["-v", "400x800"]);
    let f = findings(&run);
    let got: Vec<_> = f
        .iter()
        .map(|(s, r, e, subject, _)| (s.as_str(), r.as_str(), e.as_str(), subject.as_str()))
        .collect();
    assert_eq!(
        got,
        vec![
            ("error", "overflow", "html > body > p#n", "Une ligne longue"),
            (
                "error",
                "overflow",
                "html > body > div#wide",
                "past the viewport's right edge"
            ),
        ]
    );
}

#[test]
fn wrapped_control_is_reported() {
    let site = Site::new(
        &[(
            "index.html",
            &page(
                "button{font:inherit;width:80px}",
                "<button>Modifier l'e-mail</button><button>OK</button>",
            ),
        )],
        &[TTF],
    );
    let run = layout(site.path(), &["-v", "400x800", "--rule", "control-wrap"]);
    assert_eq!(
        rules(&run),
        vec![(
            "error".into(),
            "control-wrap".into(),
            "Modifier l'e-mail".into()
        )],
        "{}",
        run.stderr
    );
}

#[test]
fn line_starting_with_punctuation_is_reported() {
    let site = Site::new(
        &[(
            "index.html",
            &page(
                "p{width:40px;line-break:anywhere}",
                "<p>Bonjour mes amis !</p>",
            ),
        )],
        &[TTF],
    );
    let run = layout(
        site.path(),
        &["-v", "400x800", "--rule", "line-start-punct"],
    );
    let f = rules(&run);
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0].1, "line-start-punct");
    assert!(f[0].2.ends_with("| !"), "{f:?}");
}

#[test]
fn unemulated_wrapping_is_checked_greedily() {
    let site = Site::new(
        &[(
            "index.html",
            &page(
                "/* text-wrap: balance */ .b{text-wrap:balance} @media (min-width:1px){h2{hyphens:auto}} p{width:120px;overflow-wrap:anywhere}",
                "<div class=b><p>anticonstitutionnellement</p></div><h2><p>anticonstitutionnellement</p></h2><p style='text-wrap: pretty'>anticonstitutionnellement</p><p>anticonstitutionnellement</p>",
            ),
        )],
        &[TTF],
    );
    let run = layout(site.path(), &["-v", "400x800"]);
    let found: Vec<(String, String, String)> = findings(&run)
        .into_iter()
        .map(|(severity, rule, element, _, _)| (severity, rule, element))
        .collect();
    let mid = |severity: &str, element: &str| (severity.into(), "mid-word".into(), element.into());
    assert_eq!(
        found,
        vec![
            mid("error", "html > body > div.b > p"),
            mid("uncertain", "html > body > h2 > p"),
            mid("error", "html > body > p"),
            mid("error", "html > body > p[2]"),
        ]
    );
    assert_eq!(skipped(&run), vec![]);
    assert_eq!(
        partial(&run),
        vec![
            (
                "html > body > div.b > p".into(),
                "text-wrap: balance".into()
            ),
            ("html > body > h2 > p".into(), "hyphens: auto".into()),
            ("html > body > p".into(), "text-wrap: pretty".into()),
        ]
    );
}

#[test]
fn baseline_fails_only_on_new_findings() {
    let tmp = tempfile::tempdir().unwrap();
    let baseline = tmp.path().join("baseline.json");
    let baseline = baseline.to_str().unwrap();
    let old = page(
        "p{width:50vw;overflow-wrap:anywhere}",
        "<p>anticonstitutionnellement</p>",
    );
    let site = Site::new(&[("index.html", &old)], &[TTF]);

    let run = layout(
        site.path(),
        &["--widths", "200..300", "--write-baseline", baseline],
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    let written: Value = serde_json::from_str(&std::fs::read_to_string(baseline).unwrap()).unwrap();
    assert_eq!(written["findings"][0]["rule"], "mid-word");

    let run = layout(
        site.path(),
        &["--widths", "200..350", "--baseline", baseline],
    );
    assert_eq!(
        run.code, 0,
        "more widths keep the finding known: {}",
        run.stderr
    );
    let run = layout(
        site.path(),
        &["--widths", "250..350", "--baseline", baseline],
    );
    assert_eq!(run.code, 2, "fewer widths check less: {}", run.stderr);
    assert!(
        run.stderr.contains("drops viewport 200x900"),
        "{}",
        run.stderr
    );

    let new = page(
        "p{width:50vw;overflow-wrap:anywhere}",
        "<p>anticonstitutionnellement</p><p>intergouvernementalisation</p>",
    );
    let site = Site::new(&[("index.html", &new)], &[TTF]);
    let run = layout(
        site.path(),
        &["--widths", "200..300", "--baseline", baseline],
    );
    assert_eq!(run.code, 1);
    assert_eq!(
        rules(&run),
        vec![(
            "error".into(),
            "mid-word".into(),
            "intergouvernementalisation".into()
        )]
    );

    let fixed = page("p{width:50vw}", "<p>court</p>");
    let site = Site::new(&[("index.html", &fixed)], &[TTF]);
    let run = layout(
        site.path(),
        &["--widths", "200..300", "--baseline", baseline],
    );
    assert_eq!(run.code, 0);
    assert_eq!(
        run.report["fixed"][0]["subject"],
        "anticonstitutionnellement"
    );
}

fn diff_lines(before_css: &str, after_css: &str, before_body: &str, after_body: &str) -> Run {
    let b = Site::new(&[("index.html", &page(before_css, before_body))], &[TTF]);
    let a = Site::new(&[("index.html", &page(after_css, after_body))], &[TTF]);
    cssdiff(&[
        "--json",
        "--lines",
        "-p",
        "color",
        "-v",
        "400x800",
        b.path().to_str().unwrap(),
        a.path().to_str().unwrap(),
    ])
}

fn changed(run: &Run) -> Vec<(String, String, String)> {
    run.report["pages"][0]["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["property"].as_str().unwrap().to_string(),
                c["before"].as_str().unwrap().to_string(),
                c["after"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

#[test]
fn diff_reports_a_new_line_break() {
    let body = format!("<p>{FRENCH}</p>");
    let run = diff_lines(
        "p{width:180px}",
        "p{width:180px;letter-spacing:1px}",
        &body,
        &body,
    );
    assert_eq!(run.code, 1, "{}", run.stderr);
    let c = changed(&run);
    assert_eq!(c.len(), 1, "{c:?}");
    assert_eq!(c[0].0, "lines");
    assert!(c[0].1.starts_with("3 lines"), "{c:?}");
}

#[test]
fn diff_compares_no_breaks_the_engine_lays_out_greedily() {
    let body = format!("<p>{FRENCH}</p><h2>{FRENCH}</h2>");
    let run = diff_lines(
        "p,h2{width:180px;font-size:16px} h2{text-wrap:balance}",
        "p,h2{width:180px;font-size:16px;letter-spacing:1px} h2{text-wrap:balance}",
        &body,
        &body,
    );
    assert_eq!(run.code, 1, "{}", run.stderr);
    let paths: Vec<String> = run.report["pages"][0]["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["path"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(paths, vec!["/html[1]/body[1]/p[1]"]);
}

#[test]
fn diff_ignores_renamed_classes_with_the_same_wrapping() {
    let run = diff_lines(
        ".a{width:180px}",
        ".b{width:180px}",
        &format!("<p class=a>{FRENCH}</p>"),
        &format!("<p class=b>{FRENCH}</p>"),
    );
    assert_eq!(run.code, 0, "{:?}", changed(&run));
}

#[test]
fn diff_reports_changed_text_instead_of_breaks() {
    let run = diff_lines(
        "p{width:180px}",
        "p{width:180px}",
        &format!("<p>{FRENCH}</p>"),
        "<p>Autre texte</p>",
    );
    assert_eq!(
        changed(&run),
        vec![("text".into(), FRENCH.into(), "Autre texte".into())]
    );
}

#[test]
fn server_pages_load_their_fonts_over_http() {
    let css = format!(
        "@font-face{{font-family:Site;src:url(/fonts/{WOFF2})}} @font-face{{font-family:Gone;src:url(/fonts/gone.woff2)}} body{{margin:0;font:16px Site}} p{{width:120px;overflow-wrap:anywhere}}"
    );
    let site = Site::new(
        &[
            (
                "index.html",
                r#"<!doctype html><html><head><link rel="stylesheet" href="/app.css"></head><body><p>anticonstitutionnellement</p><p style="font-family:Gone">x</p></body></html>"#,
            ),
            ("app.css", &css),
        ],
        &[WOFF2],
    );
    let url = common::serve(site.path());
    let run = cssdiff(&["layout", "--json", "-v", "400x800", "--routes", "/", &url]);
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert_eq!(
        rules(&run),
        vec![(
            "error".into(),
            "mid-word".into(),
            "anticonstitutionnellement".into()
        )]
    );
    assert!(run.stderr.contains("font: HTTP 404"), "{}", run.stderr);
}

fn computed(site: &Path, ids: &[&str], property: &str) -> Vec<String> {
    let source = Source::Dir {
        root: site.to_path_buf(),
        base: String::new(),
    };
    let mut page = Page::load(&source, Path::new("index.html"), None).unwrap();
    page.resolve_at(Size {
        width: 400,
        height: 800,
    });
    ids.iter()
        .map(|id| {
            let node = page.doc.query_selector(&format!("#{id}")).unwrap().unwrap();
            page.doc.resolved_style_value(node, property)
        })
        .collect()
}

#[test]
fn lang_selectors_match_the_nearest_lang() {
    let site = Site::new(
        &[
            (
                "index.html",
                r#"<!doctype html><html lang="en"><head>
<style>p:lang(fr), span:lang(fr) { color: rgb(1, 1, 1) } :LANG(ko) b, :lang(ja) b { color: rgb(2, 2, 2) }</style>
<link rel="stylesheet" href="s.css"></head><body>
<p id="en">en</p>
<div lang="fr-CA"><p id="fr">fr</p><p id="nested-en" lang="en">en <span id="deep-en">en</span></p></div>
<div lang="KO"><b id="ko">ko</b></div>
<p lang="ja"><b id="ja">ja</b></p>
<p lang="de"><i id="de">de</i></p>
</body></html>"#,
            ),
            ("s.css", ":lang(de) i { color: rgb(3, 3, 3) }"),
        ],
        &[],
    );
    assert_eq!(
        computed(
            site.path(),
            &["en", "fr", "nested-en", "deep-en", "ko", "ja", "de"],
            "color"
        ),
        [
            "rgb(0, 0, 0)",
            "rgb(1, 1, 1)",
            "rgb(0, 0, 0)",
            "rgb(0, 0, 0)",
            "rgb(2, 2, 2)",
            "rgb(2, 2, 2)",
            "rgb(3, 3, 3)",
        ]
    );
}

#[test]
fn lang_rules_apply_to_layout() {
    let site = Site::new(
        &[(
            "index.html",
            &page(
                ":lang(fr) p{width:120px;overflow-wrap:anywhere}",
                "<div lang=fr><p>anticonstitutionnellement</p></div>",
            ),
        )],
        &[TTF],
    );
    let run = layout(site.path(), &["-v", "400x800"]);
    assert_eq!(
        rules(&run),
        vec![(
            "error".into(),
            "mid-word".into(),
            "anticonstitutionnellement".into()
        )],
        "{}",
        run.stderr
    );
    assert!(!run.stderr.contains(":lang()"), "{}", run.stderr);
}

#[test]
fn lang_forms_chrome_rejects_are_reported_as_ignored() {
    let site = Site::new(
        &[(
            "index.html",
            &page(
                ":lang(fr, de) p{width:120px;overflow-wrap:anywhere}",
                "<div lang=fr><p>anticonstitutionnellement</p></div>",
            ),
        )],
        &[TTF],
    );
    let run = layout(site.path(), &["-v", "400x800"]);
    assert!(findings(&run).is_empty());
    assert!(
        run.stderr
            .contains(":lang() with a list or a quoted range never matches"),
        "{}",
        run.stderr
    );
}

// Chrome's getComputedStyle() for each control with no author styles.
const CHROME_BOX_SIZING: &[(&str, &str)] = &[
    ("text", "content-box"),
    ("search", "border-box"),
    ("email", "content-box"),
    ("url", "content-box"),
    ("tel", "content-box"),
    ("password", "content-box"),
    ("number", "content-box"),
    ("date", "content-box"),
    ("time", "content-box"),
    ("datetime-local", "content-box"),
    ("month", "content-box"),
    ("week", "content-box"),
    ("color", "border-box"),
    ("file", "content-box"),
    ("range", "content-box"),
    ("checkbox", "border-box"),
    ("radio", "border-box"),
    ("submit", "border-box"),
    ("reset", "border-box"),
    ("button", "border-box"),
    ("image", "content-box"),
    ("hidden", "content-box"),
    ("BUTTON-upper", "border-box"),
];

#[test]
fn form_controls_are_sized_like_chrome() {
    let mut body: String = CHROME_BOX_SIZING
        .iter()
        .map(|(t, _)| {
            let ty = t.strip_suffix("-upper").unwrap_or(t);
            format!(r#"<input type="{ty}" id="i-{t}">"#)
        })
        .collect();
    body.push_str(
        r#"<button id="button">b</button><select id="select"><option>a</option></select><select id="select-multiple" multiple><option>a</option></select><textarea id="textarea"></textarea><meter id="meter"></meter><progress id="progress"></progress><fieldset id="fieldset"></fieldset><output id="output"></output>"#,
    );
    let site = Site::new(
        &[(
            "index.html",
            &format!("<!doctype html><html><body>{body}</body></html>"),
        )],
        &[],
    );
    let mut expected: Vec<(String, String)> = CHROME_BOX_SIZING
        .iter()
        .map(|(t, b)| (format!("i-{t}"), b.to_string()))
        .collect();
    for (id, b) in [
        ("button", "border-box"),
        ("select", "border-box"),
        ("select-multiple", "border-box"),
        ("textarea", "content-box"),
        ("meter", "border-box"),
        ("progress", "border-box"),
        ("fieldset", "content-box"),
        ("output", "content-box"),
    ] {
        expected.push((id.into(), b.into()));
    }
    let ids: Vec<&str> = expected.iter().map(|(id, _)| id.as_str()).collect();
    let got = computed(site.path(), &ids, "box-sizing");
    let got: Vec<(String, String)> = ids.iter().map(|i| i.to_string()).zip(got).collect();
    assert_eq!(got, expected);
}

#[test]
fn padded_button_wraps_inside_its_border_box() {
    let site = Site::new(
        &[(
            "index.html",
            &page(
                "button{font:inherit;width:120px;padding:0 20px}",
                "<button>Valider tout</button>",
            ),
        )],
        &[TTF],
    );
    let run = layout(site.path(), &["-v", "400x800", "--rule", "control-wrap"]);
    assert_eq!(
        rules(&run),
        vec![("error".into(), "control-wrap".into(), "Valider tout".into())],
        "{}",
        run.stderr
    );
}

#[test]
fn breakable_space_before_french_punctuation_is_reported() {
    let site = Site::new(
        &[(
            "index.html",
            &page(
                "",
                "<div lang=fr><p>Impôts crypto : simplifiés et gratuits !</p>\
                 <p>Impôts\u{a0}: simplifiés\u{202f}! « Bonjour »</p>\
                 <pre>a ? b : c</pre><p>Lancez <code>x ? y</code></p></div>\
                 <p lang=en>Really ?</p>",
            ),
        )],
        &[TTF],
    );
    let run = layout(site.path(), &["--widths", "320..400", "--rule", "fr-space"]);
    assert_eq!(
        findings(&run)
            .into_iter()
            .map(|(severity, rule, _, subject, widths)| (severity, rule, subject, widths))
            .collect::<Vec<_>>(),
        ["crypto :", "gratuits !", "« Bonjour", "Bonjour »"].map(|s| (
            "error".to_string(),
            "fr-space".to_string(),
            s.to_string(),
            vec![[320, 400]]
        )),
        "{}",
        run.stderr
    );
    assert!(
        run.report["pages"][0]["findings"][0]
            .get("margin")
            .is_none()
    );
}

/// `(page, severity, rule, element, subject)` of the given rule.
fn rule_findings(run: &Run, rule: &str) -> Vec<(String, String, String, String)> {
    run.report["pages"]
        .as_array()
        .unwrap_or(&Vec::new())
        .iter()
        .flat_map(|p| {
            let page = p["page"].as_str().unwrap().to_string();
            p["findings"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|f| f["rule"] == rule)
                .map(move |f| {
                    let s = |k: &str| f[k].as_str().unwrap().to_string();
                    (page.clone(), s("severity"), s("element"), s("subject"))
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

fn check_rule(rule: &str, pages: &[(&str, &str, &str)]) -> Vec<(String, String, String, String)> {
    let files: Vec<(String, String)> = pages
        .iter()
        .map(|(name, css, body)| (name.to_string(), page(css, body)))
        .collect();
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(n, c)| (n.as_str(), c.as_str()))
        .collect();
    let site = Site::new(&refs, &[TTF]);
    let run = layout(site.path(), &["-v", "400x800", "--rule", rule]);
    assert!(run.code <= 1, "{}", run.stderr);
    rule_findings(&run, rule)
}

fn found(
    page: &str,
    severity: &str,
    element: &str,
    subject: &str,
) -> (String, String, String, String) {
    (page.into(), severity.into(), element.into(), subject.into())
}

#[test]
fn overlapping_text_in_the_flow_is_reported() {
    let text = "<div id=a style='height:18px'>First block of text</div>";
    assert_eq!(
        check_rule(
            "overlap",
            &[
                (
                    "bad.html",
                    "",
                    &format!("{text}<p id=b style='margin-top:-12px'>Second block</p>")
                ),
                ("ok.html", "", &format!("{text}<p id=b>Second block</p>")),
                (
                    "layered.html",
                    "",
                    &format!("{text}<span style='position:absolute;top:4px;left:4px'>Badge</span>"),
                ),
                (
                    "inline-block.html",
                    "",
                    "<div><p>Intro</p><a href=# style='display:inline-block;padding:8px'>Go</a></div>",
                ),
            ],
        ),
        vec![found(
            "bad.html",
            "error",
            "html > body > p#b",
            "overlaps html > body > div#a"
        )]
    );
}

#[test]
fn text_cut_off_by_overflow_hidden_is_reported() {
    let long = "A sentence long enough to wrap onto several lines in this box";
    assert_eq!(
        check_rule(
            "clipped",
            &[
                (
                    "bad.html",
                    "",
                    &format!(
                        "<div id=c style='width:150px;height:40px;overflow:hidden'>{long}</div>"
                    )
                ),
                (
                    "ellipsis.html",
                    "",
                    &format!(
                        "<div style='width:150px;overflow:hidden;white-space:nowrap;text-overflow:ellipsis'>{long}</div>"
                    )
                ),
                (
                    "sr-only.html",
                    "",
                    &format!(
                        "<span style='position:absolute;width:1px;height:1px;overflow:hidden'>{long}</span>"
                    )
                ),
                (
                    "fits.html",
                    "",
                    &format!("<div style='width:150px;overflow:hidden'>{long}</div>")
                ),
            ],
        ),
        vec![found(
            "bad.html",
            "error",
            "html > body > div#c",
            "cut off by html > body > div#c"
        )]
    );
}

#[test]
fn small_crowded_targets_are_reported() {
    let css = ".i{display:inline-block;width:16px;height:16px}";
    assert_eq!(
        check_rule(
            "tap-target",
            &[
                (
                    "bad.html",
                    css,
                    "<nav><a class=i id=x href=#></a><a class=i id=y href=#></a></nav>"
                ),
                (
                    "spaced.html",
                    css,
                    "<nav><a class=i href=#></a><a class=i style='margin-left:40px' href=#></a></nav>"
                ),
                (
                    "sentence.html",
                    css,
                    "<p>Pick <a href=#>a</a>, <a href=#>b</a> or <a href=#>c</a> to go on.</p>"
                ),
            ],
        ),
        vec![
            found(
                "bad.html",
                "error",
                "html > body > nav > a#x.i",
                "smaller than 24px"
            ),
            found(
                "bad.html",
                "error",
                "html > body > nav > a#y.i[2]",
                "smaller than 24px"
            ),
        ]
    );
}

#[test]
fn controls_side_by_side_must_share_height_and_baseline() {
    let row = "display:flex;gap:8px;align-items:flex-start";
    let css = "button{font:inherit}";
    assert_eq!(
        check_rule(
            "row-mismatch",
            &[
                (
                    "height.html",
                    css,
                    &format!(
                        "<div style='{row}'><button style='height:36px'>Save</button><button id=c style='height:40px'>Cancel</button></div>"
                    )
                ),
                (
                    "baseline.html",
                    css,
                    &format!(
                        "<div style='{row}'><button style='padding:8px'>Save</button><button id=c style='padding:12px 8px 4px'>Cancel</button></div>"
                    )
                ),
                (
                    "ok.html",
                    css,
                    &format!(
                        "<div style='{row}'><button>Save</button><button>Cancel</button></div>"
                    )
                ),
            ],
        ),
        vec![
            found(
                "baseline.html",
                "error",
                "html > body > div > button#c[2]",
                "text baseline differs from html > body > div > button"
            ),
            found(
                "height.html",
                "error",
                "html > body > div > button#c[2]",
                "height differs from html > body > div > button"
            ),
            found(
                "height.html",
                "error",
                "html > body > div > button#c[2]",
                "text baseline differs from html > body > div > button"
            ),
        ]
    );
}

#[test]
fn edges_a_few_pixels_apart_are_reported() {
    let css = ".card{background:#eee;padding:8px}";
    let cards = |a: u32, b: u32| {
        format!(
            "<div class=card style='margin-left:{a}px'>One</div><div class=card id=b style='margin-left:{b}px'>Two</div>"
        )
    };
    assert_eq!(
        check_rule(
            "near-align",
            &[
                ("bad.html", css, &cards(10, 12)),
                ("aligned.html", css, &cards(10, 10)),
                ("indented.html", css, &cards(10, 30)),
                (
                    "no-border-style.html",
                    ".card{border-width:3px;text-align:center}",
                    &cards(10, 12)
                ),
            ],
        ),
        vec![found(
            "bad.html",
            "warning",
            "html > body > div#b.card[2]",
            "left edge not aligned with html > body > div.card"
        ),]
    );
}

#[test]
fn near_align_compares_boxes_stacked_in_one_column_only() {
    let css = ".row{display:flex;gap:2px} .row span{width:40px;background:#eee;padding:4px}
               .col{display:flex;flex-direction:column}
               .card{background:#eee;padding:8px}";
    assert_eq!(
        check_rule(
            "near-align",
            &[
                (
                    "across-rows.html",
                    css,
                    "<div class=row><span>A</span><span>B</span></div><div class=card style='margin-left:44px'>Below</div>"
                ),
                (
                    "column.html",
                    css,
                    "<div class=col><div class=card style='margin-left:10px'>One</div><div class=card id=b style='margin-left:12px'>Two</div></div>"
                ),
            ],
        ),
        vec![found(
            "column.html",
            "warning",
            "html > body > div.col > div#b.card[2]",
            "left edge not aligned with html > body > div.col > div.card"
        )]
    );
}

#[test]
fn one_uneven_gap_among_repeated_siblings_is_reported() {
    let css = "ul{margin:0;padding:0;list-style:none} li{margin:0 0 8px}";
    let items = "<li>One</li><li>Two</li><li>Three</li><li>Four</li>";
    assert_eq!(
        check_rule(
            "uneven-gap",
            &[
                (
                    "bad.html",
                    &format!("{css} li:nth-child(3){{margin-top:12px}}"),
                    &format!("<ul>{items}</ul>")
                ),
                ("ok.html", css, &format!("<ul>{items}</ul>")),
            ],
        ),
        vec![found(
            "bad.html",
            "warning",
            "html > body > ul > li[3]",
            "spacing differs from its siblings"
        )]
    );
}

#[test]
fn asymmetric_control_padding_is_reported() {
    assert_eq!(
        check_rule(
            "asym-padding",
            &[
                (
                    "bad.html",
                    "",
                    "<button style='padding:8px 12px 8px 16px'>Save</button>"
                ),
                (
                    "ok.html",
                    "",
                    "<button style='padding:8px 16px'>Save</button><select style='display:block;padding:4px 24px 4px 8px'><option>A</option></select>"
                ),
            ],
        ),
        vec![found(
            "bad.html",
            "warning",
            "html > body > button",
            "left and right padding differ (16px, 12px)"
        )]
    );
}

#[test]
fn heading_closer_to_what_precedes_it_is_reported() {
    let body = "<p>Intro paragraph</p><h2>Title</h2><p>Body text</p>";
    assert_eq!(
        check_rule(
            "group-spacing",
            &[
                ("bad.html", "p{margin:0} h2{margin:4px 0 24px}", body),
                ("ok.html", "p{margin:0} h2{margin:24px 0 4px}", body),
            ],
        ),
        vec![found(
            "bad.html",
            "warning",
            "html > body > h2",
            "closer to html > body > p than to html > body > p[2]"
        )]
    );
}

#[test]
fn long_lines_are_reported() {
    let text = "Words of a paragraph that goes on and on. ".repeat(12);
    assert_eq!(
        check_rule(
            "line-length",
            &[
                ("wide.html", "p{width:1000px}", &format!("<p>{text}</p>")),
                ("narrow.html", "p{width:400px}", &format!("<p>{text}</p>")),
            ],
        ),
        vec![found(
            "wide.html",
            "warning",
            "html > body > p",
            "over 80 characters per line"
        )]
    );
}

const KO: &str = "NotoSansKR-Subset.otf";
const KOREAN: &str = "한국어 문장은 띄어쓰기를 기준으로 줄을 바꿔야 자연스럽게 읽힙니다";

// Chrome breaks these paragraphs the same way: 기준으|로 and 읽힙니|다, and
// with keep-all 읽힙니다 alone on the last line.
#[test]
fn korean_break_between_syllables_is_mid_word() {
    let css = format!(
        "@font-face {{ font-family: Ko; src: url('fonts/{KO}'); }} p {{ font-family: Ko; width: 230px; }}"
    );
    let site = Site::new(
        &[(
            "index.html",
            &page(
                &css,
                &format!(
                    "<p id=a lang=ko>{KOREAN}</p><p id=b lang=ko style='word-break:keep-all'>{KOREAN}</p>"
                ),
            ),
        )],
        &[TTF, KO],
    );
    let run = layout(site.path(), &["-v", "400x800"]);
    assert_eq!(
        rules(&run),
        vec![
            ("error".into(), "mid-word".into(), "기준으로".into()),
            ("error".into(), "mid-word".into(), "읽힙니다".into()),
            ("warning".into(), "orphan".into(), "읽힙니다".into()),
        ],
        "{}",
        run.stderr
    );
}

#[test]
fn text_clipped_away_is_not_checked() {
    let word = "Supercalifragilisticexpialidocious";
    assert_eq!(
        check_rule(
            "overflow",
            &[
                (
                    "drawer.html",
                    "",
                    &format!(
                        "<nav style='max-height:0;overflow:hidden'><p style='width:100px'>{word}</p></nav>"
                    )
                ),
                (
                    "visible.html",
                    "",
                    &format!(
                        "<nav style='overflow:hidden'><p id=v style='width:100px'>{word} ok</p></nav>"
                    )
                ),
            ],
        ),
        vec![found(
            "visible.html",
            "error",
            "html > body > nav > p#v",
            word
        )]
    );
}

#[test]
fn text_hidden_by_clip_or_clip_path_is_not_checked() {
    let sr = "position:absolute;width:1px;height:1px;white-space:nowrap";
    assert_eq!(
        check_rule(
            "overflow",
            &[
                (
                    "clip.html",
                    "",
                    &format!(
                        "<p><span style='{sr};clip:rect(0,0,0,0)'>Screen reader text</span></p>"
                    )
                ),
                (
                    "clip-path.html",
                    "",
                    &format!(
                        "<p><span style='{sr};clip-path:inset(50%)'>Screen reader text</span></p>"
                    )
                ),
                (
                    "unclipped.html",
                    "",
                    &format!("<p><span id=s style='{sr}'>Screen reader text</span></p>")
                ),
            ],
        ),
        vec![found(
            "unclipped.html",
            "error",
            "html > body > p > span#s",
            "Screen reader text"
        )]
    );
}

#[test]
fn text_indent_moves_the_text() {
    let link = "display:block;width:24px;height:24px";
    assert_eq!(
        check_rule(
            "overflow",
            &[
                (
                    "negative.html",
                    "",
                    &format!("<a href=# style='{link};text-indent:-9999px'>Follow us</a>")
                ),
                (
                    "percentage.html",
                    "",
                    &format!(
                        "<a href=# style='{link};overflow:hidden;white-space:nowrap;text-indent:100%'>Follow us</a>"
                    )
                ),
                (
                    "paragraph.html",
                    "",
                    "<p style='width:200px;text-indent:2em'>An indented paragraph that wraps onto lines.</p>"
                ),
                (
                    "pushed.html",
                    "",
                    "<p id=p style='width:100px;white-space:nowrap;text-indent:60px'>Words here</p>"
                ),
            ],
        ),
        vec![found(
            "pushed.html",
            "error",
            "html > body > p#p",
            "Words here"
        )]
    );
    let hidden = format!(
        "<a href=# style='{link};overflow:hidden;white-space:nowrap;text-indent:100%'>Follow us</a>"
    );
    assert_eq!(
        check_rule("clipped", &[("hidden.html", "", &hidden)]),
        vec![]
    );
}

#[test]
fn text_cut_by_its_box_is_clipped_not_overflow() {
    let title = "A title far too long for its box";
    let run = |rule| {
        check_rule(
            rule,
            &[
                (
                    "ellipsis.html",
                    "",
                    &format!(
                        "<div style='width:120px;overflow:hidden;white-space:nowrap;text-overflow:ellipsis'>{title}</div>"
                    ),
                ),
                (
                    "cut.html",
                    "",
                    &format!(
                        "<div id=c style='width:120px;overflow:hidden;white-space:nowrap'>{title}</div>"
                    ),
                ),
            ],
        )
    };
    assert_eq!(run("overflow"), vec![]);
    assert_eq!(
        run("clipped"),
        vec![found(
            "cut.html",
            "error",
            "html > body > div#c",
            "cut off by html > body > div#c"
        )]
    );
}

#[test]
fn pseudo_elements_keep_their_name_whatever_width_ran_before() {
    let site = Site::new(
        &[(
            "index.html",
            &page(
                "@media (max-width:600px){ p::before{content:'Supercalifragilisticexpialidocious';display:block;width:100px} }",
                "<p>Short</p>",
            ),
        )],
        &[TTF],
    );
    let narrow_only = layout(site.path(), &["-v", "400x800", "--rule", "overflow"]);
    let wide_first = layout(
        site.path(),
        &["-v", "1280x800,400x800", "--rule", "overflow"],
    );
    let elements = |run: &Run| {
        findings(run)
            .into_iter()
            .map(|(_, _, element, ..)| element)
            .collect::<Vec<_>>()
    };
    assert_eq!(elements(&narrow_only), vec!["html > body > p::before"]);
    assert_eq!(elements(&wide_first), elements(&narrow_only));
}

fn skipped(run: &Run) -> Vec<(String, String)> {
    run.report["pages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|p| p["skipped"].as_array().unwrap().clone())
        .map(|s| {
            (
                s["element"].as_str().unwrap().to_string(),
                s["reason"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

/// `(element, reason)` of each partially checked block.
fn partial(run: &Run) -> Vec<(String, String)> {
    run.report["pages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|p| p["partial"].as_array().unwrap().clone())
        .map(|s| {
            (
                s["element"].as_str().unwrap().to_string(),
                s["reason"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

#[test]
fn breaks_the_engine_gets_wrong_are_skipped_or_partly_checked() {
    let icon = "<svg width=16 height=16></svg>";
    let site = Site::new(
        &[(
            "index.html",
            &page(
                ".c{display:-webkit-box;-webkit-box-orient:vertical;-webkit-line-clamp:2;overflow:hidden} input, textarea{field-sizing:content}",
                &format!(
                    "<p id=n>Read the <span style='white-space:nowrap'>{icon} changelog</span></p>\
                     <p id=s>Text <span style='position:absolute;white-space:nowrap'>{icon} label</span></p>\
                     <p id=f>Send <input value=1>, then confirm</p>\
                     <p id=t>Note <textarea>1</textarea>, then confirm</p>\
                     <div id=c class=c>A summary clamped to two lines</div>"
                ),
            ),
        )],
        &[TTF],
    );
    let run = layout(site.path(), &["-v", "400x800"]);
    assert_eq!(
        skipped(&run),
        vec![(
            "html > body > p#t[4]".into(),
            "field-sizing: content on a <textarea>".into()
        )]
    );
    assert_eq!(
        partial(&run),
        vec![("html > body > div#c.c".into(), "line-clamp".into())]
    );
}

// Ratios and verdicts checked against Chrome (bench/chrome-contrast.mjs).
#[test]
fn text_of_a_display_contents_element_is_drawn_in_its_colour() {
    let fixture = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/contrast/contents.html"),
    )
    .unwrap();
    let site = Site::new(&[("index.html", &fixture)], &[TTF]);
    let run = layout(site.path(), &["-v", "400x800", "--rule", "contrast"]);
    let fail = |element: &str, subject: &str| {
        (
            "index.html".into(),
            "error".into(),
            format!("html > body > {element}"),
            subject.into(),
        )
    };
    assert_eq!(
        rule_findings(&run, "contrast"),
        vec![
            fail(
                "p#mixed[3] > span.pale",
                "1.98:1, needs 4.5:1 (#b8b8b8 on #ffffff)"
            ),
            fail(
                "div#flex > span.pale",
                "1.98:1, needs 4.5:1 (#b8b8b8 on #ffffff)"
            ),
            fail(
                "p#painted[4] > span.boxless",
                "1.00:1, needs 4.5:1 (#ffffff on #ffffff)"
            ),
            fail(
                "p#relative.relative[5]",
                "1.98:1, needs 4.5:1 (#b8b8b8 on #ffffff)"
            ),
        ]
    );
    let coverage = &run.report["pages"][0]["coverage"][0];
    assert_eq!(coverage["passed"], 5, "{coverage}");
    assert_eq!(coverage["failed"], 4, "{coverage}");
}

#[test]
fn contrast_over_a_gradient_is_read_from_its_colours() {
    let fixture = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/contrast/gradients.html"),
    )
    .unwrap();
    let site = Site::new(&[("index.html", &fixture)], &[TTF]);
    let run = layout(site.path(), &["-v", "400x800", "--rule", "contrast"]);
    assert_eq!(run.code, 1, "{}", run.stderr);
    let found: Vec<(String, String, String)> = run.report["pages"][0]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            let s = |k: &str| f[k].as_str().unwrap_or("").to_string();
            (s("severity"), s("element"), s("reason"))
        })
        .collect();
    let at = |severity: &str, element: &str, reason: &str| {
        (
            severity.to_string(),
            format!("html > body > {element}"),
            reason.to_string(),
        )
    };
    assert_eq!(
        found,
        vec![
            at("error", "p#pale.pale", ""),
            at("error", "p#conic.conic[2]", ""),
            at("unverified", "p#half.half[3]", "gradient"),
            at("unverified", "p#dip.dip[4]", "gradient"),
            at("unverified", "p#photo.photo[5]", "gradient"),
            at("unverified", "p#strip.strip[7]", "gradient"),
        ]
    );
    let subjects: Vec<&str> = run.report["pages"][0]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["subject"].as_str().unwrap())
        .collect();
    assert_eq!(subjects[0], "2.85:1, needs 4.5:1 (#999999 on #ffffff)");
    assert_eq!(
        subjects[3],
        "#000000 text over a gradient, 3.54:1 to 13.23:1, needs 4.5:1"
    );
    let coverage = &run.report["pages"][0]["coverage"][0];
    assert_eq!(coverage["passed"], 3, "{coverage}");
    assert_eq!(coverage["failed"], 2, "{coverage}");
    assert_eq!(coverage["reasons"]["gradient"], 4, "{coverage}");
}

#[test]
fn control_wrap_is_about_the_control_s_own_text() {
    let long = "A question long enough to wrap in this box";
    assert_eq!(
        check_rule(
            "control-wrap",
            &[
                (
                    "full-width.html",
                    "button{font:inherit}",
                    &format!(
                        "<div style='width:200px'><button style='width:100%'>{long}</button></div>"
                    )
                ),
                (
                    "help-text.html",
                    "",
                    &format!(
                        "<label style='display:block;width:200px'>Email<span style='display:block;width:150px'>{long}</span><input></label>"
                    )
                ),
                (
                    "icons.html",
                    "button{font:inherit}",
                    "<button style='width:20px'><svg width=16 height=16></svg> <svg width=16 height=16></svg></button>"
                ),
                (
                    "narrow.html",
                    "button{font:inherit}",
                    &format!(
                        "<div style='width:300px'><button id=b style='width:200px'>{long}</button></div>"
                    )
                ),
            ],
        ),
        vec![found(
            "narrow.html",
            "error",
            "html > body > div > button#b",
            long
        )]
    );
}

// Chrome: an absolutely positioned <picture> is not a flex item, and
// "A hero heading that | should fill the width" at 390px.
#[test]
fn picture_is_inline_like_in_chrome() {
    let site = Site::new(
        &[(
            "index.html",
            &page(
                "",
                "<section style='display:flex;position:relative'><picture style='position:absolute;inset:0'><img style='width:100%;height:100%' alt=''></picture><div style='padding:16px'><p id=t style='margin:0;font-size:28px'>A hero heading that should fill the width</p></div></section>",
            ),
        )],
        &[TTF],
    );
    assert_eq!(
        lines_of(site.path(), "index.html", 390),
        vec![
            ("A hero heading that ".into(), Break::Regular),
            ("should fill the width".into(), Break::None),
        ]
    );
}

#[test]
fn svg_text_is_not_reported_as_fontless() {
    let site = Site::new(
        &[(
            "index.html",
            &page(
                "",
                "<p>Chart</p><svg width=200 height=50><text x=0 y=20>Label</text></svg>",
            ),
        )],
        &[TTF],
    );
    let run = layout(site.path(), &["-v", "400x800"]);
    assert_eq!(run.code, 0);
    assert!(!run.stderr.contains("no font"), "{}", run.stderr);
}

/// `(severity, rule, element, subject, condition)`
fn conditioned(run: &Run) -> Vec<(String, String, String, String, String)> {
    run.report["pages"]
        .as_array()
        .unwrap_or(&Vec::new())
        .iter()
        .flat_map(|p| p["findings"].as_array().unwrap().clone())
        .map(|f| {
            let s = |k: &str| f[k].as_str().unwrap_or("").to_string();
            (
                s("severity"),
                s("rule"),
                s("element"),
                s("subject"),
                s("condition"),
            )
        })
        .collect()
}

fn one_page(css: &str, body: &str) -> Site {
    Site::new(&[("index.html", &page(css, body))], &[TTF])
}

#[test]
fn contrast_follows_wcag_thresholds() {
    let site = one_page(
        "p { margin: 0 0 8px } button { font: inherit }
         #fail { color: #777 } #pass { color: #767676 }
         #large { color: #949494; font-size: 24px } #bold { color: #949494; font-size: 19px; font-weight: 700 }
         #small { color: #949494; font-size: 19px }
         #half { background: rgba(0, 0, 0, 0.5) } #half p { color: #fff }
         #faded { opacity: 0.5 } #faded p { color: #000 }",
        "<p id=fail>Fails</p><p id=pass>Passes</p><p id=large>Large</p><p id=bold>Bold</p>
         <p id=small>Small</p><div id=half><p>On half black</p></div><div id=faded><p>Faded</p></div>
         <button disabled style='color:#ccc'>Disabled</button>",
    );
    let run = layout(site.path(), &["-v", "600x800", "--rule", "contrast"]);
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert_eq!(
        conditioned(&run),
        vec![
            (
                "error".into(),
                "contrast".into(),
                "html > body > p#fail".into(),
                "4.48:1, needs 4.5:1 (#777777 on #ffffff)".into(),
                "".into()
            ),
            (
                "error".into(),
                "contrast".into(),
                "html > body > p#small[5]".into(),
                "3.03:1, needs 4.5:1 (#949494 on #ffffff)".into(),
                "".into()
            ),
            (
                "error".into(),
                "contrast".into(),
                "html > body > div#half > p".into(),
                "3.98:1, needs 4.5:1 (#ffffff on #808080)".into(),
                "".into()
            ),
            (
                "error".into(),
                "contrast".into(),
                "html > body > div#faded[2] > p".into(),
                "3.98:1, needs 4.5:1 (#808080 on #ffffff)".into(),
                "".into()
            ),
        ]
    );
    assert_eq!(
        run.report["pages"][0]["findings"][0]["source"],
        "https://www.w3.org/WAI/WCAG22/Understanding/contrast-minimum.html"
    );
}

#[test]
fn contrast_over_an_image_is_unverified_and_does_not_fail() {
    let site = one_page(
        "#hero { background: url(hero.png) #fff } #hero p { color: #aaa }
         #layer { position: relative } #layer p { position: absolute; top: 0; color: #fff }",
        "<div id=hero><p>Over an image</p></div><div id=layer><img width=50 height=20><p>Caption</p></div>",
    );
    let run = layout(site.path(), &["-v", "600x800", "--rule", "contrast"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    let found = conditioned(&run);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found.iter().all(|f| f.0 == "unverified"), "{found:?}");
    assert!(run.stderr.contains("2 unverified"), "{}", run.stderr);
}

#[test]
fn contrast_is_checked_in_every_theme() {
    let site = one_page(
        "body { background: #fff; color: #111 }
         @media (prefers-color-scheme: dark) { body { background: #000 } #d { color: #eee } }
         [data-theme=night] { background: #002 } [data-theme=night] #n { color: #ddd }
         .high #h { color: #ccc }
         #s { background: #fff; color: #aaa }",
        "<p id=d>Dark-aware</p><p id=n>Night-aware</p><p id=h>Class-aware</p><p id=s>Same in every theme</p>",
    );
    let run = layout(
        site.path(),
        &[
            "-v",
            "600x800",
            "--rule",
            "contrast",
            "--theme",
            "dark,night:data-theme=night,contrast:class=high",
        ],
    );
    let found: Vec<(String, String)> = conditioned(&run).into_iter().map(|f| (f.2, f.4)).collect();
    assert_eq!(
        found,
        vec![
            ("html > body > p#n[2]".into(), "dark".into()),
            ("html > body > p#n[2]".into(), "night".into()),
            ("html > body > p#h[3]".into(), "dark".into()),
            ("html > body > p#h[3]".into(), "contrast".into()),
            ("html > body > p#s[4]".into(), "".into()),
        ]
    );
}

#[test]
fn text_in_an_anonymous_block_is_checked_in_themes_and_states() {
    let site = one_page(
        "body { background: #fff; color: #1f2328 }
         @media (prefers-color-scheme: dark) { body { background: #151b23 } strong { color: #525457 } }
         a { color: #0645ad } a:hover { color: #c8c8c8 }",
        "<ol><li><strong>Bold lead</strong><ul><li>nested</li></ul></li>\
         <li><a href=#x>Link lead</a><ul><li>nested</li></ul></li></ol>",
    );
    let run = layout(
        site.path(),
        &[
            "-v", "600x800", "--rule", "contrast", "--theme", "dark", "--state", "hover",
        ],
    );
    let found: Vec<(String, String)> = conditioned(&run).into_iter().map(|f| (f.3, f.4)).collect();
    for (subject, condition) in [
        ("2.28:1, needs 4.5:1 (#525457 on #151b23)", "dark"),
        ("1.67:1, needs 4.5:1 (#c8c8c8 on #ffffff)", ":hover"),
    ] {
        assert!(
            found.contains(&(subject.into(), condition.into())),
            "{found:?}"
        );
    }
}

#[test]
fn a_theme_the_css_ignores_is_skipped() {
    let site = one_page("", "<p>Plain</p>");
    let run = layout(site.path(), &["-v", "600x800", "--theme", "dark"]);
    assert!(
        run.report["pages"][0]["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w == "theme dark skipped: no stylesheet reacts to it"),
        "{}",
        run.report
    );
    assert!(run.stderr.contains("; 1 layouts in"), "{}", run.stderr);
}

#[test]
fn contrast_is_rechecked_in_forced_states() {
    let site = one_page(
        "a { color: #0050c0 } a:hover { color: #9cf } a:focus { color: #aaa } a:active { color: #bbb }",
        "<p><a href=/x>Link</a></p>",
    );
    let found = |states: &str| -> Vec<String> {
        let run = layout(
            site.path(),
            &["-v", "600x800", "--rule", "contrast", "--state", states],
        );
        conditioned(&run).into_iter().map(|f| f.4).collect()
    };
    assert_eq!(found("hover,focus"), vec![":hover", ":focus"]);
    assert_eq!(found("active"), vec![":active"]);
    assert!(found("none").is_empty());
}

#[test]
fn hover_only_content_is_reported_unless_focus_shows_it() {
    let site = one_page(
        ".card .actions { display: none } .card:hover .actions { display: block }
         .menu .sub { visibility: hidden } .menu:hover .sub, .menu:focus-within .sub { visibility: visible }
         .tip .t { opacity: 0 } .tip:hover .t, .tip:focus-visible .t { opacity: 1 }",
        "<div class=card><p>Card</p><div class=actions><button>Delete</button></div></div>
         <div class=menu><a href=/m>Menu</a><ul class=sub><li>Item</li></ul></div>
         <div class=tip tabindex=0>Tip<span class=t>Hint</span></div>",
    );
    let run = layout(site.path(), &["-v", "600x800", "--rule", "hover-only"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        conditioned(&run),
        vec![(
            "warning".into(),
            "hover-only".into(),
            "html > body > div.card > div.actions".into(),
            "shown on :hover, not on :focus or :focus-within".into(),
            "".into()
        )]
    );
}

#[test]
fn hover_that_only_resizes_a_box_is_laid_out_again() {
    let site = one_page(
        ".drawer .panel { height: 0; overflow: hidden } .drawer:hover .panel { height: 80px }
         .note { color: #333 } .drawer:hover .note { color: #111 }",
        "<div class=drawer><p class=note>Drawer</p><div class=panel><p>Inside</p></div></div>",
    );
    let run = layout(site.path(), &["-v", "600x800", "--rule", "hover-only"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        conditioned(&run),
        vec![(
            "warning".into(),
            "hover-only".into(),
            "html > body > div.drawer > div.panel".into(),
            "shown on :hover, not on :focus or :focus-within".into(),
            "".into()
        )]
    );
}

#[test]
fn sticky_bars_covering_the_viewport_are_reported() {
    let site = one_page(
        "header { position: sticky; top: 0; height: 120px; background: #eee }
         footer { position: fixed; bottom: 0; left: 0; right: 0; height: 60px; background: #ddd }
         .fab { position: fixed; bottom: 0; right: 0; width: 56px; height: 300px }
         .closed { position: fixed; top: 0; left: 0; right: 0; height: 400px; transform: translateY(-100%) }",
        "<header>Head</header><p>Body</p><footer>Banner</footer><div class=fab></div><nav class=closed></nav>",
    );
    let run = layout(
        site.path(),
        &["-v", "390x844,844x390", "--rule", "sticky-space"],
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        findings(&run)
            .into_iter()
            .map(|f| (f.0, f.2, f.4))
            .collect::<Vec<_>>(),
        vec![(
            "warning".into(),
            "html > body > header".into(),
            vec![[844, 844]]
        )]
    );
}

#[test]
fn bars_translated_off_screen_are_not_sticky_bars() {
    let css = ".d{position:fixed;top:0;left:0;right:0;height:600px;background:#fff}";
    let drawer = |style: &str| format!("<p>Body</p><div class=d style='{style}'>Drawer</div>");
    assert_eq!(
        check_rule(
            "sticky-space",
            &[
                ("right.html", css, &drawer("transform:translateX(100%)")),
                (
                    "calc.html",
                    css,
                    &drawer("transform:translateX(calc(-100% - 8px))")
                ),
                ("longhand.html", css, &drawer("translate:0 -100%")),
                ("tucked.html", css, &drawer("transform:translateY(-75%)")),
                ("peek.html", css, &drawer("transform:translate(0, -50%)")),
                ("rotated.html", css, &drawer("transform:rotate(180deg)")),
            ],
        ),
        vec![
            found(
                "peek.html",
                "warning",
                "html > body > div.d",
                "fixed and sticky bars cover over 25% of the viewport height"
            ),
            found(
                "rotated.html",
                "unverified",
                "html > body > div.d",
                "fixed and sticky bars cover over 25% of the viewport height"
            ),
        ]
    );
}

#[test]
fn fixed_app_shells_that_scroll_inside_are_not_sticky_bars() {
    let css = "#app{position:fixed;inset:0;display:flex;flex-direction:column}
         main{flex:1;overflow-y:auto} .tall{height:3000px}";
    let shell = "<div id=app><main><div class=tall>Body</div></main></div>";
    let self_scroll = "<div id=app style='overflow-y:auto'><div class=tall>Body</div></div>";
    let clipped =
        "<div id=app><main style='overflow-y:hidden'><div class=tall>Body</div></main></div>";
    let short = "<p>Body</p><div id=app style='bottom:auto;height:400px'><main><div class=tall>Body</div></main></div>";
    assert_eq!(
        check_rule(
            "sticky-space",
            &[
                ("shell.html", css, shell),
                ("self.html", css, self_scroll),
                ("clipped.html", css, clipped),
                ("short.html", css, short),
            ],
        ),
        vec![
            found(
                "clipped.html",
                "warning",
                "html > body > div#app",
                "fixed and sticky bars cover over 25% of the viewport height"
            ),
            found(
                "short.html",
                "warning",
                "html > body > div#app",
                "fixed and sticky bars cover over 25% of the viewport height"
            ),
        ]
    );
}

#[test]
fn popups_and_modals_are_not_sticky_bars() {
    let css = ".pop{position:fixed;top:100px;left:0;right:0;height:400px;background:#fff}";
    let bar = |attrs: &str| format!("<p>Body</p><div class=pop {attrs}>Panel</div>");
    let combobox = "<input role=combobox aria-expanded=true aria-controls=lb><div class=pop id=lb>Options</div>";
    let collapsed = "<input role=combobox aria-expanded=false aria-controls=lb><div class=pop id=lb>Options</div>";
    assert_eq!(
        check_rule(
            "sticky-space",
            &[
                ("listbox.html", css, &bar("role=listbox")),
                ("menu.html", css, &bar("role=menu")),
                (
                    "popover.html",
                    &format!(
                        "{css} .pop {{ display: block; width: auto; margin: 0; padding: 0; border: 0 }}"
                    ),
                    &bar("popover=manual")
                ),
                ("modal.html", css, &bar("role=dialog aria-modal=true")),
                ("closed.html", css, &bar("inert")),
                ("hidden.html", css, &bar("aria-hidden=true")),
                ("controlled.html", css, combobox),
                (
                    "dialog.html",
                    "dialog{position:fixed;inset:0 0 auto auto;height:600px;width:100%;margin:0;padding:0;border:0}",
                    "<p>Body</p><dialog open>Drawer</dialog>"
                ),
                ("bar.html", css, &bar("role=banner")),
                ("collapsed.html", css, collapsed),
            ],
        ),
        vec![
            found(
                "bar.html",
                "warning",
                "html > body > div.pop",
                "fixed and sticky bars cover over 25% of the viewport height"
            ),
            found(
                "collapsed.html",
                "warning",
                "html > body > div#lb.pop",
                "fixed and sticky bars cover over 25% of the viewport height"
            ),
        ]
    );
}

#[test]
fn contrast_composites_translucent_surfaces() {
    let site = one_page(
        "body { background: #121212 }
         .sheet { background: rgba(255, 255, 255, 0.06); padding: 8px }
         .well { background: color-mix(in oklab, #fff 5%, transparent); padding: 8px }
         .tactile { background: linear-gradient(to bottom, rgba(255, 255, 255, 0.08), transparent), rgba(30, 30, 40, 0.88) }
         #pass { color: #e6e9ef } #fail { color: #555 } #tactile { color: #e6e9ef } #tactile-fail { color: #444 }",
        "<div class=sheet><div class=well><p id=pass>Readable</p><p id=fail>Dim</p></div></div>
         <div class=tactile><p id=tactile>Tactile</p><p id=tactile-fail>Tactile dim</p></div>",
    );
    let run = layout(site.path(), &["-v", "600x800", "--rule", "contrast"]);
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert_eq!(
        conditioned(&run)
            .into_iter()
            .map(|f| (f.0, f.2))
            .collect::<Vec<_>>(),
        vec![
            (
                "error".to_string(),
                "html > body > div.sheet > div.well > p#fail[2]".to_string()
            ),
            (
                "error".to_string(),
                "html > body > div.tactile[2] > p#tactile-fail[2]".to_string()
            ),
        ]
    );
}

#[test]
fn mobile_profile_evaluates_media_queries_as_a_phone() {
    let site = one_page(
        "@media (hover: hover) and (pointer: fine) { .wide { display: block; width: 900px } }
         @media (pointer: coarse) { button { min-height: 44px; min-width: 44px } }
         input { font-size: 14px }",
        "<span class=wide>Wide on desktop</span><p><button>A</button><button>B</button></p><input>",
    );
    let desktop = layout(site.path(), &["-v", "390x844"]);
    let mobile = layout(site.path(), &["--device", "mobile"]);
    let rules_of = |run: &Run| -> Vec<String> {
        let mut r: Vec<String> = conditioned(run).into_iter().map(|f| f.1).collect();
        r.dedup();
        r
    };
    assert!(
        rules_of(&desktop).contains(&"overflow".to_string()),
        "{}",
        desktop.report
    );
    assert!(!rules_of(&desktop).contains(&"input-zoom".to_string()));
    assert_eq!(rules_of(&mobile), vec!["input-zoom"], "{}", mobile.report);
    assert_eq!(
        mobile.report["viewports"],
        serde_json::json!(["390x844", "844x390"])
    );
}

#[test]
fn mobile_profile_checks_44px_targets() {
    let site = one_page(
        "a { display: inline-block; width: 30px; height: 30px; }",
        "<nav><a href=/a>A</a><a href=/b>B</a></nav>",
    );
    let run = layout(site.path(), &["--device", "mobile", "--rule", "tap-target"]);
    assert_eq!(
        conditioned(&run)
            .into_iter()
            .map(|f| (f.0, f.3))
            .collect::<Vec<_>>(),
        vec![
            ("warning".into(), "smaller than 44px".into()),
            ("warning".into(), "smaller than 44px".into())
        ]
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    let desktop = layout(site.path(), &["-v", "390x844", "--rule", "tap-target"]);
    assert!(conditioned(&desktop).is_empty(), "{}", desktop.report);
}

#[test]
fn zoom_blocking_viewports_are_errors() {
    let blocked = |content: &str| -> Vec<String> {
        let html = page("", "<p>x</p>").replace(
            "<meta charset=\"utf-8\">",
            &format!("<meta charset=\"utf-8\"><meta name=viewport content=\"{content}\">"),
        );
        let site = Site::new(&[("index.html", &html)], &[TTF]);
        let run = layout(site.path(), &["-v", "390x844", "--rule", "zoom-blocked"]);
        conditioned(&run).into_iter().map(|f| f.3).collect()
    };
    assert_eq!(
        blocked("width=device-width, user-scalable=no, maximum-scale=1.0"),
        vec!["user-scalable=no", "maximum-scale=1.0"]
    );
    assert!(blocked("width=device-width, maximum-scale=2").is_empty());
}

#[test]
fn text_spacing_and_text_200_report_lost_content() {
    let site = one_page(
        ".row { height: 40px; overflow: hidden; width: 300px }
         .row p { margin: 0; line-height: 20px }
         .tag { height: 20px; overflow: hidden; width: 200px; font-size: 12px; line-height: 16px }
         .already { height: 10px; overflow: hidden }",
        "<div class=row><p>Two lines of text that wrap in this box of three hundred</p></div>
         <p class=tag>Small tag text</p><p class=already>Clipped without stress</p>",
    );
    let run = layout(
        site.path(),
        &["-v", "390x844", "--stress", "text-spacing,text-200"],
    );
    let found: Vec<(String, String, String)> = conditioned(&run)
        .into_iter()
        .filter(|f| f.1 == "clipped")
        .map(|f| (f.2, f.4, f.1))
        .collect();
    assert_eq!(
        found,
        vec![
            (
                "html > body > div.row > p".into(),
                "text-spacing".into(),
                "clipped".into()
            ),
            (
                "html > body > div.row > p".into(),
                "text-200".into(),
                "clipped".into()
            ),
            (
                "html > body > p.tag".into(),
                "text-200".into(),
                "clipped".into()
            ),
            (
                "html > body > p.already[2]".into(),
                "".into(),
                "clipped".into()
            ),
        ]
    );
    let sources: Vec<&str> = run.report["pages"][0]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["condition"] == "text-200")
        .map(|f| f["source"].as_str().unwrap())
        .collect();
    assert!(
        sources
            .iter()
            .all(|s| *s == "https://www.w3.org/WAI/WCAG22/Understanding/resize-text.html")
    );
    assert!(run.stderr.contains("; 3 layouts in"), "{}", run.stderr);
}

#[test]
fn trailing_spaces_hang_outside_the_box() {
    let site = one_page(
        ".row { height: 40px; overflow: hidden; width: 300px } .row p { margin: 0; line-height: 20px }",
        "<div class=row><p>Two lines of text that wrap in this box of three hundred</p></div>",
    );
    let run = layout(site.path(), &["-v", "390x844", "--rule", "clipped"]);
    assert!(conditioned(&run).is_empty(), "{}", run.report);
}

#[test]
fn baselines_keep_the_condition() {
    let site = one_page(
        "a { color: #0050c0 } a:hover { color: #9cf }",
        "<p><a href=/x>Link</a></p>",
    );
    let tmp = tempfile::tempdir().unwrap();
    let baseline = tmp.path().join("b.json");
    let baseline = baseline.to_str().unwrap();
    layout(
        site.path(),
        &[
            "-v",
            "600x800",
            "--rule",
            "contrast",
            "--write-baseline",
            baseline,
        ],
    );
    let written: Value = serde_json::from_str(&std::fs::read_to_string(baseline).unwrap()).unwrap();
    assert_eq!(written["findings"][0]["condition"], ":hover");
    let again = layout(
        site.path(),
        &[
            "-v",
            "600x800",
            "--rule",
            "contrast",
            "--baseline",
            baseline,
        ],
    );
    assert_eq!(again.code, 0, "{}", again.report);
    std::fs::write(
        baseline,
        r#"{"findings":[{"page":"index.html","path":"/x","rule":"contrast","subject":"s"}]}"#,
    )
    .unwrap();
    let old = layout(
        site.path(),
        &[
            "-v",
            "600x800",
            "--rule",
            "contrast",
            "--baseline",
            baseline,
        ],
    );
    assert_eq!(old.code, 1, "{}", old.stderr);
}

#[test]
fn list_rules_names_each_rule_s_source() {
    let out = Command::new(env!("CARGO_BIN_EXE_cssdiff"))
        .args(["layout", "--list-rules"])
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("contrast         error"), "{text}");
    assert!(text.contains("https://www.w3.org/WAI/WCAG22/Understanding/contrast-minimum.html"));
    assert!(text.contains("heuristic: no standard defines it"));
    assert!(text.contains("--stress text-spacing"));
}

fn a11y(site: &Path, args: &[&str]) -> Run {
    let mut all = vec!["a11y", "--json"];
    all.extend_from_slice(args);
    let site = site.to_str().unwrap().to_string();
    all.push(&site);
    cssdiff(&all)
}

/// `(severity, rule, element, subject)`
fn announced(run: &Run) -> Vec<(String, String, String, String)> {
    conditioned(run)
        .into_iter()
        .map(|f| (f.0, f.1, f.2, f.3))
        .collect()
}

fn doc(head: &str, body: &str) -> String {
    format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><title>T</title>{head}</head><body><main>{body}</main></body></html>"#
    )
}

fn a11y_of(body: &str, rules: &str) -> Vec<(String, String, String, String)> {
    let site = Site::new(&[("index.html", &doc("", body))], &[]);
    announced(&a11y(site.path(), &["-v", "800x600", "--rule", rules]))
}

#[test]
fn controls_without_a_name_are_errors() {
    let found = a11y_of(
        r#"<button id=a><svg></svg></button>
           <button id=b aria-label="Close"><svg></svg></button>
           <a id=c href=/x><img src=x.png></a>
           <a id=d href=/x><img src=x.png alt="Home"></a>
           <input id=e>
           <label>Email <input id=f></label>
           <label for=g>Phone</label><input id=g>
           <input id=h placeholder="Search">
           <span id=i aria-labelledby=lab role=button></span><span id=lab>Save</span>
           <button id=j><span style="display:none">Hidden</span></button>
           <button id=k class=icon></button>
           <input type=submit id=l>
           <div role=checkbox aria-checked=false id=m></div>
           <iframe src=x.html id=n></iframe>"#,
        "no-name,img-alt",
    );
    let names: Vec<(String, String)> = found.into_iter().map(|f| (f.1, f.2)).collect();
    assert_eq!(
        names,
        vec![
            ("no-name".into(), "html > body > main > button#a".into()),
            ("no-name".into(), "html > body > main > a#c".into()),
            ("img-alt".into(), "html > body > main > a#c > img".into()),
            ("no-name".into(), "html > body > main > input#e".into()),
            ("no-name".into(), "html > body > main > button#j[3]".into()),
            (
                "no-name".into(),
                "html > body > main > button#k.icon[4]".into()
            ),
            ("no-name".into(), "html > body > main > div#m".into()),
            ("no-name".into(), "html > body > main > iframe#n".into()),
        ]
    );
}

#[test]
fn css_generated_content_names_a_control() {
    let site = Site::new(
        &[(
            "index.html",
            &doc(
                "<style>.close::before { content: 'Close' } .gone::before { content: 'Gone'; display: none }</style>",
                "<button class=close></button><button class=gone></button>",
            ),
        )],
        &[],
    );
    let found = announced(&a11y(site.path(), &["-v", "800x600", "--rule", "no-name"]));
    assert_eq!(
        found.into_iter().map(|f| f.2).collect::<Vec<_>>(),
        vec!["html > body > main > button.gone[2]"]
    );
}

#[test]
fn a_name_must_contain_the_visible_label() {
    let found = a11y_of(
        r#"<button aria-label="Submit form">Send</button>
           <button aria-label="Send the message">Send</button>
           <a href=/x aria-label="Read more about pricing">Read more</a>
           <a href=/y aria-label="Pricing">Read more</a>
           <svg role=img aria-label="Sales chart"><text>Q1 Q2</text></svg>
           <button aria-label="Close"><span style="position:absolute;width:1px;height:1px;overflow:hidden;clip:rect(0,0,0,0)">x</span><svg></svg></button>"#,
        "label-in-name",
    );
    assert_eq!(
        found.into_iter().map(|f| f.3).collect::<Vec<_>>(),
        vec![
            "name \"Submit form\" does not contain the visible label \"Send\"",
            "name \"Pricing\" does not contain the visible label \"Read more\"",
        ]
    );
}

#[test]
fn broken_references_are_errors() {
    let found = a11y_of(
        r#"<input aria-describedby="help missing"><p id=help>Help</p>
           <label for=nowhere>Name</label>
           <label for=para>Text</label><p id=para>Paragraph</p>
           <div id=dup></div><div id=dup></div><button aria-controls=dup>Toggle</button>"#,
        "aria-ref",
    );
    assert_eq!(
        found.into_iter().map(|f| f.3).collect::<Vec<_>>(),
        vec![
            "aria-describedby points to a missing #missing",
            "for points to a missing #nowhere",
            "for points to #para, which is not a form control",
            "aria-controls points to #dup, which 2 elements share",
        ]
    );
}

#[test]
fn aria_roles_need_their_states_and_context() {
    let found = a11y_of(
        r#"<div role=buton>x</div>
           <div role=checkbox aria-label=a>x</div>
           <div role=checkbox aria-checked=true aria-label=b>x</div>
           <input type=checkbox role=switch aria-label=c>
           <div role=tab>Tab</div>
           <div role=tablist><div role=tab>Tab</div></div>
           <li>Loose item</li>
           <ul><li>Item</li></ul>
           <div role=heading>Title</div>"#,
        "aria-role",
    );
    assert_eq!(
        found.into_iter().map(|f| f.3).collect::<Vec<_>>(),
        vec![
            "unknown role \"buton\"",
            "role=\"checkbox\" without aria-checked",
            "tab outside tablist",
            "listitem outside list or directory",
            "role=\"heading\" without aria-level",
        ]
    );
}

#[test]
fn focusable_content_inside_aria_hidden_is_an_error() {
    let found = a11y_of(
        r#"<div aria-hidden=true><a href=/x>Link</a></div>
           <div aria-hidden=true><a>No href</a><button tabindex=-1>Skipped</button><button disabled>Off</button></div>
           <div aria-hidden=true style="display:none"><a href=/y>Hidden</a></div>"#,
        "aria-hidden-focus",
    );
    assert_eq!(
        found.into_iter().map(|f| f.2).collect::<Vec<_>>(),
        vec!["html > body > main > div > a"]
    );
}

#[test]
fn interactive_content_inside_links_and_buttons_is_an_error() {
    let found = a11y_of(
        r#"<a href=/x>Card <button>Buy</button></a>
           <button>Open <a href=/y>link</a></button>
           <a href=/z><span>Fine</span></a>"#,
        "nested-interactive",
    );
    assert_eq!(
        found.into_iter().map(|f| f.3).collect::<Vec<_>>(),
        vec!["button inside a", "a inside button"]
    );
}

#[test]
fn page_structure_is_checked() {
    let site = Site::new(
        &[(
            "index.html",
            "<!doctype html><html><head><meta charset=utf-8></head><body><h1>A</h1><h3>B</h3><h2>C</h2><a href=/x tabindex=2>x</a></body></html>",
        )],
        &[],
    );
    let found = announced(&a11y(site.path(), &["-v", "800x600"]));
    let subjects: Vec<(String, String)> = found.into_iter().map(|f| (f.0, f.3)).collect();
    assert_eq!(
        subjects,
        vec![
            ("error".into(), "<html> without lang".into()),
            ("error".into(), "no <title>".into()),
            ("warning".into(), "no main landmark".into()),
            ("warning".into(), "h3 after h1".into()),
            ("warning".into(), "tabindex=\"2\"".into()),
        ]
    );
}

#[test]
fn css_reordering_is_unverified() {
    let site = Site::new(
        &[(
            "index.html",
            &doc(
                "<style>@font-face { font-family: Site; src: url(fonts/DejaVuSans-Latin.ttf) } body { font-family: Site } .row { display: flex } .first { order: 2 } .rev { display: flex; flex-direction: row-reverse }</style>",
                "<div class=row><a href=/a class=first>A</a><a href=/b>B</a></div>
                 <div class=rev><a href=/c>C</a><a href=/d>D</a></div>
                 <div class=row><a href=/e>E</a><a href=/f>F</a></div>",
            ),
        )],
        &[TTF],
    );
    let run = a11y(site.path(), &["-v", "800x600", "--rule", "reading-order"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        announced(&run)
            .into_iter()
            .map(|f| (f.0, f.2))
            .collect::<Vec<_>>(),
        vec![
            ("unverified".into(), "html > body > main > div.row".into()),
            (
                "unverified".into(),
                "html > body > main > div.rev[2]".into()
            ),
        ]
    );
}

#[test]
fn focus_without_a_visible_change_is_an_error() {
    let site = one_page(
        "a, button { outline: none }
         .ring:focus { outline: 2px solid #005fcc }
         .faint:focus { outline: 2px solid #eee }
         .fill:focus { background: #003 ; color: #fff }
         .glow:focus { box-shadow: 0 0 0 3px #9cf }
         .child:focus span { text-decoration: underline }
         .visible:focus-visible { outline: 2px solid #005fcc }",
        "<a href=/a>None</a> <a href=/b class=ring>Ring</a> <a href=/c class=faint>Faint</a>
         <button class=fill>Fill</button> <button class=glow>Glow</button>
         <a href=/d class=child><span>Child</span></a> <a href=/e class=visible>Visible</a>
         <a href=/f style=\"outline:revert\">Browser ring</a>",
    );
    let run = layout(site.path(), &["-v", "800x600", "--rule", "focus-visible"]);
    assert_eq!(
        conditioned(&run)
            .into_iter()
            .map(|f| (f.0, f.2))
            .collect::<Vec<_>>(),
        vec![
            ("error".into(), "html > body > a".into()),
            ("warning".into(), "html > body > a.faint[3]".into()),
            ("unverified".into(), "html > body > button.glow[2]".into()),
            ("unverified".into(), "html > body > a.child[4]".into()),
        ]
    );
}

#[test]
fn sticky_headers_that_hide_focus_are_reported() {
    let page_with = |extra: &str| {
        one_page(
            &format!(
                "header {{ position: sticky; top: 0; height: 80px; background: #eee }} {extra}"
            ),
            "<header>Head</header><p><a href=/a>Link</a></p>",
        )
    };
    let bare = page_with("");
    let padded = page_with("html { scroll-padding-top: 80px }");
    let variable = page_with(":root { --h: 80px; scroll-padding-top: var(--h) }");
    let calc = page_with("html { scroll-padding-top: calc(5rem + 4px) }");
    let nested =
        page_with(":root { --header-h: 64px; scroll-padding-top: calc(var(--header-h) + 1rem) }");
    let short =
        page_with(":root { --header-h: 40px; scroll-padding-top: calc(var(--header-h) + 0.5rem) }");
    let percent = page_with("html { scroll-padding: 15% 0 0 }");
    let missing = page_with("html { scroll-padding-top: var(--nope) }");
    let found = |site: &Site| {
        conditioned(&layout(
            site.path(),
            &["-v", "800x600", "--rule", "focus-obscured"],
        ))
        .into_iter()
        .map(|f| (f.0, f.2))
        .collect::<Vec<_>>()
    };
    assert_eq!(
        found(&bare),
        vec![("warning".into(), "html > body > header".into())]
    );
    for site in [&padded, &variable, &calc, &nested, &percent] {
        assert!(found(site).is_empty());
    }
    assert_eq!(
        found(&short),
        vec![("warning".into(), "html > body > header".into())]
    );
    assert_eq!(
        found(&missing),
        vec![("unverified".into(), "html > body > header".into())]
    );
}

#[test]
fn content_stress_reports_lost_content() {
    let site = one_page(
        ".card { width: 200px; height: 60px; overflow: hidden; border: 1px solid #ccc }
         .card h3 { margin: 0; font-size: 16px }
         .price { display: inline-block; width: 60px; white-space: nowrap; overflow: hidden }
         .tags { display: flex; gap: 4px; width: 200px; overflow: hidden }
         .tags span { flex: none; padding: 0 4px; border: 1px solid #ccc }
         .shelf { display: flex; gap: 8px; height: 60px; overflow: hidden; width: 300px }
         .shelf img { width: 60px }
         .empty:empty { display: none }",
        "<div class=card><h3>Album title</h3></div>
         <span class=price>$42</span>
         <div class=tags><span>rock</span><span>pop</span></div>",
    );
    let found = |stress: &str| -> Vec<String> {
        let run = layout(
            site.path(),
            &[
                "-v",
                "400x800",
                "--rule",
                "overflow,overlap,clipped",
                "--stress",
                stress,
            ],
        );
        conditioned(&run)
            .into_iter()
            .map(|f| format!("{} [{}]", f.2, f.4))
            .collect()
    };
    assert_eq!(
        found("long"),
        vec![
            "html > body > div.card > h3 [long]",
            "html > body > span.price [long]",
            "html > body > div.tags[2] > span [long]",
        ]
    );
    assert_eq!(found("numbers"), vec!["html > body > span.price [numbers]"]);
    assert_eq!(
        found("many"),
        found("many")
            .into_iter()
            .filter(|f| f.starts_with("html > body > div.tags[2] > span"))
            .collect::<Vec<_>>()
    );
    assert!(!found("many").is_empty());
    assert!(found("one").is_empty());
    assert!(found("none").is_empty());
}

#[test]
fn cjk_stress_without_a_cjk_font_is_a_warning() {
    let site = one_page("", "<p>Settings</p>");
    let run = layout(site.path(), &["-v", "400x800", "--stress", "cjk"]);
    assert!(
        run.report["pages"][0]["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w
                .as_str()
                .unwrap()
                .starts_with("--stress cjk: the fonts loaded have no CJK glyphs")),
        "{}",
        run.report
    );
}

fn stressed(body: &str, f: impl Fn(&mut Page)) -> Page {
    let site = one_page("", body);
    let source = Source::Dir {
        root: site.path().to_path_buf(),
        base: String::new(),
    };
    let mut page = Page::load(&source, Path::new("index.html"), None).unwrap();
    f(&mut page);
    page
}

fn attrs(page: &Page, selector: &str, name: &str) -> Vec<Option<String>> {
    page.doc
        .query_selector_all(selector)
        .unwrap()
        .into_iter()
        .map(|id| {
            page.doc
                .get_node(id)
                .unwrap()
                .element_data()
                .unwrap()
                .attrs()
                .iter()
                .find(|a| &*a.name.local == name)
                .map(|a| a.value.to_string())
        })
        .collect()
}

#[test]
fn missing_media_removes_every_picture_source() {
    let page = stressed(
        "<img src=a.png><picture><source srcset=b.webp><img src=b.png></picture><video poster=c.jpg></video>",
        cssdiff::content::remove_media,
    );
    assert_eq!(attrs(&page, "img", "src"), vec![None, None]);
    assert_eq!(attrs(&page, "source", "srcset"), vec![None]);
    assert_eq!(attrs(&page, "video", "poster"), vec![None]);
}

#[test]
fn repeated_content_is_emptied_cut_or_grown() {
    use cssdiff::content::{Count, set_count};
    let body =
        "<ul><li>a</li><li>b</li><li>c</li></ul><div class=card>1</div><div class=card>2</div>";
    let count = |c: Count, selector: &str| {
        stressed(body, |p| set_count(p, c))
            .doc
            .query_selector_all(selector)
            .unwrap()
            .len()
    };
    assert_eq!(count(Count::None, "li"), 0);
    assert_eq!(count(Count::One, "li"), 1);
    assert_eq!(count(Count::Many, "li"), 20);
    assert_eq!(count(Count::One, ".card"), 1);
    assert_eq!(count(Count::Many, ".card"), 20);
}

#[test]
fn accessibility_tree_lists_roles_names_and_states() {
    let site = Site::new(
        &[(
            "index.html",
            &doc(
                "",
                "<h2>Plan</h2><div><label><input type=checkbox checked> Annual</label></div>
                 <details><summary>More</summary><p>x</p></details>
                 <button aria-pressed=true>Bold</button><img src=x.png alt=''>
                 <a href=/n>Previous<br>Settings</a>",
            ),
        )],
        &[],
    );
    let out = Command::new(env!("CARGO_BIN_EXE_cssdiff"))
        .args(["a11y", "--tree", "-v", "800x600"])
        .arg(site.path())
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        "index.html (800x600)
  main \"\"
    heading \"Plan\" (level 2)
    checkbox \"Annual\" (checked)
    group \"\"
      button \"More\" (collapsed)
    button \"Bold\" (pressed)
    link \"Previous Settings\"
"
    );
}

#[test]
fn focus_is_judged_one_control_at_a_time() {
    let site = one_page(
        "a, input { outline: none } body:focus-within { outline-color: #123456 }
         .field { padding: 4px } .field:focus-within { outline: 2px solid #005fcc }
         .peer:focus + span { outline: 2px solid #005fcc }
         li:focus { color: #c00 }
         .after:focus::after { content: ''; outline: 2px solid #005fcc }",
        "<div class=field><input aria-label=Search></div>
         <p><a href=/a class=peer>Peer</a> <span>hint</span></p>
         <ul><li><a href=/b>Inherited</a></li></ul>
         <p><a href=/c class=after>After</a></p>",
    );
    let run = layout(site.path(), &["-v", "800x600", "--rule", "focus-visible"]);
    assert_eq!(
        conditioned(&run)
            .into_iter()
            .map(|f| (f.0, f.2, f.3))
            .collect::<Vec<_>>(),
        vec![
            (
                "error".into(),
                "html > body > ul > li > a".into(),
                "nothing changes on focus".into()
            ),
            (
                "unverified".into(),
                "html > body > p[2] > a.after".into(),
                "focus changes ::after: check it is visible".into()
            ),
        ]
    );
}

#[test]
fn focus_contrast_counts_only_the_focused_control() {
    let site = one_page(
        "p:focus { background: #111 } .bad:focus { color: #ccc }",
        "<p><a href=/a>Plain</a> <a href=/b class=bad>Bad</a></p>",
    );
    let run = layout(
        site.path(),
        &["-v", "800x600", "--rule", "contrast", "--state", "focus"],
    );
    assert_eq!(
        conditioned(&run)
            .into_iter()
            .map(|f| (f.2, f.4))
            .collect::<Vec<_>>(),
        vec![("html > body > p > a.bad[2]".into(), ":focus".into())]
    );
}

#[test]
fn states_are_rechecked_under_each_theme() {
    let site = one_page(
        ":root { color-scheme: light dark } a:hover { color: #36c }
         @media (prefers-color-scheme: dark) {
           body { color: #eee } a { color: #9cf }
           a:hover { color: #222 } a:focus { color: #333 } .muted { color: #333 }
         }",
        "<p><a href=/a>Link</a></p><p class=muted>Muted</p>",
    );
    let run = layout(
        site.path(),
        &[
            "-v",
            "800x600",
            "--rule",
            "contrast",
            "--state",
            "hover,focus",
            "--theme",
            "dark",
        ],
    );
    let mut found: Vec<String> = conditioned(&run).into_iter().map(|f| f.4).collect();
    found.sort();
    assert_eq!(
        found,
        vec!["dark", "dark :focus", "dark :hover"],
        "{}",
        run.report
    );
}

#[test]
fn a_viewport_does_not_inherit_the_previous_layout() {
    let site = one_page(
        ".container { max-width: 720px } a { overflow-wrap: anywhere }
         .col { display: flex; flex-direction: column }
         @media (min-width: 1152px) { .main { width: 100% } .wide-flex { display: flex } }",
        "<div class=col><div><div class=wide-flex><div class=main><main><div><div class=container>
         <footer class=col><div><a href=/next><span><span>Integrate</span></span></a></div></footer>
         </div></div></main></div></div></div></div>",
    );
    let found = |viewports: &str| {
        conditioned(&layout(
            site.path(),
            &["-v", viewports, "--rule", "mid-word"],
        ))
    };
    assert!(found("1440x900").is_empty());
    assert!(found("768x1024,1440x900").is_empty());
}

#[test]
fn contrast_reaches_text_scrolled_out_of_sight() {
    let site = one_page(
        ".box { height: 30px; margin: 0 0 8px } .box p { margin: 0 0 30px; color: #aaa }
         .scroll { overflow: auto } .cut { overflow: hidden }",
        "<div class=\"box scroll\"><p>First</p><p>Second</p></div>
         <div class=\"box cut\"><p>Third</p><p>Fourth</p></div>",
    );
    let run = layout(site.path(), &["-v", "800x600", "--rule", "contrast"]);
    let paths: Vec<String> = conditioned(&run).into_iter().map(|f| f.2).collect();
    assert_eq!(
        paths,
        vec![
            "html > body > div.box.scroll > p",
            "html > body > div.box.scroll > p[2]",
            "html > body > div.box.cut[2] > p",
        ],
        "{}",
        run.report
    );
}

#[test]
fn blank_text_has_no_contrast() {
    let site = one_page(
        ".faint { color: #eee }",
        "<p>One<span class=faint> </span>two</p>",
    );
    let run = layout(site.path(), &["-v", "800x600", "--rule", "contrast"]);
    assert!(conditioned(&run).is_empty(), "{}", run.report);
}

#[test]
fn focus_reaches_controls_scrolled_out_of_sight() {
    let site = one_page(
        "a { outline: none } .box { height: 30px } .box p { margin: 0 0 30px }
         .scroll { overflow: auto } .cut { overflow: hidden }",
        "<div class=\"box scroll\"><p><a href=/a>First</a></p><p><a href=/b>Second</a></p></div>
         <div class=\"box cut\"><p><a href=/c>Third</a></p><p><a href=/d>Fourth</a></p></div>",
    );
    let run = layout(site.path(), &["-v", "800x600", "--rule", "focus-visible"]);
    let paths: Vec<String> = conditioned(&run).into_iter().map(|f| f.2).collect();
    assert_eq!(
        paths,
        vec![
            "html > body > div.box.scroll > p > a",
            "html > body > div.box.scroll > p[2] > a",
            "html > body > div.box.cut[2] > p > a",
        ],
        "{}",
        run.report
    );
}

#[test]
fn transitions_are_judged_at_their_end() {
    let site = one_page(
        ":root { --c: #000 } [data-theme=x] { --c: #eee }
         p { color: var(--c); transition: color 1s }
         a { color: #000; outline: none; transition: all .2s } a:hover { color: #ddd }
         a:focus { background: #003; color: #fff }",
        "<p>Themed</p><p><a href=/x>Link</a></p>",
    );
    let run = layout(
        site.path(),
        &[
            "-v",
            "800x600",
            "--rule",
            "contrast,focus-visible",
            "--state",
            "hover",
            "--theme",
            "x:data-theme=x",
        ],
    );
    let mut found: Vec<(String, String, String)> = conditioned(&run)
        .into_iter()
        .map(|f| (f.1, f.2, f.4))
        .collect();
    found.sort();
    assert_eq!(
        found,
        vec![
            ("contrast".into(), "html > body > p".into(), "x".into()),
            (
                "contrast".into(),
                "html > body > p[2] > a".into(),
                ":hover".into()
            ),
            (
                "contrast".into(),
                "html > body > p[2] > a".into(),
                "x :hover".into()
            ),
        ],
        "{}",
        run.report
    );
}

#[test]
fn focus_is_judged_after_hover_is_cleared() {
    let site = one_page(
        "a { outline: none } a:hover, a:focus-visible { outline: 2px solid #0052cc } p:hover { opacity: .9 }",
        "<p><a href=/a>One</a> <a href=/b>Two</a></p>",
    );
    let run = layout(
        site.path(),
        &[
            "-v",
            "800x600",
            "--rule",
            "contrast,focus-visible",
            "--state",
            "hover",
        ],
    );
    assert!(conditioned(&run).is_empty(), "{}", run.report);
}

#[test]
fn form_controls_follow_the_color_scheme() {
    let site = one_page(
        ":root { color-scheme: dark } body { background: #111; color: #eee }
         button, input { font: inherit; color: inherit }",
        "<p><button>Go</button> <input value=Field></p>",
    );
    let run = layout(site.path(), &["-v", "800x600", "--rule", "contrast"]);
    assert!(conditioned(&run).is_empty(), "{}", run.report);
}

#[test]
fn focus_is_rejudged_where_a_media_query_changes_it() {
    let site = one_page(
        "a { outline: none } @media (min-width: 1000px) { a:focus { outline: 2px solid #005fcc } }",
        "<p><a href=/a>Link</a></p>",
    );
    let run = layout(
        site.path(),
        &["-v", "800x600,1200x800", "--rule", "focus-visible"],
    );
    let found = findings(&run);
    assert_eq!(found.len(), 1, "{}", run.report);
    assert_eq!(found[0].4, vec![[800, 800]]);
}

#[test]
fn focus_is_rejudged_where_another_rule_matches() {
    let site = one_page(
        "a:focus { outline: 2px solid #005fcc } @media (max-width: 900px) { p a { outline: none !important } }",
        "<p><a href=/a>Link</a></p>",
    );
    let run = layout(
        site.path(),
        &["-v", "1200x800,800x600", "--rule", "focus-visible"],
    );
    let found = findings(&run);
    assert_eq!(found.len(), 1, "{}", run.report);
    assert_eq!(found[0].4, vec![[800, 800]]);
}

#[test]
fn focus_contrast_follows_the_text_size_at_each_viewport() {
    let site = one_page(
        "a { font-size: 3vw; color: #000 } a:focus { color: #949494 }",
        "<p><a href=/a>Link</a></p>",
    );
    let run = layout(
        site.path(),
        &[
            "-v",
            "1000x800,600x600",
            "--rule",
            "contrast",
            "--state",
            "focus",
        ],
    );
    let found = findings(&run);
    assert_eq!(found.len(), 1, "{}", run.report);
    assert_eq!(found[0].4, vec![[600, 600]]);
}
