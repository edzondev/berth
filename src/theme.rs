use std::borrow::Cow;

use gpui_kit::{
    component::{Theme, ThemeMode},
    *,
};

pub const SANS: &str = "IBM Plex Sans";
pub const MONO: &str = "IBM Plex Mono";
/// Widgets size their text at 0.875 rem. This makes that 13 px, the body size.
pub const REM: f32 = 13. / 0.875;
/// Colors that tell log sources apart.
pub const SERIES: usize = 6;

pub struct Palette {
    pub shell: u32,
    pub panel: u32,
    pub raise: u32,
    pub selected: u32,
    pub line: u32,
    pub edge: u32,
    pub text: u32,
    pub muted: u32,
    pub blue: u32,
    pub on_blue: u32,
    pub amber: u32,
    pub amber_bg: u32,
    pub red: u32,
    pub red_bg: u32,
    /// With alpha: it dims the window behind a dialog.
    pub shade: u32,
    pub series: [u32; SERIES],
}

static DARK: Palette = Palette {
    shell: 0x08090c,
    panel: 0x0f1217,
    raise: 0x181c23,
    selected: 0x16263a,
    line: 0x20252e,
    edge: 0x323945,
    text: 0xe8ebf0,
    muted: 0x98a1af,
    blue: 0x58a6ff,
    on_blue: 0x061425,
    amber: 0xf0b453,
    amber_bg: 0x231c10,
    red: 0xff8080,
    red_bg: 0x2a1619,
    shade: 0x03040699,
    series: [0x7dbbff, 0x74d3b2, 0xbba7f7, 0xf09fcb, 0xc3cf7f, 0x6fd0e4],
};

static LIGHT: Palette = Palette {
    shell: 0xedf0f4,
    panel: 0xffffff,
    raise: 0xf2f4f7,
    selected: 0xe2eefd,
    line: 0xdfe4ea,
    edge: 0xbec6d1,
    text: 0x141920,
    muted: 0x56606f,
    blue: 0x1a64c8,
    on_blue: 0xffffff,
    amber: 0x8a5300,
    amber_bg: 0xfcf4e3,
    red: 0xb92a34,
    red_bg: 0xfdedee,
    shade: 0x1419206b,
    series: [0x1a64c8, 0x0b7355, 0x6a48c4, 0xa83274, 0x5e6b0c, 0x0c6d85],
};

pub fn palette(light: bool) -> &'static Palette {
    if light { &LIGHT } else { &DARK }
}

pub fn load_fonts(cx: &App) -> Result<()> {
    cx.text_system().add_fonts(vec![
        Cow::Borrowed(include_bytes!("../assets/fonts/IBMPlexSans-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/IBMPlexSans-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/IBMPlexSans-SemiBold.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/IBMPlexMono-Regular.ttf")),
    ])
}

/// Hands our palette to the widget library, so buttons, inputs, menus and
/// tooltips match the rest of the window.
pub fn apply(light: bool, cx: &mut App) {
    let p = palette(light);
    let mode = if light {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    };
    Theme::change(mode, None, cx);
    Theme::update(cx, |theme| {
        theme.font_family = SANS.into();
        theme.mono_font_family = MONO.into();
        theme.radius = px(6.);
        theme.background = rgb(p.panel).into();
        theme.foreground = rgb(p.text).into();
        theme.muted_foreground = rgb(p.muted).into();
        theme.border = rgb(p.edge).into();
        theme.ring = rgb(p.blue).into();
        theme.caret = rgb(p.text).into();
        theme.selection = Hsla::from(rgb(p.blue)).opacity(0.3);
        theme.accent = rgb(p.line).into();
        theme.accent_foreground = rgb(p.text).into();
        theme.popover = rgb(p.raise).into();
        theme.popover_foreground = rgb(p.text).into();
        theme.primary = rgb(p.blue).into();
        theme.danger = rgb(p.red).into();
        theme.secondary_foreground = rgb(p.muted).into();
        theme.button_active = rgb(p.edge).into();
        theme.button_secondary = rgb(p.raise).into();
        theme.button_secondary_hover = rgb(p.line).into();
        theme.button_secondary_active = rgb(p.edge).into();
        theme.button_secondary_foreground = rgb(p.text).into();
        theme.button_primary = rgb(p.blue).into();
        theme.button_primary_hover = Hsla::from(rgb(p.blue)).opacity(0.9);
        theme.button_primary_active = Hsla::from(rgb(p.blue)).opacity(0.8);
        theme.button_primary_foreground = rgb(p.on_blue).into();
        theme.button_danger = rgb(p.red_bg).into();
        theme.button_danger_hover = Hsla::from(rgb(p.red)).opacity(0.25);
        theme.button_danger_active = Hsla::from(rgb(p.red)).opacity(0.35);
        theme.button_danger_foreground = rgb(p.red).into();
        theme.switch = rgb(p.edge).into();
        theme.switch_thumb = rgb(p.panel).into();
        theme.scrollbar_thumb = rgb(p.edge).into();
        theme.scrollbar_thumb_hover = rgb(p.muted).into();
    });
}

#[cfg(test)]
mod tests {
    use super::{Palette, palette};

    fn luminance(color: u32) -> f64 {
        [(16, 0.2126), (8, 0.7152), (0, 0.0722)]
            .iter()
            .map(|(shift, weight)| {
                let c = f64::from(color >> shift & 0xff) / 255.;
                weight
                    * if c <= 0.04045 {
                        c / 12.92
                    } else {
                        ((c + 0.055) / 1.055).powf(2.4)
                    }
            })
            .sum()
    }

    fn contrast(a: u32, b: u32) -> f64 {
        let (a, b) = (luminance(a) + 0.05, luminance(b) + 0.05);
        a.max(b) / a.min(b)
    }

    #[test]
    fn text_meets_wcag_aa_in_both_themes() {
        for light in [false, true] {
            let p: &Palette = palette(light);
            let mut pairs = vec![
                (p.on_blue, p.blue),
                (p.blue, p.panel),
                (p.blue, p.selected),
                (p.amber, p.amber_bg),
                (p.red, p.red_bg),
                (p.red, p.panel),
                (p.text, p.amber_bg),
                (p.text, p.red_bg),
            ];
            for bg in [p.shell, p.panel, p.raise, p.selected] {
                pairs.extend([(p.text, bg), (p.muted, bg)]);
            }
            for color in p.series {
                pairs.extend([(color, p.panel), (color, p.amber_bg), (color, p.red_bg)]);
            }
            for (fg, bg) in pairs {
                let ratio = contrast(fg, bg);
                assert!(ratio >= 4.5, "{fg:06x} on {bg:06x}: {ratio:.2}");
            }
        }
    }
}
