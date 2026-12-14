use std::path::Path;
use std::process::Command;

use serde_json::{Value, json};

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

struct Site {
    dir: tempfile::TempDir,
}

impl Site {
    fn new() -> Site {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("site/fonts")).unwrap();
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fonts/DejaVuSans-Latin.ttf"),
            dir.path().join("site/fonts/DejaVuSans-Latin.ttf"),
        )
        .unwrap();
        Site { dir }
    }

    fn page(&self, css: &str, body: &str) {
        let html = format!(
            r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><style>
@font-face {{ font-family: "Site"; src: url("fonts/DejaVuSans-Latin.ttf"); }}
body {{ margin: 0; font: 16px/1.4 "Site"; }}
@media (prefers-color-scheme: dark) {{ body {{ color: #ddd; background: #111; }} }}
p {{ margin: 0; white-space: nowrap; }}
{css}
</style></head><body>{body}</body></html>"#
        );
        std::fs::create_dir_all(self.site()).unwrap();
        std::fs::write(self.site().join("index.html"), html).unwrap();
    }

    fn site(&self) -> std::path::PathBuf {
        self.dir.path().join("site")
    }

    fn baseline(&self) -> String {
        self.dir
            .path()
            .join("baseline.json")
            .to_str()
            .unwrap()
            .to_string()
    }

    fn layout(&self, args: &[&str]) -> Run {
        let mut all = vec!["layout", "--json", "-v", "600x800"];
        all.extend_from_slice(args);
        let site = self.site();
        all.push(site.to_str().unwrap());
        cssdiff(&all)
    }

    fn written(&self) -> Value {
        serde_json::from_str(&std::fs::read_to_string(self.baseline()).unwrap()).unwrap()
    }
}

fn clipped(site: &Site, width: f32) {
    site.page(
        &format!(".box {{ width: {width}px; overflow: hidden }}"),
        "<div class=box><p>Measured text</p></div>",
    );
}

fn cut(site: &Site, width: f32) -> f32 {
    clipped(site, width);
    let run = site.layout(&["--rule", "clipped"]);
    -run.report["pages"][0]["findings"][0]["margin"]
        .as_f64()
        .unwrap() as f32
}

#[test]
fn a_clipped_deficit_that_grows_is_worse_and_one_that_shrinks_is_improved() {
    let site = Site::new();
    let text = 40.0 + cut(&site, 40.0);
    let b = site.baseline();
    clipped(&site, text - 8.0);
    let write = site.layout(&["--rule", "clipped", "--write-baseline", &b]);
    assert_eq!(write.code, 0, "{}", write.stderr);
    let measure = site.written()["findings"][0]["measure"].as_f64().unwrap();
    assert!((measure - 8.0).abs() < 0.1, "{}", site.written());

    clipped(&site, text - 20.0);
    let worse = site.layout(&["--rule", "clipped", "--baseline", &b]);
    assert_eq!(worse.code, 1, "{}", worse.stderr);
    let change = &worse.report["baseline"]["worse"][0];
    assert_eq!(change["rule"], "clipped");
    assert_eq!(change["subject"], "cut off by html > body > div.box");
    assert!(
        (change["now"].as_f64().unwrap() - 20.0).abs() < 0.1,
        "{change}"
    );
    assert_eq!(
        worse.report["pages"][0]["findings"][0]["rule"], "clipped",
        "a worse finding is reported again"
    );

    clipped(&site, text - 4.0);
    let better = site.layout(&["--rule", "clipped", "--baseline", &b]);
    assert_eq!(better.code, 0, "{}", better.stderr);
    assert_eq!(better.report["pages"][0]["findings"], json!([]));
    let change = &better.report["baseline"]["improved"][0];
    assert!(
        (change["was"].as_f64().unwrap() - 8.0).abs() < 0.1,
        "{change}"
    );
    assert!(
        (change["now"].as_f64().unwrap() - 4.0).abs() < 0.1,
        "{change}"
    );
}

#[test]
fn a_run_checking_less_than_the_baseline_fails_naming_what_it_drops() {
    let site = Site::new();
    clipped(&site, 20.0);
    let b = site.baseline();
    let write = site.layout(&["--theme", "dark", "--write-baseline", &b]);
    assert_eq!(write.code, 0, "{}", write.stderr);
    assert_eq!(site.written()["run"]["themes"], json!(["dark"]));

    let same = site.layout(&["--theme", "dark", "--baseline", &b]);
    assert_eq!(same.code, 0, "{}", same.stderr);
    let no_theme = site.layout(&["--baseline", &b]);
    assert_eq!(no_theme.code, 2);
    assert!(
        no_theme.stderr.contains("drops --theme dark"),
        "{}",
        no_theme.stderr
    );
    let no_rule = site.layout(&[
        "--theme",
        "dark",
        "--ignore-rule",
        "clipped",
        "--baseline",
        &b,
    ]);
    assert_eq!(no_rule.code, 2);
    assert!(
        no_rule.stderr.contains("drops rule clipped"),
        "{}",
        no_rule.stderr
    );
    let fewer = site.layout(&["--theme", "dark", "--fail-on", "overflow", "--baseline", &b]);
    assert_eq!(fewer.code, 2);
    assert!(
        fewer.stderr.contains("drops --fail-on "),
        "{}",
        fewer.stderr
    );
}

#[test]
fn writing_onto_a_baseline_refuses_growth_and_prunes_fixed_findings() {
    let site = Site::new();
    let b = site.baseline();
    site.page(
        ".a, .b { width: 20px; overflow: hidden }",
        "<div class=a><p>First text</p></div><div class=b><p>Second text</p></div>",
    );
    let write = site.layout(&["--rule", "clipped", "--write-baseline", &b]);
    assert_eq!(write.code, 0, "{}", write.stderr);
    assert_eq!(site.written()["findings"].as_array().unwrap().len(), 2);

    site.page(
        ".a, .b, .c { width: 20px; overflow: hidden }",
        "<div class=a><p>First text</p></div><div class=b><p>Second text</p></div><div class=c><p>Third</p></div>",
    );
    let before = std::fs::read(&b).unwrap();
    for args in [
        vec!["--rule", "clipped", "--baseline", &b, "--baseline-write"],
        vec!["--rule", "clipped", "--write-baseline", &b],
    ] {
        let grow = site.layout(&args);
        assert_eq!(grow.code, 2, "{args:?}: {}", grow.stderr);
        assert!(
            grow.stderr.contains("refusing to grow baseline")
                && grow
                    .stderr
                    .contains("new: index.html html > body > div.c > p clipped"),
            "{}",
            grow.stderr
        );
        assert_eq!(std::fs::read(&b).unwrap(), before, "the file is unchanged");
    }
    let escape = site.layout(&[
        "--rule",
        "clipped",
        "--write-baseline",
        &b,
        "--allow-growth",
        "x",
    ]);
    assert_eq!(escape.code, 2);
    assert!(
        escape
            .stderr
            .contains("unexpected argument '--allow-growth'")
    );

    site.page(
        ".b { width: 20px; overflow: hidden }",
        "<div class=a><p>First text</p></div><div class=b><p>Second text</p></div>",
    );
    let prune = site.layout(&["--rule", "clipped", "--baseline", &b, "--baseline-write"]);
    assert_eq!(prune.code, 0, "{}", prune.stderr);
    assert_eq!(
        prune.report["baseline"]["fixed"][0]["anchor"],
        "html > body > div.a > p"
    );
    let anchors: Vec<Value> = site.written()["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["anchor"].clone())
        .collect();
    assert_eq!(anchors, [json!("html > body > div.b > p")]);
}

#[test]
fn a_baseline_from_0_13_still_loads_and_matches_by_key() {
    let site = Site::new();
    clipped(&site, 20.0);
    let b = site.baseline();
    std::fs::write(
        &b,
        r#"{"findings": [{"page": "index.html", "path": "/html[1]/body[1]/div[1]/p[1]", "rule": "clipped", "subject": "cut off by html > body > div.box"}]}"#,
    )
    .unwrap();
    let run = site.layout(&["--rule", "clipped", "--baseline", &b]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(run.stderr.contains("records no measures"), "{}", run.stderr);
    let rewrite = site.layout(&["--rule", "clipped", "--baseline", &b, "--baseline-write"]);
    assert_eq!(rewrite.code, 0, "{}", rewrite.stderr);
    assert_eq!(site.written()["version"], 3);
    assert!(site.written()["findings"][0]["measure"].is_number());
    assert_eq!(
        site.written()["findings"][0]["anchor"],
        "html > body > div.box > p"
    );
}

#[test]
fn a11y_and_tokens_baselines_refuse_growth_too() {
    let site = Site::new();
    site.page("", "<main><button></button></main>");
    let b = site.baseline();
    let a11y = |args: &[&str]| {
        let mut all = vec!["a11y", "--json", "-v", "600x800"];
        all.extend_from_slice(args);
        let s = site.site();
        all.push(s.to_str().unwrap());
        cssdiff(&all)
    };
    assert_eq!(a11y(&["--write-baseline", &b]).code, 0);
    site.page("", "<main><button></button><a href=/x></a></main>");
    let grow = a11y(&["--baseline", &b, "--baseline-write"]);
    assert_eq!(grow.code, 2, "{}", grow.stderr);
    assert!(grow.stderr.contains("refusing to grow baseline"));

    let tokens = |args: &[&str]| {
        let mut all = vec!["tokens", "--json", "-v", "600x800"];
        all.extend_from_slice(args);
        let s = site.site();
        all.push(s.to_str().unwrap());
        cssdiff(&all)
    };
    let scale = site.dir.path().join("scale.json");
    std::fs::write(&scale, r#"{"spacing": ["8px"]}"#).unwrap();
    let scale = scale.to_str().unwrap();
    let t = site.dir.path().join("tokens.json");
    let t = t.to_str().unwrap();
    site.page("p { padding: 9px }", "<p>a</p>");
    assert_eq!(tokens(&["--scale", scale, "--write-baseline", t]).code, 0);
    site.page(
        "p { padding: 9px } div { padding: 10px }",
        "<p>a</p><div>b</div>",
    );
    let before = std::fs::read(t).unwrap();
    let grow = tokens(&["--scale", scale, "--write-baseline", t]);
    assert_eq!(grow.code, 2, "{}", grow.stderr);
    assert!(grow.stderr.contains("new: spacing 10px"), "{}", grow.stderr);
    assert_eq!(std::fs::read(t).unwrap(), before);
}

#[test]
fn an_unverified_contrast_that_becomes_measurable_and_fails_is_new() {
    let site = Site::new();
    let b = site.baseline();
    site.page(
        ".hero { color: #999; background: linear-gradient(#fff, #eee) }",
        "<p class=hero>Title</p>",
    );
    let args = ["--rule", "contrast", "--state", "none"];
    let mut write = args.to_vec();
    write.extend(["--write-baseline", &b]);
    assert_eq!(site.layout(&write).code, 0);
    assert_eq!(site.written()["findings"][0]["subject"], "unverified");

    site.page(
        ".hero { color: #999; background: #fff }",
        "<p class=hero>Title</p>",
    );
    let mut run = args.to_vec();
    run.extend(["--baseline", &b]);
    let run = site.layout(&run);
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert_eq!(run.report["baseline"]["new"][0]["subject"], "needs 4.5:1");
}

/// A clipped box whose class, attribute or ancestors carry `hash`.
fn scoped(site: &Site, family: &str, hash: &str) {
    let (css, body) = match family {
        "svelte" => (
            format!(".box.svelte-{hash} {{ width: 20px; overflow: hidden }}"),
            format!(
                "<div class=\"box svelte-{hash}\"><p class=svelte-{hash}>Measured text</p></div>"
            ),
        ),
        "astro" => (
            format!(".box.astro-{hash} {{ width: 20px; overflow: hidden }}"),
            format!("<div class=\"box astro-{hash}\"><p>Measured text</p></div>"),
        ),
        "astro-cid" => (
            format!(".box[data-astro-cid-{hash}] {{ width: 20px; overflow: hidden }}"),
            format!("<div class=box data-astro-cid-{hash}><p>Measured text</p></div>"),
        ),
        "vue" => (
            format!(".box[data-v-{hash}] {{ width: 20px; overflow: hidden }}"),
            format!("<div class=box data-v-{hash}><p data-v-{hash}>Measured text</p></div>"),
        ),
        "vite-module" => (
            format!("._box_{hash}_1 {{ width: 20px; overflow: hidden }}"),
            format!("<div class=_box_{hash}_1><p>Measured text</p></div>"),
        ),
        "next-module" => (
            format!(".Card_box__{hash} {{ width: 20px; overflow: hidden }}"),
            format!("<div class=Card_box__{hash}><p>Measured text</p></div>"),
        ),
        _ => unreachable!(),
    };
    site.page(&css, &body);
}

#[test]
fn the_same_finding_under_another_scoped_hash_matches_its_entry() {
    for (family, a, b, anchor) in [
        ("svelte", "1n46o8q", "x7ab2c", "html > body > div.box > p"),
        ("astro", "j7pv25f6", "k2lm9q0z", "html > body > div.box > p"),
        (
            "astro-cid",
            "j7pv25f6",
            "k2lm9q0z",
            "html > body > div.box > p",
        ),
        ("vue", "7ba5bd90", "1c2d3e4f", "html > body > div.box > p"),
        ("vite-module", "1lqx6", "9zk2w", "html > body > div.box > p"),
        (
            "next-module",
            "3xQ7v",
            "Zp0_a",
            "html > body > div.Card_box > p",
        ),
    ] {
        let site = Site::new();
        let b_path = site.baseline();
        scoped(&site, family, a);
        let write = site.layout(&["--rule", "clipped", "--write-baseline", &b_path]);
        assert_eq!(write.code, 0, "{family}: {}", write.stderr);
        let entry = &site.written()["findings"][0];
        assert_eq!(entry["anchor"], anchor, "{family}: {entry}");
        assert!(
            !entry.to_string().contains(a),
            "{family}: the hash is not recorded: {entry}"
        );

        scoped(&site, family, b);
        let run = site.layout(&["--rule", "clipped", "--baseline", &b_path]);
        assert_eq!(run.code, 0, "{family}: {}", run.stderr);
        assert_eq!(run.report["baseline"]["new"], json!([]), "{family}");
        assert_eq!(run.report["baseline"]["fixed"], json!([]), "{family}");
        assert_eq!(run.report["pages"][0]["findings"], json!([]), "{family}");
    }
}

#[test]
fn a_moved_element_is_new_but_an_edit_elsewhere_keeps_it_known() {
    let site = Site::new();
    let b = site.baseline();
    let css = ".box { width: 20px; overflow: hidden }";
    site.page(
        css,
        "<div id=app><div class=box><p>Measured text</p></div></div>",
    );
    let write = site.layout(&["--rule", "clipped", "--write-baseline", &b]);
    assert_eq!(write.code, 0, "{}", write.stderr);
    assert_eq!(
        site.written()["findings"][0]["anchor"],
        "div#app > div.box > p"
    );

    site.page(
        css,
        "<div>Banner</div><div id=app><nav></nav><div class=box><p>Measured text</p></div></div>",
    );
    let elsewhere = site.layout(&["--rule", "clipped", "--baseline", &b]);
    assert_eq!(elsewhere.code, 0, "{}", elsewhere.stderr);
    assert_eq!(
        elsewhere.report["pages"][0]["findings"],
        json!([]),
        "the structural path changed, the anchor did not"
    );

    site.page(
        css,
        "<div id=app></div><aside><div class=box><p>Measured text</p></div></aside>",
    );
    let moved = site.layout(&["--rule", "clipped", "--baseline", &b]);
    assert_eq!(moved.code, 1, "{}", moved.stderr);
    assert_eq!(
        moved.report["baseline"]["new"][0]["anchor"],
        "html > body > aside > div.box > p"
    );
    assert_eq!(
        moved.report["baseline"]["fixed"][0]["anchor"],
        "div#app > div.box > p"
    );
}

#[test]
fn test_ids_anchor_and_a_later_twin_sibling_gets_nth_of_type() {
    let site = Site::new();
    let b = site.baseline();
    site.page(
        ".box { width: 20px; overflow: hidden }",
        "<section data-testid=hero><div class=box><p>One</p></div><div class=box><p>Measured text</p></div></section>",
    );
    let write = site.layout(&["--rule", "clipped", "--write-baseline", &b]);
    assert_eq!(write.code, 0, "{}", write.stderr);
    let anchors: Vec<Value> = site.written()["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["anchor"].clone())
        .collect();
    assert_eq!(
        anchors,
        [
            json!("section[data-testid=\"hero\"] > div.box > p"),
            json!("section[data-testid=\"hero\"] > div.box:nth-of-type(2) > p"),
        ]
    );
}

#[test]
fn hash_class_patterns_are_recorded_in_the_baseline() {
    let site = Site::new();
    let b = site.baseline();
    let emotion = |hash: &str| {
        site.page(
            &format!(".css-{hash} {{ width: 20px; overflow: hidden }}"),
            &format!("<div class=\"box css-{hash}\"><p>Measured text</p></div>"),
        )
    };
    emotion("1x2y3z");
    assert_eq!(
        site.layout(&["--rule", "clipped", "--write-baseline", &b])
            .code,
        0
    );
    emotion("9q8w7e");
    let unknown = site.layout(&["--rule", "clipped", "--baseline", &b]);
    assert_eq!(unknown.code, 1, "css-* is not a default pattern");

    emotion("1x2y3z");
    std::fs::remove_file(&b).unwrap();
    let write = site.layout(&[
        "--rule",
        "clipped",
        "--hash-class",
        "css-#",
        "--write-baseline",
        &b,
    ]);
    assert_eq!(write.code, 0, "{}", write.stderr);
    assert_eq!(site.written()["hash_classes"], json!(["css-#"]));
    emotion("9q8w7e");
    let known = site.layout(&["--rule", "clipped", "--baseline", &b]);
    assert_eq!(known.code, 0, "{}", known.stderr);

    let bad = site.layout(&[
        "--rule",
        "clipped",
        "--hash-class",
        "css-",
        "--baseline",
        &b,
    ]);
    assert_eq!(bad.code, 2);
    assert!(bad.stderr.contains("`#` marks the hash"), "{}", bad.stderr);
}

#[test]
fn an_older_baseline_with_hash_classes_is_renormalised_on_read() {
    let site = Site::new();
    let b = site.baseline();
    std::fs::write(
        &b,
        r#"{"version": 2, "findings": [{"page": "index.html", "path": "/html[1]/body[1]/div[1]/div[1]/p[1]", "rule": "clipped", "subject": "cut off by html > body > div#app > div.box.svelte-1n46o8q", "measure": 500}]}"#,
    )
    .unwrap();
    site.page(
        ".box.svelte-x7ab2c { width: 20px; overflow: hidden }",
        "<div id=app><div class=\"box svelte-x7ab2c\"><p>Measured text</p></div></div>",
    );
    let run = site.layout(&["--rule", "clipped", "--baseline", &b]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(run.report["baseline"]["fixed"], json!([]));
    assert!(
        run.stderr.contains("knows 1 finding(s) by structural path")
            && run.stderr.contains("rewrite it with --baseline-write"),
        "{}",
        run.stderr
    );

    let rewrite = site.layout(&["--rule", "clipped", "--baseline", &b, "--baseline-write"]);
    assert_eq!(rewrite.code, 0, "{}", rewrite.stderr);
    let entry = &site.written()["findings"][0];
    assert_eq!(site.written()["version"], 3);
    assert_eq!(entry["anchor"], "div#app > div.box > p");
    assert_eq!(entry["subject"], "cut off by div#app > div.box");
    assert!(entry.get("path").is_none(), "{entry}");
    let again = site.layout(&["--rule", "clipped", "--baseline", &b]);
    assert_eq!(again.code, 0, "{}", again.stderr);
    assert!(
        !again.stderr.contains("structural path"),
        "{}",
        again.stderr
    );
}
