//! Adaptive light and dark theme palette tokens for Honcha.

pub use honcha::model::ThemeMode as ThemeChoice;
use rune::Color;

fn hex(s: &str) -> Color {
    rune::color::hex(s).expect("static hex colour")
}

pub fn is_dark(choice: ThemeChoice, system_dark: bool) -> bool {
    match choice {
        ThemeChoice::System => system_dark,
        ThemeChoice::Light => false,
        ThemeChoice::Dark => true,
    }
}

/// Complete color and glass-optics token set for main, Settings, and Sketch windows.
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub is_dark: bool,
    pub bg: Color,
    pub card: Color,
    pub ink: Color,
    pub muted: Color,
    pub line: Color,
    pub window_border: Color,
    pub accent: Color,
    pub accent_hover: Color,
    pub hover: Color,
    pub button_hover: Color,
    pub active_row: Color,
    pub glass_muted: Color,
    pub glass_label: Color,
    pub glass_caption_hover: Color,
    pub glass_caption_icon: Color,
    pub glass_veil: f32,
    pub glass_frost: f32,
    pub glass_outline: Color,
    pub glass_highlight: Color,
    pub settings_bg_top: Color,
    pub settings_bg_bottom: Color,
    pub settings_border: Color,
    pub settings_group_fill: Color,
    pub settings_group_top: Color,
    pub settings_group_bottom: Color,
    pub settings_group_border: Color,
    pub settings_divider: Color,
    pub settings_btn_fill: Color,
    pub settings_btn_border: Color,
    pub settings_btn_hover: Color,
    pub settings_seg_fill: Color,
    pub settings_seg_border: Color,
    pub settings_seg_active_fill: Color,
    pub settings_seg_active_border: Color,
    pub settings_seg_hover: Color,
    pub settings_switch_off: Color,
    pub settings_switch_border_off: Color,
    pub settings_switch_hover: Color,
    pub settings_caption_fill: Color,
    pub settings_caption_border: Color,
    pub pending_row_fill: Color,
    pub composer_divider: Color,
    pub sketch_canvas_bg: Color,
    pub sketch_grid_dot: Color,
    pub sketch_attach_bg: Color,
    pub sketch_attach_hover: Color,
    pub sketch_attach_fg: Color,
}

impl Palette {
    pub fn for_theme(choice: ThemeChoice, system_dark: bool) -> Self {
        if is_dark(choice, system_dark) {
            Self::dark()
        } else {
            Self::light()
        }
    }

    pub fn light() -> Self {
        Self {
            is_dark: false,
            bg: hex("#e5e8ea"),
            card: hex("#f6f7f8"),
            ink: hex("#262b2e"),
            muted: hex("#858d93"),
            line: hex("#d4d9dd"),
            window_border: hex("#b5bbc1"),
            accent: hex("#007aff"),
            accent_hover: hex("#0066d6"),
            hover: hex("#d5dade"),
            button_hover: hex("#dce1e5"),
            active_row: hex("#dce9f7"),
            glass_muted: hex("#4d555c"),
            glass_label: hex("#394148"),
            glass_caption_hover: hex("#ffffff").alpha(0.42),
            glass_caption_icon: hex("#3a4248"),
            glass_veil: 0.72,
            glass_frost: 0.02,
            glass_outline: hex("#8b9298"),
            glass_highlight: Color::WHITE.alpha(0.72),
            settings_bg_top: hex("#f7f6f5"),
            settings_bg_bottom: hex("#e8ecef"),
            settings_border: hex("#b5bbc1").alpha(0.85),
            settings_group_fill: hex("#000000").alpha(0.045),
            settings_group_top: hex("#ffffff").alpha(0.10),
            settings_group_bottom: hex("#000000").alpha(0.015),
            settings_group_border: hex("#ffffff").alpha(0.42),
            settings_divider: hex("#000000").alpha(0.11),
            settings_btn_fill: hex("#ffffff").alpha(0.34),
            settings_btn_border: hex("#ffffff").alpha(0.48),
            settings_btn_hover: hex("#ffffff").alpha(0.55),
            settings_seg_fill: hex("#000000").alpha(0.05),
            settings_seg_border: hex("#ffffff").alpha(0.36),
            settings_seg_active_fill: hex("#ffffff").alpha(0.58),
            settings_seg_active_border: hex("#ffffff").alpha(0.66),
            settings_seg_hover: hex("#ffffff").alpha(0.20),
            settings_switch_off: hex("#787880").alpha(0.26),
            settings_switch_border_off: hex("#ffffff").alpha(0.46),
            settings_switch_hover: hex("#ffffff").alpha(0.22),
            settings_caption_fill: hex("#ffffff").alpha(0.28),
            settings_caption_border: hex("#ffffff").alpha(0.50),
            pending_row_fill: hex("#ffffff").alpha(0.62),
            composer_divider: hex("#000000").alpha(0.07),
            sketch_canvas_bg: Color::WHITE,
            sketch_grid_dot: hex("#c5ccd2").alpha(0.65),
            sketch_attach_bg: hex("#262b2e"),
            sketch_attach_hover: hex("#3a4147"),
            sketch_attach_fg: hex("#f6f7f8"),
        }
    }

