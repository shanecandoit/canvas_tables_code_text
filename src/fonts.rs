//! Bundled typography: Inter (proportional) + JetBrains Mono (monospace),
//! embedded at compile time and registered with egui at startup.
//!
//! This replaces egui's default Ubuntu font, which rasterizes small and
//! smudgy at 100% display scaling. Inter's larger x-height and open
//! apertures stay legible at UI sizes, and JetBrains Mono is the face
//! reserved for code/table content per the spec.
//!
//! Font files live in `fonts/` (with their OFL licenses) and are pulled
//! into the binary with `include_bytes!`, so the app stays a single exe.

use egui::text::{FontData, FontDefinitions, FontFamily};

const INTER_REGULAR: &[u8] = include_bytes!("../fonts/Inter-Regular.ttf");
const JETBRAINS_MONO_REGULAR: &[u8] = include_bytes!("../fonts/JetBrainsMono-Regular.ttf");

/// Build the font set for the whole app. Falls back to egui's defaults
/// for glyphs these faces don't cover (CJK, emoji, symbols).
pub fn definitions() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();

    fonts
        .font_data
        .insert("inter".to_owned(), FontData::from_static(INTER_REGULAR));
    fonts.font_data.insert(
        "jetbrains-mono".to_owned(),
        FontData::from_static(JETBRAINS_MONO_REGULAR),
    );

    // Inter first for proportional text; the bundled fallback chain
    // (Ubuntu, Noto, emoji) still covers anything Inter lacks.
    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "inter".to_owned());

    // Code and table text use JetBrains Mono. egui's font list is a glyph
    // fallback chain, so a second weight with the same coverage adds nothing.
    fonts
        .families
        .insert(FontFamily::Monospace, vec!["jetbrains-mono".to_owned()]);

    fonts
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::FontId;
    use egui::epaint::text::Fonts;

    /// Every non-ASCII character in the UI source must be drawable, or it
    /// shows up as an empty box (as the old pencil button did).
    #[test]
    fn every_symbol_in_the_ui_source_has_a_glyph() {
        let fonts = Fonts::new(1.0, 2048, definitions());
        let sources = [
            include_str!("canvas.rs"),
            include_str!("view.rs"),
            include_str!("flow.rs"),
            include_str!("../lua/app.lua"),
            include_str!("../lua/example.lua"),
            include_str!("../lua/snippets.lua"),
            include_str!("../lua/blocks.lua"),
            include_str!("../lua/dataflow.lua"),
            include_str!("../lua/examples.lua"),
            include_str!("../lua/bridge.lua"),
        ];
        let missing: Vec<char> = sources
            .iter()
            .flat_map(|source| source.chars())
            .filter(|c| !c.is_ascii())
            .filter(|c| !fonts.has_glyph(&FontId::proportional(13.0), *c))
            .collect();
        assert!(missing.is_empty(), "no glyph for {missing:?}");
    }
}
