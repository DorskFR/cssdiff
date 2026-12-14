use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

mod common;
use common::serve;

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

impl Run {
    fn json(&self) -> Value {
        serde_json::from_str(&self.stdout).unwrap_or(Value::Null)
    }
}

fn cssdiff(args: &[&str]) -> Run {
    let out = Command::new(env!("CARGO_BIN_EXE_cssdiff"))
        .args(args)
        .output()
        .unwrap();
    Run {
        code: out.status.code().unwrap(),
        stdout: String::from_utf8(out.stdout).unwrap(),
        stderr: String::from_utf8(out.stderr).unwrap(),
    }
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/input")
        .join(name)
}

fn arg(path: &Path) -> &str {
    path.to_str().unwrap()
}

fn tree_names(run: &Run) -> Vec<String> {
    run.json()
        .as_array()
        .unwrap_or_else(|| panic!("no tree: {}", run.stderr))
        .iter()
        .flat_map(|t| t["nodes"].as_array().unwrap().iter())
        .map(|n| n["name"].as_str().unwrap_or_default().to_string())
        .collect()
}

fn pages_of(report: &Value) -> Vec<String> {
    report["pages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["page"].as_str().unwrap().to_string())
        .collect()
}

fn errors_of(report: &Value) -> Vec<(String, String)> {
    report["errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["page"].as_str().unwrap().to_string(),
                e["error"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

#[test]
fn shift_jis_page_is_decoded_from_disk() {
    let page = fixture("sjis/index.html");
    let run = cssdiff(&["a11y", "--tree", "--json", "-v", "800x600", arg(&page)]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    let names = tree_names(&run);
    assert!(names.iter().any(|n| n == "送信する"), "{names:?}");
}

#[test]
fn shift_jis_page_is_decoded_over_http() {
    let server = serve(&fixture("sjis"));
    let run = cssdiff(&[
        "a11y", "--tree", "--json", "-v", "800x600", &server, "--routes", "/",
    ]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    let names = tree_names(&run);
    assert!(names.iter().any(|n| n == "送信する"), "{names:?}");
}

#[test]
fn bom_http_equiv_and_invalid_bytes_are_decoded() {
    use cssdiff::page::decode_html;
    let mut utf16 = vec![0xFF, 0xFE];
    utf16.extend("<p>日本</p>".encode_utf16().flat_map(u16::to_le_bytes));
    assert_eq!(decode_html(&utf16), "<p>日本</p>");

    let mut euc =
        br#"<meta http-equiv="Content-Type" content="text/html; charset=EUC-JP"><p>"#.to_vec();
    euc.extend([0xC6, 0xFC, 0xCB, 0xDC]);
    assert!(
        decode_html(&euc).ends_with("<p>日本"),
        "{}",
        decode_html(&euc)
    );

    let commented = b"<!-- <meta charset=shift_jis> --><p>\x93\xfa</p>";
    assert_eq!(
        decode_html(commented),
        "<!-- <meta charset=shift_jis> --><p>\u{FFFD}\u{FFFD}</p>"
    );

    assert_eq!(
        decode_html(b"<meta charset=utf-16le><p>\xff</p>"),
        "<meta charset=utf-16le><p>\u{FFFD}</p>"
    );
}

#[test]
fn a_broken_page_is_an_error_entry_in_the_diff() {
    let (before, after) = (fixture("three/before"), fixture("three/after"));
    let run = cssdiff(&[
        "--json",
        "-p",
        "color",
        "-v",
        "800x600",
        arg(&before),
        arg(&after),
    ]);
    assert_eq!(run.code, 2, "{}", run.stderr);
    let report = run.json();
    assert_eq!(pages_of(&report), ["a.html", "b.html"], "{}", run.stdout);
    let changed: Vec<_> = report["pages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            p["changes"][0]["after"]
                .as_str()
                .unwrap_or_default()
                .to_string()
        })
        .collect();
    assert_eq!(changed, ["rgb(0, 0, 255)", "rgb(0, 0, 255)"]);
    let errors = errors_of(&report);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].0, "c.html");
    assert!(errors[0].1.contains("gone.css"), "{errors:?}");
    assert!(
        run.stderr.contains("1 page(s) could not be checked"),
        "{}",
        run.stderr
    );

    let text = cssdiff(&["-p", "color", "-v", "800x600", arg(&before), arg(&after)]);
    assert_eq!(text.code, 2, "{}", text.stderr);
    assert!(text.stdout.contains("a.html\n"), "{}", text.stdout);
    assert!(text.stdout.contains("b.html\n"), "{}", text.stdout);
    assert!(text.stdout.contains("c.html\n  error: "), "{}", text.stdout);
}

#[test]
fn a_broken_page_is_an_error_entry_in_layout_a11y_and_tokens() {
    let site = fixture("three/after");
    let fonts = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fonts");
    for (command, rule, extra) in [
        ("layout", "tap-target", &["--font-dir", arg(&fonts)][..]),
        ("a11y", "no-name", &[][..]),
    ] {
        let run = cssdiff(&[&[command, "--json", "-v", "800x600"], extra, &[arg(&site)]].concat());
        assert_eq!(run.code, 2, "{command}: {}", run.stderr);
        let report = run.json();
        let flagged: Vec<_> = report["pages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| {
                p["findings"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|f| f["rule"] == rule)
            })
            .map(|p| p["page"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(flagged, ["a.html", "b.html"], "{command}: {}", run.stdout);
        let errors = errors_of(&report);
        assert_eq!(errors.len(), 1, "{command}: {errors:?}");
        assert_eq!(errors[0].0, "c.html", "{command}");

        let text = cssdiff(&[command, "-v", "800x600", arg(&site)]);
        assert_eq!(text.code, 2, "{command}: {}", text.stderr);
        assert!(
            text.stdout.contains("c.html\n  error: "),
            "{command}: {}",
            text.stdout
        );
    }

    let tokens = cssdiff(&["tokens", "--json", "-v", "800x600", arg(&site)]);
    assert_eq!(tokens.code, 2, "{}", tokens.stderr);
    assert_eq!(errors_of(&tokens.json())[0].0, "c.html");
    assert_eq!(tokens.json()["pages"], 2);

    let tree = cssdiff(&["a11y", "--tree", "-v", "800x600", arg(&site)]);
    assert_eq!(tree.code, 2, "{}", tree.stderr);
    assert!(tree.stdout.contains("a.html (800x600)"), "{}", tree.stdout);
    assert!(tree.stdout.contains("c.html\n  error: "), "{}", tree.stdout);
}

#[test]
fn a_page_without_its_stylesheets_is_not_identical() {
    let tmp = tempfile::tempdir().unwrap();
    let html = r#"<!doctype html><link rel="stylesheet" href="/docs/app.css"><p>x</p>"#;
    let (b, a) = (tmp.path().join("b"), tmp.path().join("a"));
    for dir in [&b, &a] {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("index.html"), html).unwrap();
        std::fs::write(dir.join("app.css"), "p{color:red}").unwrap();
    }
    let run = cssdiff(&["--json", "-v", "800x600", arg(&b), arg(&a)]);
    assert_eq!(run.code, 2, "{}", run.stderr);
    let errors = errors_of(&run.json());
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].0, "index.html");
    assert!(
        errors[0].1.contains("loaded none of its stylesheets"),
        "{errors:?}"
    );
    assert!(errors[0].1.contains("docs/app.css"), "{errors:?}");
    assert!(!run.stderr.contains("identical"), "{}", run.stderr);

    std::fs::create_dir_all(b.join("docs")).unwrap();
    std::fs::write(b.join("docs/app.css"), "p{color:red}").unwrap();
    let one_side = cssdiff(&["--json", "-v", "800x600", arg(&b), arg(&a)]);
    assert_eq!(one_side.code, 2, "{}", one_side.stderr);
    let errors = errors_of(&one_side.json());
    assert!(errors[0].1.contains(arg(&a)), "{errors:?}");
}

#[test]
fn base_without_a_leading_slash_is_the_same_prefix() {
    let (before, after) = (fixture("base/before"), fixture("base/after"));
    let report = |base: &str| {
        let run = cssdiff(&[
            "--json",
            "-v",
            "800x600",
            "-p",
            "color",
            "-b",
            base,
            arg(&before),
            arg(&after),
        ]);
        assert_eq!(run.code, 1, "--base {base}: {}", run.stderr);
        assert!(
            !run.stderr.contains("warning"),
            "--base {base}: {}",
            run.stderr
        );
        run.json()
    };
    let slash = report("/docs");
    assert_eq!(slash["pages"][0]["changes"][0]["after"], "rgb(0, 0, 255)");
    for base in ["docs", "docs/", "/docs/"] {
        assert_eq!(report(base), slash, "--base {base}");
    }
    for layout in ["layout", "a11y", "tokens"] {
        let run = cssdiff(&[layout, "--json", "-v", "800x600", "-b", "docs", arg(&after)]);
        assert!(run.code < 2, "{layout} --base docs: {}", run.stderr);
        assert!(
            !run.stderr.contains("cannot read"),
            "{layout}: {}",
            run.stderr
        );
    }
}

#[test]
fn base_with_a_scheme_query_or_fragment_is_rejected() {
    let (before, after) = (fixture("base/before"), fixture("base/after"));
    for base in ["http://x", "/docs?v=1", "/docs#top"] {
        let run = cssdiff(&["-b", base, arg(&before), arg(&after)]);
        assert_eq!(run.code, 2, "--base {base}: {}", run.stderr);
        assert!(
            run.stderr.contains("not a path prefix"),
            "--base {base}: {}",
            run.stderr
        );
        let layout = cssdiff(&["layout", "-b", base, arg(&after)]);
        assert_eq!(layout.code, 2, "layout --base {base}: {}", layout.stderr);
    }
}

#[test]
fn base_url_escapes_hash_and_question_mark_in_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let html = r#"<!doctype html><link rel="stylesheet" href="app.css"><p>x</p>"#;
    for (side, color) in [("b", "red"), ("a", "blue")] {
        let dir = tmp.path().join(side).join("v#1?x");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("index.html"), html).unwrap();
        std::fs::write(dir.join("app.css"), format!("p{{color:{color}}}")).unwrap();
    }
    let (b, a) = (tmp.path().join("b"), tmp.path().join("a"));
    let run = cssdiff(&["--json", "-v", "800x600", "-p", "color", arg(&b), arg(&a)]);
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert_eq!(
        run.json()["pages"][0]["changes"][0]["after"],
        "rgb(0, 0, 255)"
    );
}

