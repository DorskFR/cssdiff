use std::path::Path;
use std::process::Command;

use serde_json::{Value, json};

const PAGE: &str = r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><style>
@font-face { font-family: "Site"; src: url("fonts/DejaVuSans-Latin.ttf"); }
body { margin: 0; font: 16px/1.4 "Site"; color: #111; background: #fff; }
@media (prefers-color-scheme: dark) { body { color: #eee; background: #111; } }
.gradient { background: linear-gradient(#fff, #000); }
.image { background-image: url(hero.png); }
.hero { position: relative; height: 80px; }
.hero .caption { position: absolute; top: 8px; left: 8px; margin: 0; }
</style></head><body>
<p class="solid">Solid</p>
<p class="gradient">Gradient</p>
<p class="image">Image</p>
<div class="hero"><img src="hero.png" width="200" height="80" alt=""><p class="caption">Overlay</p></div>
</body></html>"#;

const EXCEPTIONS: &str = r#"{"constraints": {"contrast-exceptions": [
  {"selector": ".gradient, .image", "reason": "scrim reviewed"},
  {"selector": ".hero", "reason": "caption over a dark photo, reviewed"}
]}}"#;

struct Run {
    code: i32,
    report: Value,
    stdout: String,
    stderr: String,
}

fn site(pages: usize) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("fonts")).unwrap();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fonts/DejaVuSans-Latin.ttf"),
        dir.path().join("fonts/DejaVuSans-Latin.ttf"),
    )
    .unwrap();
    for i in 0..pages {
        std::fs::write(dir.path().join(format!("p{i}.html")), PAGE).unwrap();
    }
    std::fs::write(dir.path().join("exceptions.json"), EXCEPTIONS).unwrap();
    dir
}

fn layout(site: &Path, args: &[&str]) -> Run {
    let mut all = vec!["layout", "-v", "390x844,1280x800", "--theme", "dark"];
    all.extend_from_slice(args);
    let site = site.to_str().unwrap().to_string();
    all.push(&site);
    let out = Command::new(env!("CARGO_BIN_EXE_cssdiff"))
        .args(&all)
        .output()
        .unwrap();
    Run {
        code: out.status.code().unwrap(),
        report: serde_json::from_slice(&out.stdout).unwrap_or(Value::Null),
        stdout: String::from_utf8(out.stdout).unwrap(),
        stderr: String::from_utf8(out.stderr).unwrap(),
    }
}

