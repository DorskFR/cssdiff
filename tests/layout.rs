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
        run.stderr.contains("text with no font was not checked"),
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
fn unemulated_wrapping_is_skipped_not_checked() {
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
    assert_eq!(findings(&run).len(), 1, "{:?}", findings(&run));
    let skipped: Vec<String> = run.report["pages"][0]["skipped"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["reason"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        skipped,
        vec!["text-wrap: balance", "hyphens: auto", "text-wrap: pretty"]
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
        &["--widths", "250..350", "--baseline", baseline],
    );
    assert_eq!(
        run.code, 0,
        "a width shift keeps the finding known: {}",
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
