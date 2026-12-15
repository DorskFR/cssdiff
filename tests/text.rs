use std::path::{Path, PathBuf};
use std::process::Command;

use cssdiff::Size;
use cssdiff::lines::{Block, blocks};
use cssdiff::page::{Page, Source};
use serde_json::Value;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn site(fixture: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::copy(
        fixtures().join("text").join(fixture),
        dir.path().join("index.html"),
    )
    .unwrap();
    std::fs::create_dir(dir.path().join("fonts")).unwrap();
    std::fs::copy(
        fixtures().join("fonts/DejaVuSans-Latin.woff2"),
        dir.path().join("fonts/DejaVuSans-Latin.woff2"),
    )
    .unwrap();
    dir
}

fn page_at(site: &Path, width: u32) -> Page {
    let source = Source::Dir {
        root: site.to_path_buf(),
        base: String::new(),
    };
    let mut page = Page::load(&source, Path::new("index.html"), None).unwrap();
    page.resolve_at(Size { width, height: 900 });
    page
}

fn block<'a>(blocks: &'a [Block], label: &str) -> &'a Block {
    blocks
        .iter()
        .find(|b| b.label == label)
        .unwrap_or_else(|| panic!("no block {label}"))
}

fn lines(block: &Block) -> Vec<String> {
    block
        .lines
        .iter()
        .map(|l| l.text.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|t| !t.is_empty())
        .collect()
}

fn layout(site: &Path, args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_cssdiff"))
        .args(["layout", "--json"])
        .args(args)
        .arg(site)
        .output()
        .unwrap();
    serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stderr)))
}

fn report(run: &Value, key: &str, fields: &[&str]) -> Vec<Vec<String>> {
    run["pages"][0][key]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            fields
                .iter()
                .map(|k| f[*k].as_str().unwrap().to_string())
                .collect()
        })
        .collect()
}

#[test]
fn control_wrap_follows_a_button_label_into_its_block_children() {
    let site = site("control-wrap.html");
    let run = layout(site.path(), &["-v", "375x812", "--rule", "control-wrap"]);
    let label = "Commencer gratuitement";
    assert_eq!(
        report(&run, "findings", &["element", "subject"]),
        [
            "html > body > section > button#a",
            "html > body > section > button#b[2]",
            "html > body > section > button#c[3] > div",
            "html > body > section > button#d[4] > div",
            "html > body > section > a#e.btn > div",
        ]
        .map(|e| vec![e.to_string(), label.to_string()])
    );
}

/// Chrome: `#end` at 370px, and the same text without the icon.
#[test]
fn nowrap_run_holding_an_icon_moves_to_the_next_line_whole() {
    let site = site("nowrap-icon.html");
    let page = page_at(site.path(), 370);
    let blocks = blocks(&page);
    assert_eq!(
        lines(block(&blocks, "html > body > p#end[3]")),
        [
            "Read the rules carefully before using this",
            "setting. Learn more\u{2060} Fees apply to every",
            "trade you make on the exchange.",
            "Learn more\u{2060} Your data is exported each",
            "night. Learn more\u{2060} Keys expire after ninety",
            "days. Learn more\u{2060}",
        ]
    );
    assert_eq!(
        lines(block(&blocks, "html > body > p#end2[4]")),
        [
            "Read the rules carefully before using this",
            "setting. Learn more Fees apply to every trade",
            "you make on the exchange. Learn more Your",
            "data is exported each night. Learn more Keys",
            "expire after ninety days. Learn more",
        ]
    );
}

/// Chrome at 280px: the icon opening the run starts the line holding
/// "changelog Your data", at x = 0.
#[test]
fn icon_opening_a_nowrap_run_stays_with_the_run() {
    let site = site("nowrap-icon.html");
    let page = page_at(site.path(), 280);
    let blocks = blocks(&page);
    let start = block(&blocks, "html > body > p#start[5]");
    assert_eq!(
        lines(start),
        [
            "Read the rules carefully before",
            "using this setting. changelog",
            "Fees apply to every trade you",
            "make on the exchange.",
            "changelog Your data is exported",
            "each night. changelog Keys",
            "expire after ninety days.",
            "changelog",
        ]
    );
    let left = start.lines[0].ink.x;
    let line = &start.lines[4];
    assert!(
        line.ink.x - left >= 12.0 - 0.01,
        "the 12px icon should open the line: text starts {}px in",
        line.ink.x - left
    );
}

