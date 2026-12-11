//! Dump every element's border box, as `getBoundingClientRect()` returns it,
//! at every width: `{page: {width: {path: [x, y, width, height, inline]}}}`,
//! `inline` being 1 for non-atomic inline elements.
//!
//! usage: cargo run --release --example boxes -- SITE_DIR BASE MIN..MAX:STEP HEIGHT
use std::collections::BTreeMap;
use std::path::Path;

use cssdiff::page::{Page, Source};
use cssdiff::{Size, site};
use serde_json::{Value, json};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [dir, base, widths, height] = &args[..] else {
        anyhow::bail!("usage: boxes SITE_DIR BASE MIN..MAX:STEP HEIGHT");
    };
    let (range, step) = widths.split_once(':').unwrap_or((widths, "1"));
    let (min, max) = range.split_once("..").expect("MIN..MAX");
    let widths: Vec<u32> = (min.parse()?..=max.parse()?)
        .step_by(step.parse()?)
        .collect();
    let height: u32 = height.parse()?;

    let (root, pages) = site::pages(Path::new(dir))?;
    let source = Source::Dir {
        root,
        base: base.clone(),
    };
    let round = |v: f64| (v * 100.0).round() / 100.0;
    let mut out = BTreeMap::new();
    for rel in pages {
        let mut page = Page::load(&source, &rel, None)?;
        let mut by_width = BTreeMap::new();
        for &width in &widths {
            page.resolve_at(Size { width, height });
            let mut by_path = serde_json::Map::new();
            for entry in page.entries() {
                if entry.key.ends_with("::before") || entry.key.ends_with("::after") {
                    continue;
                }
                let r = page.doc.get_client_bounding_rect(entry.node);
                let r = r.map_or([0.0; 4], |r| [r.x, r.y, r.width, r.height]);
                let inline = page.doc.inline_fragment_rects(entry.node).is_some();
                by_path.insert(
                    entry.key,
                    json!([r.map(round).to_vec(), vec![inline as u8 as f64]].concat()),
                );
            }
            by_width.insert(width.to_string(), Value::Object(by_path));
        }
        out.insert(rel.display().to_string(), by_width);
    }
    println!("{}", serde_json::to_string(&out)?);
    Ok(())
}