    pub fn dark() -> Self {
        Self {
            is_dark: true,
            bg: hex("#08090b"),
            card: hex("#111317"),
            ink: hex("#edf1f5"),
            muted: hex("#8e98a2"),
            line: hex("#1e2228"),
            window_border: hex("#282d34"),
            accent: hex("#0a84ff"),
            accent_hover: hex("#339aff"),
            hover: hex("#171a1f"),
            button_hover: hex("#1b1f24"),
            active_row: hex("#0d2137"),
            glass_muted: hex("#929ca6"),
            glass_label: hex("#c5ced6"),
            glass_caption_hover: Color::WHITE.alpha(0.12),
            glass_caption_icon: hex("#cfd6dc"),
            glass_veil: 0.58,
            glass_frost: 0.32,
            glass_outline: Color::WHITE.alpha(0.05),
            glass_highlight: Color::WHITE.alpha(0.05),
            settings_bg_top: hex("#0d0f12"),
            settings_bg_bottom: hex("#08090b"),
            settings_border: hex("#282d34").alpha(0.90),
            settings_group_fill: hex("#13161a").alpha(0.97),
            settings_group_top: Color::WHITE.alpha(0.04),
            settings_group_bottom: Color::BLACK.alpha(0.12),
            settings_group_border: Color::WHITE.alpha(0.085),
            settings_divider: Color::WHITE.alpha(0.07),
            settings_btn_fill: Color::WHITE.alpha(0.065),
            settings_btn_border: Color::WHITE.alpha(0.11),
            settings_btn_hover: Color::WHITE.alpha(0.13),
            settings_seg_fill: Color::BLACK.alpha(0.40),
            settings_seg_border: Color::WHITE.alpha(0.08),
            settings_seg_active_fill: hex("#252a31"),
            settings_seg_active_border: Color::WHITE.alpha(0.13),
            settings_seg_hover: Color::WHITE.alpha(0.07),
            settings_switch_off: hex("#5a5a5f").alpha(0.55),
            settings_switch_border_off: Color::WHITE.alpha(0.13),
            settings_switch_hover: Color::WHITE.alpha(0.07),
            settings_caption_fill: Color::WHITE.alpha(0.06),
            settings_caption_border: Color::WHITE.alpha(0.11),
            pending_row_fill: hex("#171a1f").alpha(0.85),
            composer_divider: Color::WHITE.alpha(0.07),
            sketch_canvas_bg: Color::WHITE,
            sketch_grid_dot: hex("#c5ccd2").alpha(0.65),
            sketch_attach_bg: hex("#edf1f5"),
            sketch_attach_hover: hex("#d6dde3"),
            sketch_attach_fg: hex("#08090b"),
        }
    }
}