#[test]
fn nowrap_runs_holding_an_icon_are_measured() {
    let site = site("nowrap-icon.html");
    let run = layout(site.path(), &["-w", "280..420:2"]);
    assert_eq!(
        report(&run, "skipped", &["element", "reason"]),
        Vec::<Vec<String>>::new()
    );
}

/// Chrome's border boxes at 600px.
#[test]
fn inputs_are_as_wide_as_in_chrome() {
    let site = site("inline-inputs.html");
    let page = page_at(site.path(), 600);
    let widths = |selector: &str| -> Vec<f32> {
        page.doc
            .query_selector_all(selector)
            .unwrap()
            .iter()
            .map(|&id| page.doc.get_client_bounding_rect(id).unwrap().width as f32)
            .collect()
    };
    for (selector, chrome) in [
        ("#pre input", &[70.78, 71.7][..]),
        ("#probe-content input", &[48.0]),
        ("#probe-fixed input", &[18.0]),
        ("#content input", &[48.0, 155.95, 94.53]),
        ("#fixed input", &[208.0, 94.0]),
        ("#border-box input", &[208.0, 78.0]),
        ("#author input", &[104.0, 104.0]),
    ] {
        let ours = widths(selector);
        assert_eq!(ours.len(), chrome.len(), "{selector}");
        for (ours, chrome) in ours.iter().zip(chrome) {
            assert!(
                (ours - chrome).abs() < 0.05,
                "{selector}: {ours} in cssdiff, {chrome} in Chrome"
            );
        }
    }
}

/// Chrome's border boxes at 400x900, its Arial being the fixture's font. Inputs
/// compare by size: Blitz sits an inline-block's bottom on the baseline.
#[test]
fn form_controls_and_popovers_get_chrome_user_agent_boxes() {
    let site = site("ua-boxes.html");
    let page = page_at(site.path(), 400);
    let boxes = |selector: &str| -> Vec<[f32; 4]> {
        page.doc
            .query_selector_all(selector)
            .unwrap()
            .iter()
            .map(|&id| {
                let r = page.doc.get_client_bounding_rect(id).unwrap();
                [r.x, r.y, r.width, r.height].map(|v| v as f32)
            })
            .collect()
    };
    let field = |w, h| [f32::NAN, f32::NAN, w, h];
    for (selector, chrome) in [
        (
            "#default input",
            &[field(179.0, 21.0), field(179.0, 21.0), field(109.0, 21.0)][..],
        ),
        (
            "#inherit input",
            &[field(208.0, 28.39), field(208.0, 28.39)],
        ),
        ("#author input", &[field(193.0, 29.0)]),
        ("#shown", &[[139.69, 431.8, 120.63, 36.39]]),
        ("#sized", &[[97.0, 435.8, 206.0, 28.39]]),
    ] {
        let ours = boxes(selector);
        assert_eq!(ours.len(), chrome.len(), "{selector}");
        for (ours, chrome) in ours.iter().zip(chrome) {
            assert!(
                ours.iter()
                    .zip(chrome)
                    .all(|(a, b)| b.is_nan() || (a - b).abs() < 0.05),
                "{selector}: {ours:?} in cssdiff, {chrome:?} in Chrome"
            );
        }
    }
}

#[test]
fn text_around_inputs_breaks_as_in_chrome() {
    let site = site("inline-inputs.html");
    for (width, label, chrome) in [
        (
            312,
            "html > body > p#content.content[3]",
            &[
                "Send BTC to",
                "before the end of the day, then",
                "confirm with and wait.",
            ][..],
        ),
        (
            244,
            "html > body > p#content.content[3]",
            &[
                "Send BTC to",
                "before the",
                "end of the day, then confirm",
                "with and wait.",
            ],
        ),
        (
            300,
            "html > body > p#fixed.fixed[4]",
            &[
                "Send the amount in",
                "to the",
                "address, then confirm the code in",
                "before the deadline.",
            ],
        ),
        (
            400,
            "html > body > p#border-box.fixed.bb[5]",
            &[
                "Enter and the short",
                "code to unlock the export of every",
                "trade you made.",
            ],
        ),
        (
            480,
            "html > body > pre#pre.content",
            &["Compute the tax for , then list trades for ."],
        ),
    ] {
        let page = page_at(site.path(), width);
        assert_eq!(
            lines(block(&blocks(&page), label)),
            chrome,
            "{label} at {width}px"
        );
    }
}

