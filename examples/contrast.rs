//! Every visible text element's contrast as cssdiff computes it, per theme:
//! `{theme: {page: {path: [ratio, needed, unknown]}}}`. Themes: `light`,
//! `dark` (prefers-color-scheme) or NAME:ATTRIBUTE=VALUE set on `<html>`.
//!
//! usage: cargo run --release --example contrast -- SITE_DIR BASE WIDTHxHEIGHT THEMES [FONT_DIR]
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use cssdiff::page::{Page, Source};
use cssdiff::{Size, checks, fonts, site};
use serde_json::json;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (dir, base, size, themes) = match &args[..] {
        [d, b, s, t] | [d, b, s, t, _] => (d, b, s, t),
        _ => anyhow::bail!("usage: contrast SITE_DIR BASE WIDTHxHEIGHT THEMES [FONT_DIR]"),
    };
    let fonts = match args.get(4) {
        Some(dir) => Some(fonts::context(&[PathBuf::from(dir)])?),
        None => None,
    };
    let size: Size = size.parse().map_err(anyhow::Error::msg)?;
    let (root, pages) = site::pages(Path::new(dir))?;
    let source = Source::Dir {
        root,
        base: base.clone(),
    };
    let mut out = BTreeMap::new();
    for theme in themes.split(',') {
        let mut by_page = BTreeMap::new();
        for rel in &pages {
            let mut page = Page::load(&source, rel, fonts.as_ref())?;
            match theme.split_once(':') {
                Some((_, attr)) => {
                    let (name, value) = attr.split_once('=').expect("ATTRIBUTE=VALUE");
                    page.set_root_attr(name, Some(value));
                }
                None => page.set_dark(theme == "dark"),
            }
            page.resolve_at(size);
            let found: BTreeMap<String, _> = checks::contrast_ratios(&page, size, theme == "dark")
                .into_iter()
                .map(|(path, ratio, needed, unknown)| {
                    let ratio = (ratio * 100.0).round() / 100.0;
                    (path, json!([ratio, needed, unknown]))
                })
                .collect();
            by_page.insert(rel.to_string_lossy().into_owned(), found);
        }
        out.insert(theme.split(':').next().unwrap().to_string(), by_page);
    }
    println!("{}", serde_json::to_string(&out)?);
    Ok(())
}
