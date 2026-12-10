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
            let registered = ctx
                .collection
                .register_fonts(Blob::new(Arc::new(decoded) as _), None);
            if registered.is_empty() {
                bail!("{} is not a readable font", file.display());
            }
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