#[test]
fn text_around_inputs_is_measured() {
    let site = site("inline-inputs.html");
    let run = layout(site.path(), &["-w", "200..600:40"]);
    assert_eq!(
        report(&run, "skipped", &["element"]),
        Vec::<Vec<String>>::new()
    );
}

#[test]
fn unemulated_field_sizing_names_the_element() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("index.html"),
        "<!doctype html><style>textarea, input { field-sizing: content }</style>\
         <p id=t>Write <textarea>a note</textarea> here</p>\
         <p id=n>Pick <input type=number value=3> items</p>\
         <p id=x>Name <input value=Ada> here</p>",
    )
    .unwrap();
    let fonts = fixtures().join("fonts");
    let run = layout(
        dir.path(),
        &["-v", "400x800", "--font-dir", fonts.to_str().unwrap()],
    );
    assert_eq!(
        report(&run, "skipped", &["element", "reason"]),
        [
            ["html > body > p#t", "field-sizing: content on a <textarea>"].map(String::from),
            [
                "html > body > p#n[2]",
                "field-sizing: content on a non-text <input>"
            ]
            .map(String::from),
        ]
    );
}

/// `(severity, rule, element id)` of each finding.
fn ids(run: &Value) -> Vec<(String, String, String)> {
    run["pages"][0]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            let element = f["element"].as_str().unwrap();
            let id = element
                .rsplit(" > ")
                .next()
                .and_then(|e| e.split('#').nth(1))
                .and_then(|e| e.split(['.', '[']).next())
                .unwrap_or(element);
            (
                f["severity"].as_str().unwrap().to_string(),
                f["rule"].as_str().unwrap().to_string(),
                id.to_string(),
            )
        })
        .collect()
}

// Overflow and mid-word on balance and pretty blocks agree with Chrome
// (bench/chrome-wrap.mjs, 300..1000:10).
#[test]
fn balance_and_pretty_blocks_are_checked_where_breaks_do_not_matter() {
    let dir = site("wrap.html");
    let run = layout(dir.path(), &["-v", "500x900"]);
    let found = |severity: &str, rule: &str, id: &str| (severity.into(), rule.into(), id.into());
    assert_eq!(
        ids(&run),
        vec![
            found("error", "overflow", "g-over"),
            found("error", "overflow", "p-over"),
            found("error", "overflow", "b-over"),
            found("error", "mid-word", "p-mid"),
            found("error", "mid-word", "b-mid"),
            found("warning", "orphan", "g-orphan"),
            found("uncertain", "overflow", "b-url"),
            found("warning", "orphan", "g-url"),
            found("uncertain", "overflow", "g-url2"),
            found("warning", "orphan", "g-url2"),
            found("uncertain", "overflow", "h-over"),
            found("error", "clipped", "b-cut"),
            found("warning", "orphan", "reset"),
        ]
    );
    assert_eq!(run["pages"][0]["skipped"], serde_json::json!([]));
    let partial = report(&run, "partial", &["element", "reason"]);
    let reason = |id: &str| {
        partial
            .iter()
            .find(|p| p[0].contains(&format!("#{id}")))
            .map(|p| p[1].clone())
    };
    assert_eq!(reason("p-orphan").as_deref(), Some("text-wrap: pretty"));
    assert_eq!(reason("b-title").as_deref(), Some("text-wrap: balance"));
    assert_eq!(reason("h-over").as_deref(), Some("hyphens: auto"));
    assert_eq!(reason("clamp").as_deref(), Some("line-clamp"));
    assert_eq!(reason("reset"), None);
    assert_eq!(reason("g-over"), None);
    let unchecked = |id: &str| {
        run["pages"][0]["partial"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["element"].as_str().unwrap().contains(&format!("#{id}")))
            .map(|p| p["unchecked"].clone())
            .unwrap()
    };
    assert_eq!(
        unchecked("p-orphan"),
        serde_json::json!(["orphan", "link-split", "line-length"])
    );
    assert_eq!(unchecked("clamp"), serde_json::json!(["orphan"]));
}

