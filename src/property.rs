use style::properties::{LonghandId, PropertyDeclarationId, PropertyId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Mode {
    /// Cascade output: computed values, independent of layout and fonts
    Computed,
    /// What `getComputedStyle()` returns: layout-dependent properties
    /// (width, height, margins, insets…) become used pixel values
    Used,
}

#[derive(Debug, Clone, Copy)]
pub struct Property {
    pub name: &'static str,
    pub id: LonghandId,
}

/// Every physical CSS longhand exposed by `getComputedStyle()`. Logical
/// longhands (`inline-size`, `margin-block-start`…) are left out: they always
/// resolve to the physical longhand they map to, so they only duplicate it.
/// Gecko-internal properties (`-moz-*`, `-x-*`) are left out too.
pub fn all() -> Vec<Property> {
    prefs();
    // Blitz enables Stylo prefs (grid, columns, writing-mode…) when it creates
    // a document; properties behind them are unknown until then.
    drop(blitz_dom::BaseDocument::new(
        blitz_dom::DocumentConfig::default(),
    ));
    blitz_dom::resolved_style_property_names()
        .iter()
        .filter(|name| !name.starts_with("-moz-") && !name.starts_with("-x-"))
        .filter_map(|&name| {
            let id = PropertyId::parse_enabled_for_all_content(name)
                .ok()?
                .longhand_id()?;
            (!PropertyDeclarationId::Longhand(id).is_logical()).then_some(Property { name, id })
        })
        .collect()
}

/// Stylo prefs Blitz leaves off for CSS Chrome supports: `:has()`, container
/// queries, and properties Blitz parses without laying out. Set before any stylesheet is parsed.
pub(crate) fn prefs() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        stylo_static_prefs::set_pref!("layout.css.scroll-driven-animations.enabled", true);
        stylo_static_prefs::set_pref!("layout.css.has-selector.enabled", true);
        stylo_static_prefs::set_pref!("layout.css.container-queries.enabled", true);
    });
}
