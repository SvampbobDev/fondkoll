//! The window's look: every colour, text size and the font, applied to
//! egui's style once at start. Other modules use these names, not literals.
//! The colours are the website's (`site/style.css`) and the icon's, dark.

use std::path::PathBuf;

use eframe::egui::{self, Color32, FontFamily, FontId, RichText, Stroke, TextStyle};

/// Window background: the icon's tile, the website's ink.
pub(crate) const BACKGROUND: Color32 = Color32::from_rgb(0x15, 0x21, 0x2e);
/// Raised surfaces: the selected row, panels, popups.
pub(crate) const SURFACE: Color32 = Color32::from_rgb(0x1f, 0x30, 0x42);
/// Lines and borders.
pub(crate) const LINE: Color32 = Color32::from_rgb(0x2a, 0x3b, 0x4d);
/// Text: the website's paper.
pub(crate) const TEXT: Color32 = Color32::from_rgb(0xee, 0xf2, 0xf5);
pub(crate) const SECONDARY: Color32 = Color32::from_rgb(0x9d, 0xb0, 0xc3);
/// An up move: the icon's dot.
pub(crate) const UP: Color32 = Color32::from_rgb(0x50, 0xc8, 0x78);
pub(crate) const DOWN: Color32 = Color32::from_rgb(0xf0, 0x7a, 0x72);
/// Problems, and stored estimates still being refreshed.
pub(crate) const WARNING: Color32 = Color32::from_rgb(0xe6, 0xb4, 0x3c);
/// The selection mark, the active tab, links.
pub(crate) const ACCENT: Color32 = Color32::from_rgb(0x8f, 0xb8, 0xec);

/// The names the rest of the UI has used for the same colours.
pub(crate) const GREEN: Color32 = UP;
pub(crate) const RED: Color32 = DOWN;
pub(crate) const AMBER: Color32 = WARNING;
pub(crate) const MUTED: Color32 = SECONDARY;

/// Text sizes in points.
pub(crate) const BODY: f32 = 15.0;
pub(crate) const SMALL: f32 = 13.0;
#[expect(dead_code, reason = "used by the fund list, next in the redesign")]
pub(crate) const LIST_NAME: f32 = 15.0;
#[expect(dead_code, reason = "used by the fund list, next in the redesign")]
pub(crate) const LIST_MOVE: f32 = 19.0;
pub(crate) const HEADLINE: f32 = 42.0;
pub(crate) const TITLE: f32 = 19.0;

/// Bahnschrift at its semibold weight. egui's `strong()` only changes the
/// colour, so weight comes from the font's `wght` axis.
pub(crate) fn semibold(text: RichText) -> RichText {
    text.variation("wght", 600.0)
}

/// egui's default fonts with Hack (the bundled monospace font) as a fallback
/// for proportional text, since Ubuntu-Light has no arrows (↑ ↓ →), and
/// Bahnschrift first when it could be read.
pub(crate) fn fonts(bahnschrift: Option<Vec<u8>>) -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    if let Some(bytes) = bahnschrift {
        fonts
            .font_data
            .insert("Bahnschrift".to_owned(), egui::FontData::from_owned(bytes).into());
        if let Some(family) = fonts.families.get_mut(&FontFamily::Proportional) {
            family.insert(0, "Bahnschrift".to_owned());
        }
    }
    if let Some(family) = fonts.families.get_mut(&FontFamily::Proportional) {
        family.push("Hack".to_owned());
    }
    fonts
}

/// Bahnschrift, the website's face, from the Windows fonts folder; it ships
/// with Windows 10 and 11, so the program carries no font file.
pub(crate) fn read_bahnschrift() -> Option<Vec<u8>> {
    let windows = std::env::var_os("WINDIR").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    let path = windows.join("Fonts").join("bahnschrift.ttf");
    match std::fs::read(&path) {
        Ok(bytes) => Some(bytes),
        Err(e) => {
            tracing::warn!(
                "Bahnschrift not read from {}, using the default font: {e}",
                path.display()
            );
            None
        }
    }
}

/// Fonts, the dark theme and its colours and text sizes.
pub(crate) fn apply(ctx: &egui::Context) {
    ctx.set_fonts(fonts(read_bahnschrift()));
    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |style| {
        use TextStyle::{Body, Button, Heading, Monospace, Small};
        for (text_style, size, family) in [
            (Body, BODY, FontFamily::Proportional),
            (Button, BODY, FontFamily::Proportional),
            (Small, SMALL, FontFamily::Proportional),
            (Heading, TITLE, FontFamily::Proportional),
            (Monospace, SMALL, FontFamily::Monospace),
        ] {
            style.text_styles.insert(text_style, FontId::new(size, family));
        }

        let v = &mut style.visuals;
        v.panel_fill = BACKGROUND;
        v.window_fill = BACKGROUND;
        v.window_stroke = Stroke::new(1.0, LINE);
        v.faint_bg_color = SURFACE;
        v.extreme_bg_color = SURFACE;
        v.override_text_color = Some(TEXT);
        v.weak_text_color = Some(SECONDARY);
        v.hyperlink_color = ACCENT;
        v.warn_fg_color = WARNING;
        v.selection.bg_fill = SURFACE;
        v.selection.stroke = Stroke::new(1.0, ACCENT);

        let w = &mut v.widgets;
        w.noninteractive.bg_fill = BACKGROUND;
        w.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
        w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
        for (state, border) in [
            (&mut w.inactive, LINE),
            (&mut w.hovered, ACCENT),
            (&mut w.active, ACCENT),
            (&mut w.open, LINE),
        ] {
            state.bg_fill = SURFACE;
            state.weak_bg_fill = SURFACE;
            state.bg_stroke = Stroke::new(1.0, border);
            state.fg_stroke = Stroke::new(1.0, TEXT);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{self, Color32};

    #[test]
    fn fonts_put_bahnschrift_first_and_keep_hack_as_fallback() {
        let defs = fonts(Some(vec![0u8; 4]));
        let prop = &defs.families[&egui::FontFamily::Proportional];
        assert_eq!(prop.first().map(String::as_str), Some("Bahnschrift"));
        assert!(prop.iter().any(|f| f == "Hack"));
        assert!(defs.font_data.contains_key("Bahnschrift"));
    }

    #[test]
    fn fonts_without_bahnschrift_keep_egui_defaults() {
        let defs = fonts(None);
        let prop = &defs.families[&egui::FontFamily::Proportional];
        assert!(!prop.iter().any(|f| f == "Bahnschrift"));
        assert_eq!(
            prop.first(),
            egui::FontDefinitions::default().families[&egui::FontFamily::Proportional].first()
        );
        assert!(prop.iter().any(|f| f == "Hack"));
    }

    #[test]
    fn colours_match_the_design() {
        assert_eq!(BACKGROUND, Color32::from_rgb(0x15, 0x21, 0x2e));
        assert_eq!(UP, Color32::from_rgb(0x50, 0xc8, 0x78));
        assert_eq!(DOWN, Color32::from_rgb(0xf0, 0x7a, 0x72));
        assert_eq!(ACCENT, Color32::from_rgb(0x8f, 0xb8, 0xec));
    }
}