#[test]
fn routes_naming_another_host_are_rejected() {
    let server = serve(&fixture("base/before"));
    for route in ["//pricing", "/\\pricing", "/x://y"] {
        let run = cssdiff(&["--json", &server, &server, "--routes", route]);
        assert_eq!(run.code, 2, "--routes {route}: {}", run.stderr);
        assert!(
            run.stderr.contains("must be a path on the server"),
            "--routes {route}: {}",
            run.stderr
        );
        let layout = cssdiff(&["layout", &server, "--routes", route]);
        assert_eq!(layout.code, 2, "layout --routes {route}: {}", layout.stderr);
    }
    let tmp = tempfile::tempdir().unwrap();
    let list = tmp.path().join("routes.txt");
    std::fs::write(&list, "/\n//pricing\n").unwrap();
    let run = cssdiff(&[&server, &server, "--routes", arg(&list)]);
    assert_eq!(run.code, 2, "{}", run.stderr);
    assert!(
        run.stderr.contains("must be a path on the server"),
        "{}",
        run.stderr
    );

    let query = cssdiff(&["--json", &server, &server, "--routes", "/?next=http://x"]);
    assert_eq!(query.code, 0, "{}", query.stderr);
}

#[test]
fn a_server_path_is_the_prefix_of_every_route() {
    let before = serve(&fixture("prefix/before"));
    let after = serve(&fixture("prefix/after"));
    for app in [format!("{before}/app/"), format!("{before}/app")] {
        let tree = cssdiff(&[
            "a11y", "--tree", "--json", "-v", "800x600", &app, "--routes", "/about",
        ]);
        assert_eq!(tree.code, 0, "{app}: {}", tree.stderr);
        let names = tree_names(&tree);
        assert!(
            names.iter().any(|n| n == "About the app"),
            "{app}: {names:?}"
        );
    }

    let run = cssdiff(&[
        "--json",
        "-v",
        "800x600",
        "-p",
        "color",
        &format!("{before}/app/"),
        &format!("{after}/app/"),
        "--routes",
        "/about",
    ]);
    assert_eq!(run.code, 1, "{}", run.stderr);
    let report = run.json();
    assert_eq!(report["pages"][0]["changes"][0]["after"], "rgb(0, 0, 255)");
    assert!(report["pages"][0].get("status").is_none(), "{report}");
}

#[test]
fn route_urls_keep_the_server_path() {
    use cssdiff::page::route_url;
    let origin = url::Url::parse("http://h:1/app/?x=1#f").unwrap();
    assert_eq!(
        route_url(&origin, "/about").as_str(),
        "http://h:1/app/about"
    );
    assert_eq!(route_url(&origin, "/").as_str(), "http://h:1/app/");
    assert_eq!(
        route_url(&origin, "/a?b=c#d").as_str(),
        "http://h:1/app/a?b=c"
    );
    let root = url::Url::parse("http://h:1").unwrap();
    assert_eq!(route_url(&root, "/about").as_str(), "http://h:1/about");
}

#[test]
fn a_served_page_without_its_stylesheets_is_an_error() {
    let server = serve(&fixture("three/after"));
    let run = cssdiff(&[
        "--json", "-v", "800x600", &server, &server, "--routes", "/a,/c",
    ]);
    assert_eq!(run.code, 2, "{}", run.stderr);
    let report = run.json();
    assert_eq!(pages_of(&report), ["/a"]);
    let errors = errors_of(&report);
    assert_eq!(errors[0].0, "/c");
    assert!(errors[0].1.contains("/gone.css"), "{errors:?}");
}