#[test]
fn coverage_counts_unverified_text_by_reason_in_each_theme() {
    let dir = site(1);
    let run = layout(dir.path(), &["--json"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    let coverage = run.report["pages"][0]["coverage"].as_array().unwrap();
    let rows: Vec<(Value, Value)> = coverage
        .iter()
        .map(|c| (c["theme"].clone(), c["viewport_class"].clone()))
        .collect();
    assert_eq!(
        rows,
        [
            (Value::Null, json!("compact")),
            (Value::Null, json!("expanded")),
            (json!("dark"), json!("compact")),
            (json!("dark"), json!("expanded")),
        ]
    );
    for c in coverage {
        assert_eq!(c["checked"], 4, "{c}");
        assert_eq!(c["verified"], 1, "{c}");
        assert_eq!(c["passed"], 1, "{c}");
        assert_eq!(c["unverified"], 3, "{c}");
        assert_eq!(
            c["reasons"],
            json!({"background-image": 1, "blend": 0, "gradient": 1, "positioned-overlap": 1, "text-shadow": 0, "unresolved": 0})
        );
    }
    let reasons: Vec<(String, String)> = run.report["pages"][0]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            (
                f["element"].as_str().unwrap().to_string(),
                f["reason"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        reasons,
        [
            ("html > body > p.gradient[2]".into(), "gradient".into()),
            ("html > body > p.gradient[2]".into(), "gradient".into()),
            ("html > body > p.image[3]".into(), "background-image".into()),
            ("html > body > p.image[3]".into(), "background-image".into()),
            (
                "html > body > div.hero > p.caption".into(),
                "positioned-overlap".into()
            ),
            (
                "html > body > div.hero > p.caption".into(),
                "positioned-overlap".into()
            ),
        ]
    );
}

#[test]
fn required_coverage_fails_until_exceptions_cover_the_unverified_text() {
    let dir = site(1);
    let run = layout(dir.path(), &["--require-contrast-coverage", "100"]);
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert!(
        run.stdout
            .contains("coverage: p0.html [dark] compact: 1 of 4 verified (25.0%), unverified: background-image 1, gradient 1, positioned-overlap 1"),
        "{}",
        run.stdout
    );
    assert!(
        run.stderr
            .contains("contrast coverage under 100%: p0.html compact: 25.0%"),
        "{}",
        run.stderr
    );
    assert_eq!(
        layout(dir.path(), &["--require-contrast-coverage", "25"]).code,
        0
    );

    let config = dir.path().join("exceptions.json");
    let config = config.to_str().unwrap();
    let run = layout(
        dir.path(),
        &[
            "--require-contrast-coverage",
            "100",
            "--config",
            config,
            "--json",
        ],
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(run.report["pages"][0]["findings"], json!([]));
    let c = &run.report["pages"][0]["coverage"][2];
    assert_eq!(c["theme"], "dark");
    assert_eq!(c["verified"], 4);
    assert_eq!(c["unverified"], 0);
    assert_eq!(
        c["exceptions"],
        json!([
            {"path": "/html[1]/body[1]/div[1]/p[1]", "reason": "caption over a dark photo, reviewed"},
            {"path": "/html[1]/body[1]/p[2]", "reason": "scrim reviewed"},
            {"path": "/html[1]/body[1]/p[3]", "reason": "scrim reviewed"},
        ])
    );
}

#[test]
fn coverage_is_the_same_across_runs_and_jobs() {
    let dir = site(6);
    let coverage = |args: &[&str]| -> Vec<Value> {
        let mut all = vec!["--json"];
        all.extend_from_slice(args);
        let run = layout(dir.path(), &all);
        run.report["pages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| json!([p["page"], p["coverage"]]))
            .collect()
    };
    let first = coverage(&[]);
    assert_eq!(first.len(), 6);
    assert_eq!(first, coverage(&[]));
    assert_eq!(first, coverage(&["-j", "1"]));
}

#[test]
fn text_report_is_unchanged_without_the_option() {
    let dir = site(1);
    let run = layout(dir.path(), &[]);
    assert!(!run.stdout.contains("coverage"), "{}", run.stdout);
    assert_eq!(run.code, 0);
}

#[test]
fn hidden_disabled_and_transparent_text_is_counted_as_skipped() {
    let dir = site(0);
    std::fs::write(
        dir.path().join("p0.html"),
        PAGE.replace(
            r#"<p class="solid">Solid</p>"#,
            r#"<p class="solid">Solid</p><p style="visibility: hidden">Invisible</p>
<p aria-disabled="true">Disabled</p><p style="color: transparent">Clear</p>
<p style="position: absolute; left: -999px">Off screen</p>"#,
        ),
    )
    .unwrap();
    let run = layout(dir.path(), &["--json", "--require-contrast-coverage", "0"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    for c in run.report["pages"][0]["coverage"].as_array().unwrap() {
        assert_eq!(c["checked"], 4, "{c}");
        assert_eq!(c["skipped"], 4, "{c}");
    }
    let text = layout(dir.path(), &["--require-contrast-coverage", "0"]);
    assert!(
        text.stdout
            .contains("coverage: p0.html compact: 1 of 4 verified (25.0%), unverified: background-image 1, gradient 1, positioned-overlap 1, 4 skipped"),
        "{}",
        text.stdout
    );
}

fn fixture(name: &str) -> tempfile::TempDir {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("fonts")).unwrap();
    std::fs::copy(
        root.join("fonts/DejaVuSans-Latin.ttf"),
        dir.path().join("fonts/DejaVuSans-Latin.ttf"),
    )
    .unwrap();
    std::fs::copy(
        root.join("contrast").join(name),
        dir.path().join("index.html"),
    )
    .unwrap();
    dir
}

fn contrast_of(dir: &Path) -> (Vec<String>, Value) {
    let out = Command::new(env!("CARGO_BIN_EXE_cssdiff"))
        .args(["layout", "--json", "--rule", "contrast", "-v", "390x844"])
        .args(["--require-contrast-coverage", "0"])
        .arg(dir.join("index.html"))
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    let failed = report["pages"][0]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["element"].as_str().unwrap().to_string())
        .collect();
    (failed, report["pages"][0]["coverage"][0].clone())
}

#[test]
fn control_labels_in_the_controls_own_font_are_checked() {
    let dir = fixture("buttons-bad.html");
    let (failed, coverage) = contrast_of(dir.path());
    assert_eq!(
        failed,
        [
            "html > body > p > button.faint",
            "html > body > p[2] > button.faint > span",
            "html > body > p[3] > input.faint",
            "html > body > p[3] > input.faint[2]",
            "html > body > p[3] > input.faint[3]",
            "html > body > details > summary.faint",
            "html > body > p[4] > span.btn.faint",
            "html > body > p[4] > a.btn.faint",
        ]
    );
    assert_eq!(coverage["checked"], 8, "{coverage}");
    assert_eq!(coverage["failed"], 8, "{coverage}");
}

#[test]
fn disabled_controls_are_skipped_and_enabled_ones_pass() {
    let dir = fixture("buttons-good.html");
    let (failed, coverage) = contrast_of(dir.path());
    assert!(failed.is_empty(), "{failed:?}");
    assert_eq!(coverage["checked"], 4, "{coverage}");
    assert_eq!(coverage["passed"], 4, "{coverage}");
    assert_eq!(coverage["skipped"], 3, "{coverage}");
}

#[test]
fn positioned_text_is_measured_only_when_nothing_else_is_under_it() {
    let dir = fixture("positioned.html");
    let out = Command::new(env!("CARGO_BIN_EXE_cssdiff"))
        .args(["layout", "--json", "--rule", "contrast", "-v", "390x844"])
        .args(["--state", "none", "--require-contrast-coverage", "0"])
        .arg(dir.path().join("index.html"))
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    let findings: Vec<(String, String, String)> = report["pages"][0]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            (
                f["element"].as_str().unwrap().to_string(),
                f["severity"].as_str().unwrap().to_string(),
                f["reason"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect();
    let finding = |element: &str, severity: &str, reason: &str| {
        (
            element.to_string(),
            severity.to_string(),
            reason.to_string(),
        )
    };
    assert_eq!(
        findings,
        [
            finding(
                "html > body > section.list > div.rows > div.row.add[2] > span.faint",
                "error",
                ""
            ),
            finding(
                "html > body > section.list > div.rows > div.row.sel[3] > span.ok",
                "unverified",
                "positioned-overlap"
            ),
            finding(
                "html > body > section.photo[2] > p.over",
                "unverified",
                "positioned-overlap"
            ),
            finding(
                "html > body > section.stack[3] > span.over",
                "unverified",
                "positioned-overlap"
            ),
            finding(
                "html > body > section.out[4] > div.tint > span.below",
                "unverified",
                "positioned-overlap"
            ),
            finding(
                "html > body > section.pin[5] > div.scroller > span.pinned",
                "unverified",
                "positioned-overlap"
            ),
            finding(
                "html > body > div.fixed",
                "unverified",
                "positioned-overlap"
            ),
        ],
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let coverage = &report["pages"][0]["coverage"][0];
    assert_eq!(coverage["passed"], 5, "{coverage}");
    assert_eq!(coverage["failed"], 1, "{coverage}");
    assert_eq!(coverage["reasons"]["positioned-overlap"], 6, "{coverage}");
}
