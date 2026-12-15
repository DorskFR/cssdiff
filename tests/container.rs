use std::path::{Path, PathBuf};
use std::process::Command;

use cssdiff::Size;
use cssdiff::page::{Page, Source};
use serde_json::Value;

fn repo() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn fixture(name: &str) -> PathBuf {
    repo().join("tests/fixtures/container").join(name)
}

fn fonts() -> PathBuf {
    repo().join("tests/fixtures/fonts")
}

struct Run {
    code: i32,
    stdout: String,
    report: Value,
    stderr: String,
}

fn cssdiff(args: &[&str]) -> Run {
    let out = Command::new(env!("CARGO_BIN_EXE_cssdiff"))
        .args(args)
        .output()
        .unwrap();
    let stdout = String::from_utf8(out.stdout).unwrap();
    Run {
        code: out.status.code().unwrap(),
        report: serde_json::from_str(&stdout).unwrap_or(Value::Null),
        stdout,
        stderr: String::from_utf8(out.stderr).unwrap(),
    }
}

fn layout(page: &str, args: &[&str]) -> Run {
    let page = fixture(page);
    let fonts = fonts();
    let mut all = vec![
        "layout",
        "--json",
        "--font-dir",
        fonts.to_str().unwrap(),
        page.to_str().unwrap(),
    ];
    all.extend_from_slice(args);
    cssdiff(&all)
}

fn findings(run: &Run) -> Vec<(String, String, String, String)> {
    run.report["pages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|p| p["findings"].as_array().unwrap().iter())
        .map(|f| {
            let s = |k: &str| f[k].as_str().unwrap_or_default().to_string();
            (s("rule"), s("severity"), s("path"), f["widths"].to_string())
        })
        .collect()
}

#[test]
fn a_row_that_overflows_once_its_container_query_applies_fails() {
    let bad = layout("row-bad.html", &[]);
    assert_eq!(bad.code, 1, "{}", bad.stderr);
    let found = findings(&bad);
    assert!(
        found.contains(&(
            "overflow".into(),
            "error".into(),
            "/html[1]/body[1]/main[1]/div[1]/div[1]/button[6]".into(),
            "[[768,768]]".into()
        )),
        "{found:?}"
    );

    let good = layout("row-good.html", &[]);
    assert_eq!(good.code, 0, "{found:?}\n{}", good.stdout);
}

fn page_at(file: &str, width: u32) -> Page {
    let source = Source::Dir {
        root: fixture(""),
        base: String::new(),
    };
    let fonts = cssdiff::fonts::context(&[fonts()]).unwrap();
    let mut page = Page::load(&source, Path::new(file), Some(&fonts)).unwrap();
    page.resolve_at(Size { width, height: 900 });
    page
}

fn box_of(page: &Page, selector: &str) -> (f32, f32) {
    let node = page
        .doc
        .query_selector(selector)
        .unwrap()
        .unwrap_or_else(|| panic!("no {selector}"));
    let size = page.doc.get_node(node).unwrap().final_layout().size;
    (size.width, size.height)
}

#[test]
fn queries_follow_the_laid_out_container() {
    let width = |page: &Page, selector| box_of(page, selector).0;
    for (viewport, expected) in [
        (
            380,
            [10.0, 10.0, 10.0, 70.0, 10.0, 10.0, 10.0, 15.0, 66.0, 77.0],
        ),
        (
            600,
            [10.0, 50.0, 60.0, 70.0, 10.0, 10.0, 10.0, 15.0, 10.0, 77.0],
        ),
        (
            800,
            [40.0, 50.0, 60.0, 70.0, 10.0, 10.0, 10.0, 15.0, 44.0, 77.0],
        ),
        (
            1200,
            [40.0, 50.0, 60.0, 70.0, 10.0, 10.0, 33.0, 15.0, 55.0, 77.0],
        ),
    ] {
        let page = page_at("queries.html", viewport);
        let got = [
            ".a .t", ".mid .t", ".n2 .t", ".s .t", ".s2 .t", ".i .t", ".e .t", ".f .t", ".r .t",
            ".v .t",
        ]
        .map(|s| width(&page, s));
        assert_eq!(got, expected, "at {viewport}px");
        assert_eq!(
            box_of(&page, ".s2").1,
            0.0,
            "a size container ignores its content"
        );
        assert_eq!(
            box_of(&page, ".f").0,
            0.0,
            "an inline-size flex item is sized empty"
        );
        assert_eq!(
            box_of(&page, ".p").1,
            5.0,
            "::before queries its own element"
        );
    }
}

#[test]
fn an_unsupported_query_is_unverified_with_its_reason() {
    let run = layout("unsupported.html", &[]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    let found: Vec<(String, String, String)> = run.report["pages"][0]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            let s = |k: &str| f[k].as_str().unwrap_or_default().to_string();
            (s("rule"), s("severity"), s("reason"))
        })
        .collect();
    assert!(
        found.contains(&(
            "container-query".into(),
            "unverified".into(),
            "style-query".into()
        )),
        "{found:?}"
    );
    assert!(
        run.report["pages"][0]["warnings"]
            .to_string()
            .contains("style-query"),
        "{}",
        run.report
    );
}

