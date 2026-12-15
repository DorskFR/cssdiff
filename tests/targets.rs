use std::path::Path;
use std::process::Command;

use serde_json::Value;

/// `(severity, element, subject, margin)` of every tap-target finding.
fn tap(fixture: &str, args: &[&str]) -> Vec<(String, String, String, f64)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("fonts")).unwrap();
    std::fs::copy(
        root.join("fonts/DejaVuSans-Latin.ttf"),
        dir.path().join("fonts/DejaVuSans-Latin.ttf"),
    )
    .unwrap();
    std::fs::copy(
        root.join("targets").join(fixture),
        dir.path().join("index.html"),
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_cssdiff"))
        .args(["layout", "--json", "--rule", "tap-target", "-v", "390x844"])
        .args(args)
        .arg(dir.path().join("index.html"))
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    report["pages"][0]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            let s = |k: &str| f[k].as_str().unwrap().to_string();
            (
                s("severity"),
                s("element"),
                s("subject"),
                f["margin"].as_f64().unwrap(),
            )
        })
        .collect()
}

fn found(
    severity: &str,
    element: &str,
    subject: &str,
    margin: f64,
) -> (String, String, String, f64) {
    (severity.into(), element.into(), subject.into(), margin)
}

#[test]
fn a_coarse_pointer_slab_makes_a_small_button_big_enough() {
    assert_eq!(tap("slab.html", &["--device", "mobile"]), []);
}

#[test]
fn coarse_only_slabs_do_not_apply_to_a_mouse() {
    let mouse = tap("slab.html", &["--tap-size", "44"]);
    assert_eq!(mouse.len(), 4, "{mouse:?}");
    assert!(
        mouse.iter().all(|f| f.2 == "smaller than 44px"),
        "{mouse:?}"
    );
}

#[test]
fn a_slab_without_pointer_events_does_not_count() {
    assert_eq!(
        tap("slab-inert.html", &["--device", "mobile"]),
        [
            found(
                "warning",
                "html > body > div.row > button.icon.slab",
                "smaller than 44px",
                -20.0
            ),
            found(
                "error",
                "html > body > div.row[2] > button.tiny.slab",
                "smaller than 44px",
                -26.0
            ),
        ]
    );
}

#[test]
fn overlapping_hit_areas_are_errors() {
    assert_eq!(
        tap("slab-overlap.html", &["--device", "mobile"]),
        [
            found(
                "error",
                "html > body > div.row > button.wide[2]",
                "hit area overlaps html > body > div.row > button.icon.slab",
                -6.0
            ),
            found(
                "error",
                "html > body > div.row[2] > button.wide[2]",
                "hit area overlaps html > body > div.row[2] > button.tiny.slab",
                -9.0
            ),
        ]
    );
}

#[test]
fn only_the_part_of_a_slab_left_by_overflow_hidden_counts() {
    assert_eq!(
        tap("slab-clipped.html", &["--device", "mobile"]),
        [found(
            "warning",
            "html > body > div.strip > div.row > button.icon.slab",
            "smaller than 44px",
            -20.0
        )]
    );
}

#[test]
fn links_opening_a_sentence_are_inside_it() {
    assert_eq!(
        tap("sentence-links.html", &["--device", "mobile"]),
        [
            found(
                "error",
                "html > body > div#chips > a.chip",
                "smaller than 44px",
                -24.4
            ),
            found(
                "error",
                "html > body > div#chips > a.chip[2]",
                "smaller than 44px",
                -24.4
            ),
        ]
    );
}

#[test]
fn a_card_link_around_a_square_artwork_is_big_enough() {
    let titles = |margin| {
        vec![
            found(
                "error",
                "html > body > div.grid > div.card > a",
                "smaller than 44px",
                margin,
            ),
            found(
                "error",
                "html > body > div.grid > div.card[2] > a",
                "smaller than 44px",
                margin,
            ),
        ]
    };
    assert_eq!(
        tap("ratio-cards.html", &["--device", "mobile"]),
        titles(-24.0)
    );
}

#[test]
fn inert_content_takes_no_taps_and_overlaps_nothing() {
    let live = |n: &str| {
        found(
            "error",
            &format!("html > body > nav > a{n}"),
            "smaller than 24px",
            -4.0,
        )
    };
    assert_eq!(
        tap("inert.html", &["--rule", "overlap"]),
        [live(""), live("[2]")]
    );
}
