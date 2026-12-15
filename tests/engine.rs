use std::path::{Path, PathBuf};
use std::process::Command;

use cssdiff::Size;
use cssdiff::page::{Page, Source};
use serde_json::Value;

fn fonts() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fonts")
}

fn site(html: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("index.html"), html).unwrap();
    dir
}

fn run(args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_cssdiff"))
        .args(args)
        .arg("--json")
        .output()
        .unwrap();
    serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stderr)))
}

fn contrast(dir: &Path, extra: &[&str]) -> Vec<(String, String, String)> {
    let fonts = fonts();
    let mut args = vec![
        "layout",
        "--rule",
        "contrast",
        "-v",
        "1280x800",
        "--font-dir",
        fonts.to_str().unwrap(),
    ];
    args.extend(extra);
    args.push(dir.to_str().unwrap());
    run(&args)["pages"][0]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            let s = |k: &str| f[k].as_str().unwrap_or("").to_string();
            (s("element"), s("subject"), s("condition"))
        })
        .collect()
}

const FIELD: &str = "<!doctype html><html lang=en><head><title>t</title><style>
body { margin: 0; background: #0f1115; color: #e6e9ef }
.field { position: relative; display: flex; margin: 20px }
.label { display: flex; padding: 19px 13px 0; color: #939caa; font-size: 12px }
RULE { position: absolute; z-index: 1 }
textarea { height: 78px; width: 300px }
</style></head><body><div class=field><label class=label><span>Floating label</span></label>\
<div class=textarea-wrap><textarea></textarea></div></div></body></html>";

/// Chrome floats the label over the textarea: its contrast is read over the
/// control, not over the page.
#[test]
fn has_rule_positions_a_box() {
    let floating = site(&FIELD.replace("RULE", ".field:has(> .label + .textarea-wrap) > .label"));
    let plain = site(&FIELD.replace("RULE", ".field > .label"));

    let source = Source::Dir {
        root: floating.path().to_path_buf(),
        base: String::new(),
    };
    let mut page = Page::load(&source, Path::new("index.html"), None).unwrap();
    page.resolve_at(Size {
        width: 1280,
        height: 800,
    });
    let label = page
        .doc
        .query_selector(".label")
        .unwrap()
        .and_then(|id| page.doc.get_client_bounding_rect(id))
        .unwrap();
    let wrap = page
        .doc
        .query_selector(".textarea-wrap")
        .unwrap()
        .and_then(|id| page.doc.get_client_bounding_rect(id))
        .unwrap();
    assert_eq!(
        (label.x, wrap.x),
        (20.0, 20.0),
        "the label overlaps the wrap"
    );

    let verdict = contrast(floating.path(), &[]);
    assert_eq!(verdict, contrast(plain.path(), &[]));
    assert_eq!(
        verdict,
        [(
            "html > body > div.field > label.label > span".into(),
            "#939caa text over an image or other content, needs 4.5:1".into(),
            String::new()
        )]
    );
}

#[test]
fn has_rules_change_colour_at_rest_and_under_a_state() {
    let dir = site(
        "<!doctype html><html lang=en><head><title>t</title><style>
         body { background: #fff; color: #111 }
         .card:has(.badge) p { color: #bbb }
         .f:has(input:focus) .hint { color: #bbb }
         .g:has(a:hover) .tip { color: #bbb }
         </style></head><body>
         <div class=card><span class=badge>New</span><p>Card text</p></div>
         <div class=f><input aria-label=n><p class=hint>Hint text</p></div>
         <div class=g><a href=#a>Link</a><p class=tip>Tip text</p></div></body></html>",
    );
    let low = "1.92:1, needs 4.5:1 (#bbbbbb on #ffffff)".to_string();
    assert_eq!(
        contrast(dir.path(), &["--state", "hover,focus"]),
        [
            (
                "html > body > div.card > p".into(),
                low.clone(),
                String::new()
            ),
            (
                "html > body > div.f[2] > p.hint".into(),
                low.clone(),
                ":focus".into()
            ),
            (
                "html > body > div.g[3] > p.tip".into(),
                low,
                ":hover".into()
            ),
        ]
    );
}

#[test]
fn animation_timeline_changes_are_reported() {
    let page = |timeline: &str| {
        site(&format!(
            "<!doctype html><style>p {{ animation-timeline: {timeline} }}</style><p>x</p>"
        ))
    };
    let (before, after) = (page("scroll()"), page("view()"));
    let report = run(&[
        "-v",
        "800x600",
        before.path().to_str().unwrap(),
        after.path().to_str().unwrap(),
    ]);
    let changed: Vec<&str> = report["pages"][0]["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["property"].as_str().unwrap())
        .collect();
    assert_eq!(changed, ["animation-timeline"]);
}

/// Chrome sizes each link to its text: the text fits exactly.
#[test]
fn shrink_to_fit_text_does_not_overflow() {
    let dir = site(
        "<!doctype html><html lang=en><head><title>t</title><style>
         @font-face { font-family: Site; src: url(DejaVuSans-Latin.ttf) }
         body { margin: 0; font: 16px/1.5 Site }
         header { display: flex; gap: 16px; padding: 12px 24px }
         a { padding: 8px }
         </style></head><body><header><a href=/0>Member</a><a href=/1>Balance</a>\
         <a href=/2>Balance</a><a href=/3>Report</a><a href=/4>Detail</a></header></body></html>",
    );
    std::fs::copy(
        fonts().join("DejaVuSans-Latin.ttf"),
        dir.path().join("DejaVuSans-Latin.ttf"),
    )
    .unwrap();
    let findings = run(&[
        "layout",
        "--rule",
        "overflow",
        "-w",
        "480..1440:8",
        dir.path().to_str().unwrap(),
    ])["pages"][0]["findings"]
        .clone();
    assert_eq!(findings, serde_json::json!([]));
}

const RATIO: &str = r#"<!doctype html><html><head><style>
body { margin: 0 }
.g { display: grid; grid-template-columns: 1fr 1fr; gap: 10px }
.col { display: flex; flex-direction: column }
#square { display: flex; aspect-ratio: 1 }
#padded { display: grid; aspect-ratio: 2; padding: 10px }
#tall, #clipped { display: flex; flex-direction: column; aspect-ratio: 4 }
#clipped { overflow: hidden }
.content { flex: none; height: 300px }
</style></head><body>
<div class="g"><div class="col"><a href="/a"><div id="square">x</div></a></div><div><div id="padded">x</div></div></div>
<div id="tall"><div class="content"></div></div>
<div id="clipped"><div class="content"></div></div>
</body></html>"#;

/// Chrome's boxes: the ratio sets the height of a flex or grid box stretched
/// in block flow, at least its content's unless its overflow is clipped.
#[test]
fn aspect_ratio_sizes_flex_and_grid_boxes_in_block_flow() {
    let dir = site(RATIO);
    let source = Source::Dir {
        root: dir.path().to_path_buf(),
        base: String::new(),
    };
    let mut page = Page::load(&source, Path::new("index.html"), None).unwrap();
    let boxes = |page: &Page| -> Vec<(f64, f64)> {
        ["#square", "#padded", "#tall", "#clipped"]
            .iter()
            .map(|s| {
                let r = page
                    .doc
                    .query_selector(s)
                    .unwrap()
                    .and_then(|id| page.doc.get_client_bounding_rect(id))
                    .unwrap();
                (r.width, r.height)
            })
            .collect()
    };
    let narrow = vec![
        (190.0, 190.0),
        (190.0, 105.0),
        (390.0, 300.0),
        (390.0, 97.5),
    ];
    let wide = vec![
        (395.0, 395.0),
        (395.0, 207.5),
        (800.0, 300.0),
        (800.0, 200.0),
    ];
    for (width, chrome) in [(390, &narrow), (800, &wide), (390, &narrow)] {
        page.resolve_at(Size {
            width,
            height: 1200,
        });
        assert_eq!(&boxes(&page), chrome, "at {width}px");
        page.restyle();
        assert_eq!(&boxes(&page), chrome, "restyled at {width}px");
    }
}
