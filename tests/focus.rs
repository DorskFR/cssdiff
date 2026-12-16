use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn findings(page: &str, args: &[&str]) -> Vec<(String, String, String, String)> {
    let fonts = fixtures().join("fonts");
    let out = Command::new(env!("CARGO_BIN_EXE_cssdiff"))
        .args(["layout", "--json", "-v", "800x600", "--font-dir"])
        .arg(&fonts)
        .args(args)
        .arg(fixtures().join("focus").join(page))
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stderr)));
    report["pages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|p| p["findings"].as_array().unwrap().clone())
        .map(|f| {
            let s = |k: &str| f[k].as_str().unwrap_or("").to_string();
            (s("severity"), s("element"), s("subject"), s("condition"))
        })
        .collect()
}

fn finding(severity: &str, element: &str, subject: &str) -> (String, String, String, String) {
    (
        severity.into(),
        element.into(),
        subject.into(),
        String::new(),
    )
}

#[test]
fn a_ring_drawn_by_a_focus_within_ancestor_counts_and_leaves_with_the_focus() {
    assert_eq!(
        findings("within.html", &["--rule", "focus-visible"]),
        vec![finding(
            "error",
            "html > body > p > a",
            "nothing changes on focus"
        )]
    );
}

#[test]
fn a_ring_drawn_on_a_following_sibling_counts() {
    assert_eq!(
        findings("sibling.html", &["--rule", "focus-visible"]),
        vec![finding(
            "error",
            "html > body > p[3] > a",
            "nothing changes on focus"
        )]
    );
}

fn border_finding(element: &str) -> (String, String) {
    let all = findings("border.html", &["--rule", "focus-visible"]);
    let found: Vec<_> = all.iter().filter(|f| f.1 == element).collect();
    assert_eq!(found.len(), 1, "{all:?}");
    (found[0].0.clone(), found[0].2.clone())
}

fn unverified(subject: &str) -> (String, String) {
    ("unverified".into(), subject.into())
}

#[test]
fn a_focus_border_on_the_left_is_a_change() {
    assert_eq!(
        border_finding("html > body > p > a.left"),
        unverified("focus changes border-left-style, border-left-width: check it is visible")
    );
}

#[test]
fn a_focus_border_on_the_right_is_a_change() {
    assert_eq!(
        border_finding("html > body > p[2] > a.right"),
        unverified("focus changes border-right-style, border-right-width: check it is visible")
    );
}

#[test]
fn a_focus_border_on_the_top_is_a_change() {
    assert_eq!(
        border_finding("html > body > p[3] > a.top"),
        unverified("focus changes border-top-style, border-top-width: check it is visible")
    );
}

#[test]
fn a_focus_border_on_the_bottom_is_a_change() {
    assert_eq!(
        border_finding("html > body > p[4] > a.bottom"),
        unverified("focus changes border-bottom-style, border-bottom-width: check it is visible")
    );
}

#[test]
fn a_border_style_shown_on_focus_is_a_change() {
    assert_eq!(
        border_finding("html > body > p[5] > a.style"),
        unverified("focus changes border-left-style: check it is visible")
    );
}

#[test]
fn a_change_no_value_explains_is_unverified_not_nothing() {
    assert_eq!(
        border_finding("html > body > p[6] > a.same"),
        unverified("focus changes the border style struct: check it is visible")
    );
}

fn in_dark(severity: &str, subject: &str) -> (String, String, String, String) {
    (
        severity.into(),
        "html > body > p > a".into(),
        subject.into(),
        "dark".into(),
    )
}

#[test]
fn a_ring_removed_by_a_dark_media_query_is_an_error_in_dark() {
    assert_eq!(
        findings(
            "theme-media.html",
            &["--rule", "focus-visible", "--theme", "dark"]
        ),
        vec![in_dark("error", "nothing changes on focus")]
    );
}

#[test]
fn a_ring_removed_under_a_theme_attribute_is_an_error_in_that_theme() {
    assert_eq!(
        findings(
            "theme-attr.html",
            &["--rule", "focus-visible", "--theme", "dark:data-theme=dark"]
        ),
        vec![in_dark("error", "nothing changes on focus")]
    );
}

#[test]
fn a_ring_missing_in_every_theme_is_reported_once() {
    assert_eq!(
        findings(
            "theme-both.html",
            &["--rule", "focus-visible", "--theme", "dark"]
        ),
        vec![finding(
            "error",
            "html > body > p > a",
            "nothing changes on focus"
        )]
    );
}

#[test]
fn a_focus_background_is_measured_against_the_theme_background() {
    assert_eq!(
        findings(
            "theme-fill.html",
            &["--rule", "focus-visible", "--theme", "dark"]
        ),
        vec![in_dark(
            "unverified",
            "focus changes background-color: check it is visible"
        )]
    );
}

#[test]
fn a_bar_fixed_in_one_theme_can_hide_focus_in_that_theme() {
    assert_eq!(
        findings(
            "theme-bar.html",
            &["--rule", "focus-obscured", "--theme", "dark"]
        ),
        vec![(
            "warning".into(),
            "html > body > header".into(),
            "can hide a focused control at the top edge: set scroll-padding-top".into(),
            "dark".into()
        )]
    );
}

fn widths(page: &str) -> Vec<Value> {
    let out = Command::new(env!("CARGO_BIN_EXE_cssdiff"))
        .args(["layout", "--json", "--rule", "focus-visible", "--font-dir"])
        .arg(fixtures().join("fonts"))
        .args(["-v", "600x600,650x600,800x600,900x600"])
        .arg(fixtures().join("focus").join(page))
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    report["pages"][0]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["widths"].clone())
        .collect()
}

#[test]
fn a_focus_ring_behind_a_media_query_is_judged_at_each_width() {
    assert_eq!(widths("media.html"), [serde_json::json!([[600, 650]])]);
}

#[test]
fn a_focus_ring_sized_by_the_viewport_is_judged_at_each_width() {
    assert_eq!(widths("viewport.html"), [serde_json::json!([[600, 600]])]);
}
