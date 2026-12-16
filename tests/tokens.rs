use std::path::Path;
use std::process::Command;

use serde_json::Value;

struct Run {
    code: i32,
    report: Value,
    stderr: String,
}

fn tokens(site: &Path, args: &[&str]) -> Run {
    let out = Command::new(env!("CARGO_BIN_EXE_cssdiff"))
        .arg("tokens")
        .arg("--json")
        .args(args)
        .arg(site)
        .output()
        .unwrap();
    Run {
        code: out.status.code().unwrap(),
        report: serde_json::from_slice(&out.stdout).unwrap_or(Value::Null),
        stderr: String::from_utf8(out.stderr).unwrap(),
    }
}

fn site(css: &str, body: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("index.html"),
        format!("<!doctype html><html><head><style>body{{margin:0}} {css}</style></head><body>{body}</body></html>"),
    )
    .unwrap();
    dir
}

/// `{value: elements}` of one category.
fn census(run: &Run, category: &str) -> Vec<(String, u64)> {
    run.report["categories"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["category"] == category)
        .map(|c| {
            c["values"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| {
                    (
                        v["value"].as_str().unwrap().to_string(),
                        v["elements"].as_u64().unwrap(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

/// `(kind, category, value, near)`
fn findings(run: &Run) -> Vec<(String, String, String, Option<String>)> {
    run.report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            let s = |k: &str| f[k].as_str().unwrap().to_string();
            (
                s("kind"),
                s("category"),
                s("value"),
                f["near"].as_str().map(str::to_string),
            )
        })
        .collect()
}

#[test]
fn census_counts_only_values_that_render() {
    let dir = site(
        ".a{padding:16px;color:#111;background:#fff;border:1px solid transparent}
         .b{padding:16px 8px;color:#111;border-radius:4px;box-shadow:0 1px 2px #000}
         .hidden{display:none;padding:99px;color:#f00}",
        "<div class=a>One</div><div class=b>Two</div><div class=b><span></span></div><div class=hidden>No</div>",
    );
    let run = tokens(dir.path(), &["-v", "800x600"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        census(&run, "spacing"),
        vec![("16px".into(), 3), ("8px".into(), 2)]
    );
    assert_eq!(census(&run, "color"), vec![("rgb(17, 17, 17)".into(), 2)]);
    assert_eq!(
        census(&run, "background"),
        vec![("rgb(255, 255, 255)".into(), 1)]
    );
    assert_eq!(census(&run, "border-color"), vec![]);
    assert_eq!(census(&run, "radius"), vec![("4px".into(), 2)]);
    assert_eq!(
        census(&run, "shadow"),
        vec![("rgb(0, 0, 0) 0px 1px 2px 0px".into(), 2)]
    );
}

#[test]
fn near_duplicates_point_at_the_common_value() {
    let dir = site(
        "p{margin:0;padding:16px;color:#333} .odd{padding:15px;color:#343434} .far{padding:8px;color:#336}",
        "<p>a</p><p>b</p><p>c</p><p class=odd>d</p><p class=far>e</p>",
    );
    let run = tokens(dir.path(), &["-v", "800x600"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        findings(&run),
        vec![
            (
                "near-duplicate".into(),
                "spacing".into(),
                "15px".into(),
                Some("16px".into())
            ),
            (
                "near-duplicate".into(),
                "color".into(),
                "rgb(52, 52, 52)".into(),
                Some("rgb(51, 51, 51)".into())
            ),
        ]
    );
}

#[test]
fn values_off_a_scale_file_fail() {
    let dir = site(
        "html{font-size:10px} p{margin:0;padding:8px 12px;color:#111} .x{padding:9px}",
        "<p>a</p><p class=x>b</p>",
    );
    std::fs::write(
        dir.path().join("scale.json"),
        r##"{"spacing": ["0.8rem", "calc(10px + 2px)"], "color": ["#111"], "font-weight": [400]}"##,
    )
    .unwrap();
    let scale = dir.path().join("scale.json");
    let run = tokens(
        dir.path(),
        &["-v", "800x600", "--scale", scale.to_str().unwrap()],
    );
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert_eq!(
        findings(&run),
        vec![("off-scale".into(), "spacing".into(), "9px".into(), None)]
    );
}

#[test]
fn invalid_scale_value_is_an_error() {
    let dir = site("", "<p>a</p>");
    std::fs::write(
        dir.path().join("scale.json"),
        r#"{"color": ["not-a-colour"]}"#,
    )
    .unwrap();
    let scale = dir.path().join("scale.json");
    let run = tokens(dir.path(), &["--scale", scale.to_str().unwrap()]);
    assert_eq!(run.code, 2);
    assert!(
        run.stderr
            .contains("\"not-a-colour\" is not a valid color value"),
        "{}",
        run.stderr
    );
}

#[test]
fn site_scale_uses_root_custom_properties() {
    let dir = site(
        ":root{--space:8px;--space-l:calc(var(--space) * 2);--ink:#222}
         p{margin:0;padding:var(--space) var(--space-l);color:var(--ink)} .x{padding:10px;color:#f00}",
        "<p>a</p><p class=x>b</p>",
    );
    let run = tokens(dir.path(), &["-v", "800x600", "--scale", "site"]);
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert_eq!(
        findings(&run),
        vec![
            ("off-scale".into(), "spacing".into(), "10px".into(), None),
            (
                "off-scale".into(),
                "color".into(),
                "rgb(255, 0, 0)".into(),
                None
            ),
        ]
    );
}

#[test]
fn baseline_fails_only_on_new_values() {
    let dir = site("p{margin:0;padding:9px}", "<p>a</p>");
    std::fs::write(dir.path().join("scale.json"), r#"{"spacing": ["8px"]}"#).unwrap();
    let scale = dir.path().join("scale.json");
    let baseline = dir.path().join("baseline.json");
    let (scale, baseline) = (scale.to_str().unwrap(), baseline.to_str().unwrap());
    let write = tokens(
        dir.path(),
        &["--scale", scale, "--write-baseline", baseline],
    );
    assert_eq!(write.code, 0, "{}", write.stderr);
    let known = tokens(dir.path(), &["--scale", scale, "--baseline", baseline]);
    assert_eq!(known.code, 0, "{}", known.stderr);
    std::fs::write(
        dir.path().join("index.html"),
        "<!doctype html><html><head><style>body{margin:0} p{margin:0;padding:10px}</style></head><body><p>a</p></body></html>",
    )
    .unwrap();
    let new = tokens(dir.path(), &["--scale", scale, "--baseline", baseline]);
    assert_eq!(new.code, 1, "{}", new.stderr);
    assert_eq!(
        findings(&new),
        vec![("off-scale".into(), "spacing".into(), "10px".into(), None)]
    );
    assert_eq!(new.report["fixed"][0]["value"], "9px");
}

#[test]
fn a_colour_in_another_colour_space_matches_its_root_token() {
    let dir = site(
        ":root{--paper:#ffffff;--ink:#111111;--text:16px}
         p{margin:0;background:var(--ink)} .a{color:color(srgb-linear 1 1 1)}
         .b{color:color(from var(--paper) srgb-linear r g b)} .c{color:oklab(1 0 0)}
         .d{color:color(srgb-linear 0.5 0.5 0.5)}",
        "<p class=a>a</p><p class=b>b</p><p class=c>c</p><p class=d>d</p>",
    );
    let run = tokens(dir.path(), &["-v", "800x600", "--scale", "site"]);
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert_eq!(
        findings(&run),
        vec![(
            "off-scale".into(),
            "color".into(),
            "color(srgb-linear 0.5 0.5 0.5)".into(),
            None
        )]
    );
}

#[test]
fn a_current_color_token_matches_at_the_element_using_it() {
    let dir = site(
        ":root{--glow:0 0 6px currentColor}
         i{display:block;height:4px;box-shadow:var(--glow)} .red{color:red} .blue{color:blue}
         .off{color:red;box-shadow:0 0 6px blue} .wide{color:red;box-shadow:0 0 20px currentColor}",
        "<i class=red></i><i class=blue></i><i class=off></i><i class=wide></i>",
    );
    let run = tokens(
        dir.path(),
        &["-v", "800x600", "--scale", "site", "-c", "shadow"],
    );
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert_eq!(
        findings(&run),
        vec![
            (
                "off-scale".into(),
                "shadow".into(),
                "rgb(0, 0, 255) 0px 0px 6px 0px".into(),
                None
            ),
            (
                "off-scale".into(),
                "shadow".into(),
                "rgb(255, 0, 0) 0px 0px 20px 0px".into(),
                None
            ),
        ]
    );
}

fn cssdiff(args: &[&str]) -> (i32, Vec<u8>, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_cssdiff"))
        .args(args)
        .output()
        .unwrap();
    (
        out.status.code().unwrap(),
        out.stdout,
        String::from_utf8(out.stderr).unwrap(),
    )
}

fn two_pages() -> tempfile::TempDir {
    let dir = site(
        ":root{--glow:0 0 6px currentColor;--gap:8px;--ink:rgb(255, 0, 0)}
         p{margin:0;padding:var(--gap);color:var(--ink);border:1px solid red;box-shadow:var(--glow)}
         .x{padding:9px} @media (min-width:700px){p{color:blue;padding:12px}}
         @media (pointer:coarse){p{padding:20px}}",
        "<p>a</p><p class=x>b</p><div style='padding:3px'>c</div>",
    );
    std::fs::write(
        dir.path().join("b.html"),
        "<!doctype html><html><body style='margin:0'><p style='color:#333;padding:7px'>b</p></body></html>",
    )
    .unwrap();
    dir
}

#[test]
fn a_layout_run_writes_the_census_tokens_would_take() {
    let dir = two_pages();
    let out = tempfile::tempdir().unwrap();
    let file = out.path().join("census.json");
    let (site, file) = (dir.path().to_str().unwrap(), file.to_str().unwrap());
    for device in ["desktop", "mobile"] {
        let viewports = "600x800,900x800";
        let direct = cssdiff(&[
            "tokens", "--json", "--scale", "site", "--device", device, "-v", viewports, site,
        ]);
        assert_eq!(direct.0, 1, "{}", direct.2);
        let layout = |extra: &[&str]| {
            let mut args = vec!["layout", "--json", "--device", device, "-v", viewports];
            args.extend_from_slice(extra);
            args.push(site);
            cssdiff(&args)
        };
        let plain = layout(&[]);
        let with = layout(&["--tokens-out", file]);
        assert_eq!(with.0, plain.0, "{}", with.2);
        assert_eq!(with.1, plain.1, "--tokens-out changes the layout report");
        let from = cssdiff(&["tokens", "--json", "--scale", "site", "--census", file]);
        assert_eq!(from.0, 1, "{}", from.2);
        assert_eq!(
            String::from_utf8(from.1).unwrap(),
            String::from_utf8(direct.1).unwrap(),
            "{device}"
        );
        let text = cssdiff(&["tokens", "--top", "0", "--census", file]);
        let direct_text = cssdiff(&[
            "tokens", "--top", "0", "--device", device, "-v", viewports, site,
        ]);
        assert_eq!(text.1, direct_text.1);
    }
}

#[test]
fn a_census_counts_each_page_once() {
    let dir = two_pages();
    let out = tempfile::tempdir().unwrap();
    let file = out.path().join("census.json");
    let (site, file) = (dir.path().to_str().unwrap(), file.to_str().unwrap());
    let layout = cssdiff(&["layout", "-v", "600x800", "--tokens-out", file, site]);
    assert_ne!(layout.0, 2, "{}", layout.2);
    let twice = cssdiff(&["tokens", "--census", &format!("{file},{file}")]);
    assert_eq!(twice.0, 2);
    assert!(
        twice.2.contains("page b.html is in more than one census"),
        "{}",
        twice.2
    );
    let with_site = cssdiff(&["tokens", "--census", file, site]);
    assert_eq!(with_site.0, 2, "--census takes no site: {}", with_site.2);
}
