//! Dump where cssdiff breaks every text block of a site at every width, as
//! JSON: `{page: {width: {path: {"lines": [...], "closest": px}}}}`.
//!
//! usage: cargo run --release --example lines -- SITE_DIR MIN..MAX:STEP HEIGHT
use std::collections::BTreeMap;
use std::path::Path;

use cssdiff::lines::blocks;
use cssdiff::page::{Page, Source};
use cssdiff::{Size, site};
use serde_json::{Value, json};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [dir, widths, height] = &args[..] else {
        anyhow::bail!("usage: lines SITE_DIR MIN..MAX:STEP HEIGHT");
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
        base: String::new(),
    };
    let mut out = BTreeMap::new();
    for rel in pages {
        let mut page = Page::load(&source, &rel, None)?;
        let mut by_width = BTreeMap::new();
        for &width in &widths {
            page.resolve_at(Size { width, height });
            let mut by_path = BTreeMap::new();
            for block in blocks(&page) {
                if block.text.trim().is_empty() {
                    continue;
                }
                let closest = block
                    .lines
                    .iter()
                    .flat_map(|l| [Some(l.slack.abs()), l.pull_margin.map(f32::abs)])
                    .flatten()
                    .fold(f32::INFINITY, f32::min);
                let lines: Vec<String> = block
                    .lines
                    .iter()
                    .map(|l| l.text.trim().to_string())
                    .filter(|t| !t.is_empty())
                    .collect();
                by_path.insert(
                    block.key,
                    json!({ "lines": lines, "closest": closest, "width": block.content_width }),
                );
            }
            by_width.insert(
                width.to_string(),
                Value::Object(by_path.into_iter().collect()),
            );
        }
        out.insert(rel.display().to_string(), by_width);
    }
    println!("{}", serde_json::to_string(&out)?);
    Ok(())
}
