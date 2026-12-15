use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

/// `(rule, element, subject)` of every error on the `flow/` fixture page.
fn errors(page: &str, rules: &str) -> Vec<(String, String, String)> {
    errors_with(page, rules, &fixtures().join("flow/single-line.json"))
}

fn errors_with(page: &str, rules: &str, config: &Path) -> Vec<(String, String, String)> {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("fonts")).unwrap();
    std::fs::copy(
        fixtures().join("fonts/DejaVuSans-Latin.ttf"),
        dir.path().join("fonts/DejaVuSans-Latin.ttf"),
    )
    .unwrap();
    let file = dir.path().join(page);
    std::fs::copy(fixtures().join("flow").join(page), &file).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_cssdiff"))
        .args(["layout", "--json", "--rule", rules, "--config"])
        .arg(config)
        .args(["-v", "390x844,1024x768"])
        .arg(&file)
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stderr)));
    let mut found: Vec<(String, String, String)> = report["pages"][0]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["severity"] == "error")
        .map(|f| {
            let s = |k: &str| f[k].as_str().unwrap().to_string();
            (s("rule"), s("element"), s("subject"))
        })
        .collect();
    found.sort();
    found
}

fn error(rule: &str, element: &str, subject: &str) -> (String, String, String) {
    (rule.into(), element.into(), subject.into())
}

const ROWS: &str = "single-line,row-mismatch";

#[test]
fn badges_out_of_the_flow_make_no_line_and_no_baseline() {
    assert_eq!(errors("badge.html", ROWS), []);
}

#[test]
fn a_badge_in_the_flow_is_a_second_line_and_moves_the_baseline() {
    let tab = "html > body > main > nav.tabs > button.tab";
    assert_eq!(
        errors("badge-in-flow.html", ROWS),
        [
            error(
                "row-mismatch",
                &format!("{tab}[2]"),
                &format!("text baseline differs from {tab}")
            ),
            error(
                "row-mismatch",
                &format!("{tab}[3]"),
                &format!("text baseline differs from {tab}[2]")
            ),
            error("single-line", &format!("{tab}[2]"), "wraps onto 2 lines"),
        ]
    );
}

#[test]
fn an_ellipsis_on_a_child_is_truncation_not_overflow() {
    assert_eq!(errors("ellipsis.html", "single-line"), []);
}

#[test]
fn a_child_cut_without_ellipsis_or_spilling_still_fails() {
    assert_eq!(
        errors("ellipsis-missing.html", "single-line"),
        [
            error(
                "single-line",
                "html > body > main > nav > a",
                "clipped by html > body > main > nav > a > span.label"
            ),
            error(
                "single-line",
                "html > body > main > nav > a[2]",
                "spills out of its box"
            ),
        ]
    );
}

#[test]
fn targets_scrolled_out_of_view_take_no_pointer() {
    assert_eq!(errors("scroll.html", "tap-target"), []);
}

#[test]
fn a_target_in_view_under_another_still_fails() {
    let found = errors("scroll-visible.html", "tap-target");
    assert!(!found.is_empty());
    assert!(
        found.iter().all(|f| {
            f.1
            == "html > body > main > aside.panel > button.collapse"
            && f.2.starts_with(
                "hit area overlaps html > body > main > aside.panel > div.content > nav > button"
            )
        }),
        "{found:?}"
    );
}

#[test]
fn controls_of_unrelated_regions_are_not_a_row() {
    assert_eq!(errors("regions.html", "row-mismatch"), []);
}

#[test]
fn controls_of_one_row_through_wrappers_and_groups_still_fail() {
    let short = "html > body > main > ul.bar > li[2] > button#short";
    let first = "html > body > main > ul.bar > li > button";
    let day = "html > body > main > div.tier > div.seg > button#day";
    let filter = "html > body > main > div.tier > button";
    assert_eq!(
        errors("regions-mismatched.html", "row-mismatch"),
        [
            error(
                "row-mismatch",
                day,
                &format!("height differs from {filter}")
            ),
            error(
                "row-mismatch",
                day,
                &format!("text baseline differs from {filter}")
            ),
            error(
                "row-mismatch",
                short,
                &format!("height differs from {first}")
            ),
            error(
                "row-mismatch",
                short,
                &format!("text baseline differs from {first}")
            ),
        ]
    );
}

#[test]
fn a_composite_control_is_one_box_towards_its_neighbours() {
    let row = "html > body > main > div.row";
    assert_eq!(
        errors("composite.html", "row-mismatch"),
        [
            error(
                "row-mismatch",
                &format!("{row}[2] > div#low.seg.low"),
                &format!("height differs from {row}[2] > button")
            ),
            error(
                "row-mismatch",
                &format!("{row}[3] > div.seg > button#two[2]"),
                &format!("height differs from {row}[3] > div.seg > button")
            ),
        ]
    );
}

#[test]
fn a_composite_without_a_box_of_its_own_is_the_box_of_its_controls() {
    let row = "html > body > main > div.row[4]";
    assert_eq!(
        errors("composite-strip.html", "row-mismatch"),
        [error(
            "row-mismatch",
            &format!("{row} > button#next.primary"),
            &format!("height differs from {row} > div.set")
        )]
    );
}

#[test]
fn a_selector_from_the_config_makes_a_composite() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.json");
    std::fs::write(&config, r#"{"constraints": {}}"#).unwrap();
    let row = "html > body > main > div.row[4]";
    assert!(
        errors_with("composite.html", "row-mismatch", &config).contains(&error(
            "row-mismatch",
            &format!("{row} > div.chips > button"),
            &format!("height differs from {row} > button")
        ))
    );
    assert!(
        !errors("composite.html", "row-mismatch")
            .iter()
            .any(|(_, element, _)| element.contains("chips"))
    );
}

#[test]
fn targets_without_pointer_events_are_not_tap_targets() {
    assert_eq!(
        errors("pointer.html", "tap-target"),
        [
            error(
                "tap-target",
                "html > body > main > div.stack.live[2] > span.cell > button",
                "smaller than 24px"
            ),
            error(
                "tap-target",
                "html > body > main > div.stack.live[2] > span.cell[2] > button#e",
                "smaller than 24px"
            ),
        ]
    );
}

#[test]
fn a_control_nested_in_another_belongs_to_it_not_to_its_row() {
    let row = "html > body > main > div.row";
    let tiny = format!("{row}[4] > div.tabs > button#tiny.close[2]");
    let tab = format!("{row}[4] > div.tabs > button.tab");
    assert_eq!(
        errors("nested.html", "row-mismatch"),
        [
            error(
                "row-mismatch",
                &format!("{row}[2] > button#short.chip"),
                &format!("height differs from {row}[2] > input#boxed")
            ),
            error("row-mismatch", &tiny, &format!("height differs from {tab}")),
            error(
                "row-mismatch",
                &tiny,
                &format!("text baseline differs from {tab}")
            ),
        ]
    );
}
