use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use parley::FontContext;
use parley::fontique::{Blob, Collection, CollectionOptions, GenericFamily, SourceCache};

const EXTENSIONS: [&str; 5] = ["ttf", "otf", "ttc", "woff", "woff2"];

/// System fonts are never read, so results do not depend on the machine.
pub fn context(dirs: &[PathBuf]) -> Result<FontContext> {
    let mut ctx = FontContext {
        source_cache: SourceCache::new_shared(),
        collection: Collection::new(CollectionOptions {
            shared: false,
            system_fonts: false,
        }),
    };
    ctx.collection
        .register_fonts(Blob::new(Arc::new(blitz_dom::BULLET_FONT) as _), None);
    let mut families = Vec::new();
    for dir in dirs {
        let files = font_files(dir)?;
        if files.is_empty() {
            bail!(
                "no font files ({}) in {}",
                EXTENSIONS.join(", "),
                dir.display()
            );
        }
        for file in files {
            let bytes =
                std::fs::read(&file).with_context(|| format!("reading {}", file.display()))?;
            let decoded = blitz_dom::decode_font_bytes(&bytes).into_owned();
            let mut registered = ctx
                .collection
                .register_fonts(Blob::new(Arc::new(decoded) as _), None);
            if registered.is_empty() {
                bail!("{} is not a readable font", file.display());
            }
            registered.sort_by_key(|(_, fonts)| fonts.iter().map(|f| f.index()).min());
            for (family, _) in registered {
                if !families.contains(&family) {
                    families.push(family);
                }
            }
        }
    }
    for generic in [
        GenericFamily::SansSerif,
        GenericFamily::Serif,
        GenericFamily::Monospace,
        GenericFamily::SystemUi,
        GenericFamily::UiSansSerif,
        GenericFamily::UiSerif,
        GenericFamily::UiMonospace,
    ] {
        ctx.collection
            .append_generic_families(generic, families.iter().copied());
    }
    Ok(ctx)
}

fn font_files(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries =
            std::fs::read_dir(&dir).with_context(|| format!("reading {}", dir.display()))?;
        for entry in entries {
            let path = entry?.path();
            if path.is_dir() {
                stack.push(path);
            } else if path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
            {
                out.push(path);
            }
        }
    }
    out.sort();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collection(fonts: &[&[u8]]) -> Vec<u8> {
        let header = 12 + 4 * fonts.len();
        let dirs: usize = fonts
            .iter()
            .map(|f| 12 + 16 * u16::from_be_bytes([f[4], f[5]]) as usize)
            .sum();
        let mut out = Vec::new();
        out.extend(b"ttcf");
        out.extend(0x0001_0000u32.to_be_bytes());
        out.extend((fonts.len() as u32).to_be_bytes());
        let mut dir_at = header;
        let mut data = Vec::new();
        let mut tables = Vec::new();
        for font in fonts {
            out.extend((dir_at as u32).to_be_bytes());
            let count = u16::from_be_bytes([font[4], font[5]]) as usize;
            let mut dir = font[..12].to_vec();
            for i in 0..count {
                let rec = &font[12 + 16 * i..28 + 16 * i];
                let at = u32::from_be_bytes(rec[8..12].try_into().unwrap()) as usize;
                let len = u32::from_be_bytes(rec[12..16].try_into().unwrap()) as usize;
                dir.extend(&rec[..8]);
                dir.extend(((header + dirs + data.len()) as u32).to_be_bytes());
                dir.extend(&rec[12..16]);
                data.extend(&font[at..at + len]);
                data.resize(data.len().next_multiple_of(4), 0);
            }
            dir_at += dir.len();
            tables.extend(dir);
        }
        out.extend(tables);
        out.extend(data);
        out
    }

    #[test]
    fn families_of_one_file_keep_their_order_in_it() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("both.ttc"),
            collection(&[
                include_bytes!("../tests/fixtures/fonts/NotoSansKR-Subset.otf"),
                include_bytes!("../tests/fixtures/fonts/DejaVuSans-Latin.ttf"),
            ]),
        )
        .unwrap();
        for _ in 0..32 {
            let mut ctx = context(&[dir.path().to_path_buf()]).unwrap();
            let ids: Vec<_> = ctx
                .collection
                .generic_families(GenericFamily::SansSerif)
                .collect();
            let names: Vec<_> = ids
                .into_iter()
                .map(|id| ctx.collection.family_name(id).unwrap().to_owned())
                .collect();
            assert_eq!(names, ["Noto Sans CJK KR", "DejaVu Sans"]);
        }
    }
}
