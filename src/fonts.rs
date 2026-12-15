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

const INTER_VARIABLE: &[u8] = include_bytes!("../fonts/InterVariable.ttf");
const JETBRAINS_MONO_REGULAR: &[u8] = include_bytes!("../fonts/JetBrainsMono-Regular.ttf");
const JETBRAINS_MONO_BOLD: &[u8] = include_bytes!("../fonts/JetBrainsMono-Bold.ttf");

/// Build the font set for the whole app. Falls back to egui's defaults
/// for glyphs these faces don't cover (CJK, emoji, symbols).
pub fn definitions() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();

    fonts.font_data.insert(
        "inter".to_owned(),
        std::sync::Arc::new(FontData::from_static(INTER_VARIABLE)),
    );
    fonts.font_data.insert(
        "jetbrains-mono".to_owned(),
        std::sync::Arc::new(FontData::from_static(JETBRAINS_MONO_REGULAR)),
    );
    fonts.font_data.insert(
        "jetbrains-mono-bold".to_owned(),
        std::sync::Arc::new(FontData::from_static(JETBRAINS_MONO_BOLD)),
    );

    // Inter first for proportional text; the bundled fallback chain
    // (Ubuntu, Noto, emoji) still covers anything Inter lacks.
    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "inter".to_owned());

    // Only JetBrains Mono + egui's bundled mono fallback: code/table text
    // never falls back to a proportional face.
    fonts.families.insert(
        FontFamily::Monospace,
        vec!["jetbrains-mono".to_owned(), "jetbrains-mono-bold".to_owned()],
    );

    fonts
}