#[test]
fn diff_sees_a_change_of_container_query() {
    let before = tempfile::tempdir().unwrap();
    let after = tempfile::tempdir().unwrap();
    std::fs::copy(fixture("row-bad.html"), before.path().join("index.html")).unwrap();
    std::fs::copy(fixture("row-good.html"), after.path().join("index.html")).unwrap();
    let run = cssdiff(&[
        "--json",
        "-v",
        "500x800,1000x800",
        before.path().to_str().unwrap(),
        after.path().to_str().unwrap(),
    ]);
    assert_eq!(run.code, 1, "{}", run.stderr);
    let changes: Vec<(String, String, String, String)> = run.report["pages"][0]["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            let s = |k: &str| c[k].as_str().unwrap_or_default().to_string();
            (
                s("element"),
                s("property"),
                s("after"),
                c["viewports"].to_string(),
            )
        })
        .collect();
    assert_eq!(
        changes,
        [(
            "html > body > main > div.bar > div.actions".into(),
            "flex-wrap".into(),
            "wrap".into(),
            "[\"500x800\"]".into()
        )]
    );
}

#[test]
fn parallel_runs_with_several_stresses_are_identical() {
    let site = repo().join("tests/fixtures/constraints");
    let fonts = fonts();
    let args = |jobs: &'static str| {
        vec![
            "layout".to_string(),
            "--json".into(),
            "--font-dir".into(),
            fonts.to_str().unwrap().into(),
            "--stress".into(),
            "text-spacing,text-200".into(),
            "-j".into(),
            jobs.into(),
            site.to_str().unwrap().into(),
        ]
    };
    let runs: Vec<String> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..10)
            .map(|_| {
                let args = args("8");
                s.spawn(move || {
                    let args: Vec<&str> = args.iter().map(String::as_str).collect();
                    cssdiff(&args).stdout
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let serial = cssdiff(&args("1").iter().map(String::as_str).collect::<Vec<_>>()).stdout;
    assert!(!serial.is_empty());
    for (i, run) in runs.iter().enumerate() {
        assert!(run == &serial, "run {i} differs from -j 1");
    }
}

#[test]
fn container_units_resolve_against_the_query_container() {
    let page = page_at("units.html", 400);
    let got = [
        ".w .t",
        ".s > .t",
        ".inner .t",
        ".self",
        ".pad .t",
        ".m .t",
        ".none .t",
    ]
    .map(|s| box_of(&page, s));
    assert_eq!(
        got,
        [
            (60.0, 10.0),
            (10.0, 10.0),
            (20.0, 20.0),
            (30.0, 5.0),
            (50.0, 10.0),
            (5.0, 7.0),
            (40.0, 10.0),
        ]
    );
    let initials = page.doc.query_selector(".initials").unwrap().unwrap();
    let size = page
        .doc
        .get_node(initials)
        .unwrap()
        .primary_styles()
        .unwrap()
        .slow_clone_font_size()
        .computed_size()
        .px();
    assert!((size - 33.6).abs() < 0.01, "{size}");
}

#[test]
fn text_sized_in_container_units_is_large_text() {
    let run = layout("units.html", &["--rule", "contrast", "-v", "390x844"]);
    assert_eq!(run.code, 0, "{}\n{}", run.stdout, run.stderr);
}

#[test]
fn container_units_resolve_where_used_and_by_the_element_writing_mode() {
    let page = page_at("units-at-use.html", 1000);
    let got = ["#art", "#half", "#v", "#h", "#inline", "#out"].map(|s| box_of(&page, s));
    assert_eq!(
        got,
        [
            (400.0, 200.0),
            (400.0, 100.0),
            (20.0, 30.0),
            (30.0, 20.0),
            (60.0, 20.0),
            (1000.0, 500.0),
        ]
    );
}