#[test]
fn lines_past_a_line_clamp_are_not_drawn() {
    let dir = site("wrap.html");
    let page = page_at(dir.path(), 500);
    let blocks = blocks(&page);
    let clamp = blocks.iter().find(|b| b.label.contains("#clamp")).unwrap();
    assert!(lines(clamp).len() > 2);
    let run = layout(dir.path(), &["-v", "500x900", "--rule", "clipped,orphan"]);
    assert!(
        !ids(&run).iter().any(|(_, _, id)| id == "clamp"),
        "{:?}",
        ids(&run)
    );
}

#[test]
fn text_of_a_display_contents_span_is_its_own_piece_of_the_line() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("index.html"),
        r#"<!doctype html><html><head><meta charset="utf-8"><style>
@font-face { font-family: "Site"; src: url("fonts/DejaVuSans-Latin.woff2"); }
body { margin: 0; font: 16px/1.5 "Site"; }
span { display: contents; color: #999; }
</style></head><body><p id="t">Ink and <span>pale words</span> in one line</p></body></html>"#,
    )
    .unwrap();
    std::fs::create_dir(dir.path().join("fonts")).unwrap();
    std::fs::copy(
        fixtures().join("fonts/DejaVuSans-Latin.woff2"),
        dir.path().join("fonts/DejaVuSans-Latin.woff2"),
    )
    .unwrap();
    let page = page_at(dir.path(), 800);
    let blocks = blocks(&page);
    let line = &block(&blocks, "html > body > p#t").lines[0];
    let names = page.names();
    let owners: Vec<&str> = line
        .pieces
        .iter()
        .map(|(node, _)| names[node].1.as_str())
        .collect();
    assert_eq!(
        owners,
        vec![
            "html > body > p#t",
            "html > body > p#t > span",
            "html > body > p#t"
        ]
    );
    let edges: Vec<(f32, f32)> = line
        .pieces
        .iter()
        .map(|(_, r)| (r.x, r.x + r.width))
        .collect();
    assert_eq!(edges[0].0, line.ink.x);
    assert!((edges[0].1 - edges[1].0).abs() < 5.0, "{edges:?}");
    assert!((edges[1].1 - edges[2].0).abs() < 5.0, "{edges:?}");
    assert_eq!(edges[2].1, line.ink.right());
}

// Agrees with Chrome (bench/chrome-wrap.mjs, 300..1000:10).
#[test]
fn breaks_inside_hashes_paths_and_at_wbr_are_not_mid_word() {
    let dir = site("deliberate.html");
    let run = layout(
        dir.path(),
        &["-v", "500x900", "--rule", "overflow,mid-word"],
    );
    assert_eq!(
        ids(&run),
        vec![("error".into(), "mid-word".into(), "word".into())]
    );
}

#[test]
fn wbr_is_a_break_opportunity() {
    let dir = site("deliberate.html");
    let page = page_at(dir.path(), 500);
    let blocks = blocks(&page);
    let digits = lines(block(&blocks, "html > body > p#digits[3]"));
    assert!(digits.len() > 1, "{digits:?}");
    assert!(
        digits[..digits.len() - 1]
            .iter()
            .all(|l| l.trim_end_matches('\u{200b}').ends_with(',')),
        "{digits:?}"
    );
}

#[test]
fn text_scrolled_past_a_clipping_ancestor_is_not_clipped() {
    let dir = site("rail-clip.html");
    let run = layout(dir.path(), &["-v", "400x900", "--rule", "clipped"]);
    let found = |id: &str| ("error".into(), "clipped".into(), id.into());
    assert_eq!(ids(&run), vec![found("s1"), found("f3")]);
}
