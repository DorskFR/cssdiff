//! Every target's hit area as cssdiff computes it: its border box and the
//! `::before`/`::after` boxes that take pointer events,
//! `{page: {path: [x, y, width, height]}}`.
//!
//! usage: cargo run --release --example hits -- SITE_DIR WIDTHxHEIGHT [mobile]
use std::collections::BTreeMap;
use std::path::Path;

use cssdiff::page::{Device, Page, Source};
use cssdiff::{Size, geometry, site};
use serde_json::json;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (dir, size, device) = match &args[..] {
        [d, s] => (d, s, Device::Desktop),
        [d, s, m] if m == "mobile" => (d, s, Device::Mobile),
        _ => anyhow::bail!("usage: hits SITE_DIR WIDTHxHEIGHT [mobile]"),
    };
    let size: Size = size.parse().map_err(anyhow::Error::msg)?;
    let (root, pages) = site::pages(Path::new(dir))?;
    let source = Source::Dir {
        root,
        base: String::new(),
    };
    let round = |v: f32| (v * 100.0).round() / 100.0;
    let mut out = BTreeMap::new();
    for rel in &pages {
        let mut page = Page::load_as(&source, rel, None, device)?;
        page.resolve_at(size);
        let found: BTreeMap<String, _> = geometry::hit_areas(&page, size)
            .into_iter()
            .map(|(path, r)| {
                (
                    path,
                    json!([round(r.x), round(r.y), round(r.width), round(r.height)]),
                )
            })
            .collect();
        out.insert(rel.to_string_lossy().into_owned(), found);
    }
    println!("{}", serde_json::to_string(&out)?);
    Ok(())
}
