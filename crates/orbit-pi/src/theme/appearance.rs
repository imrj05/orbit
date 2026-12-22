//! Appearance preferences are separate from the palette currently being painted.

use std::{io, path::Path};

use gpui::{App, Global, Window, WindowAppearance};
use serde_json::{json, Value};

use super::{get, persist_path, Theme, ThemeId, ThemeMode};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum AppearanceMode {
    Light,
    Dark,
    #[default]
    System,
}

impl AppearanceMode {
    pub const ALL: [Self; 3] = [Self::Light, Self::Dark, Self::System];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
            Self::System => "system",
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum AccentColor {
    #[default]
    Default,
    Blue,
    Coral,
    Orange,
    Lime,
    Shu,
    Kaki,
    Sakura,
    Matcha,
    Asagi,
    Ruri,
    Fuji,
    Kogane,
    Ume,
    Gin,
}

impl AccentColor {
    pub const ALL: [Self; 15] = [
        Self::Default,
        Self::Blue,
        Self::Coral,
        Self::Orange,
        Self::Lime,
        Self::Shu,
        Self::Kaki,
        Self::Sakura,
        Self::Matcha,
        Self::Asagi,
        Self::Ruri,
        Self::Fuji,
        Self::Kogane,
        Self::Ume,
        Self::Gin,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Blue => "Blue",
            Self::Coral => "Coral",
            Self::Orange => "Orange",
            Self::Lime => "Lime",
            Self::Shu => "Shu",
            Self::Kaki => "Kaki",
            Self::Sakura => "Sakura",
            Self::Matcha => "Matcha",
            Self::Asagi => "Asagi",
            Self::Ruri => "Ruri",
            Self::Fuji => "Fuji",
            Self::Kogane => "Kogane",
            Self::Ume => "Ume",
            Self::Gin => "Gin",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Blue => "blue",
            Self::Coral => "coral",
            Self::Orange => "orange",
            Self::Lime => "lime",
            Self::Shu => "shu",
            Self::Kaki => "kaki",
            Self::Sakura => "sakura",
            Self::Matcha => "matcha",
            Self::Asagi => "asagi",
            Self::Ruri => "ruri",
            Self::Fuji => "fuji",
            Self::Kogane => "kogane",
            Self::Ume => "ume",
            Self::Gin => "gin",
        }
    }

    pub fn apply(self, mut theme: Theme) -> Theme {
        let value = match self {
            Self::Shu => Some(0xE8603C),
            Self::Kaki => Some(0xE58A4E),
            Self::Sakura => Some(0xE89BB0),
            Self::Matcha => Some(0x9DB86B),
            Self::Asagi => Some(0x4FB3B0),
            Self::Ruri => Some(0x5B8DEF),
            Self::Fuji => Some(0x9D8CE0),
            Self::Kogane => Some(0xE3B341),
            Self::Ume => Some(0xC2577E),
            Self::Gin => Some(0xC9C5BD),
            _ => None,
        };
        if let Some(value) = value {
            return with_accent(theme, gpui::rgb(value).into());
        }
        let id = match (self, theme.mode) {
            (Self::Default, _) => return theme,
            (Self::Blue, ThemeMode::Dark) => ThemeId::OrbitAzure,
            (Self::Blue, ThemeMode::Light) => ThemeId::OrbitAzureLight,
            (Self::Coral, _) => return coral(theme),
            (Self::Orange, ThemeMode::Dark) => ThemeId::Flexoki,
            (Self::Orange, ThemeMode::Light) => ThemeId::FlexokiLight,
            (Self::Lime, ThemeMode::Dark) => ThemeId::Operational,
            (Self::Lime, ThemeMode::Light) => ThemeId::OperationalLight,
            _ => unreachable!(),
        };
        let colors = Theme::for_id(id);
        theme.accent = colors.accent;
        theme.accent_hover = colors.accent_hover;
        theme.accent_pressed = colors.accent_pressed;
        theme.accent_fg = colors.accent_fg;
        theme.accent_text = colors.accent_text;
        theme.focus_ring = colors.focus_ring;
        theme.action = colors.action;
        theme.action_hover = colors.action_hover;
        theme.action_pressed = colors.action_pressed;
        theme.action_fg = colors.action_fg;
        theme.inline_code_bg = colors.inline_code_bg;
        theme
    }
}

/// The coral accent. These were the Orbit palettes' own interaction colours
/// until Orbit turned neutral; the accent keeps them for whoever chose it.
fn coral(mut theme: Theme) -> Theme {
    let [accent, hover, pressed, fg, text, focus, action, action_hover, action_pressed, action_fg] =
        match theme.mode {
            ThemeMode::Dark => [
                0xE2795B, 0xEC8B72, 0xD9634A, 0x17181C, 0xEE9A83, 0xF5F5F6, 0xF2F2F3, 0xFFFFFF,
                0xE0E0E3, 0x0E0E10,
            ],
            ThemeMode::Light => [
                0xB55035, 0xA8482B, 0x8F3A22, 0xFFFFFF, 0xA4462C, 0x111113, 0x111113, 0x2B2B2F,
                0x000000, 0xFFFFFF,
            ],
        }
        .map(|value| gpui::Hsla::from(gpui::rgb(value)));
    theme.accent = accent;
    theme.accent_hover = hover;
    theme.accent_pressed = pressed;
    theme.accent_fg = fg;
    theme.accent_text = text;
    theme.focus_ring = focus;
    theme.action = action;
    theme.action_hover = action_hover;
    theme.action_pressed = action_pressed;
    theme.action_fg = action_fg;
    theme.inline_code_bg = accent.opacity(0.10);
    theme
}

/// Every plane text can sit on, opaque: the surfaces, then the hover and press
/// washes painted over the canvas and over a raised plane (some palettes' washes
/// are translucent, and contrast is only defined for what is actually drawn).
pub(crate) fn text_planes(theme: &Theme) -> [gpui::Hsla; 8] {
    let raised = theme.surface_elevated;
    [
        theme.background,
        theme.surface,
        theme.surface_secondary,
        raised,
        over(theme.surface_hover, theme.background),
        over(theme.surface_active, theme.background),
        over(theme.surface_hover, raised),
        over(theme.surface_active, raised),
    ]
}

/// Recolour a theme's interaction roles from one base hue. The fill keeps the
/// requested colour; only the text role is lightened/darkened until it clears
/// AA on the palette's canvas and card surfaces. Shared by the named accent
/// choices and the wallpaper's extracted accent.
///
/// `surface_selected` is deliberately left alone. It is the selected-row
/// surface — the open session, the open file, a chosen menu entry — and the
/// palette defines it as a neutral step of its own ramp, never an accent tint:
/// an accent wash there spends the one rationed hue on every selected row and
/// puts muted ink on a fill no contrast test covers. The accent still reaches
/// the text-selection wash and inline code, which are content, not chrome.
pub(crate) fn with_accent(mut theme: Theme, base: gpui::Hsla) -> Theme {
    let mut ink = base;
    let surfaces = text_planes(&theme);
    while surfaces.iter().any(|surface| contrast(ink, *surface) < 4.5) {
        ink.l = match theme.mode {
            ThemeMode::Dark => (ink.l + 0.005).min(1.0),
            ThemeMode::Light => (ink.l - 0.005).max(0.0),
        };
        if ink.l == 0.0 || ink.l == 1.0 {
            break;
        }
    }
    // Move toward white at constant OKLCH hue, easing chroma near white.
    let rgb = gpui::Rgba::from(base);
    let [l, c, h, a] = csscolorparser::Color::new(rgb.r, rgb.g, rgb.b, rgb.a).to_oklcha();
    let lift = |t: f32| {
        let color = csscolorparser::Color::from_oklcha(l + (1. - l) * t, c * (1. - t), h, a);
        let [r, g, b, a] = color.to_rgba8();
        gpui::rgba(u32::from_be_bytes([r, g, b, a])).into()
    };
    let hover = lift(0.12);
    let pressed = lift(0.24);
    let foreground = gpui::rgb(0x000000).into();
    theme.accent = base;
    theme.accent_hover = hover;
    theme.accent_pressed = pressed;
    theme.accent_fg = foreground;
    theme.accent_text = ink;
    theme.focus_ring = ink;
    theme.action = base;
    theme.action_hover = hover;
    theme.action_pressed = pressed;
    theme.action_fg = foreground;
    theme.selection = accent_selection(&theme, base);
    theme.inline_code_bg = base.opacity(0.14);
    theme
}

/// Where a custom accent's text-selection wash starts, how much each step
/// adds, and the most it may cover.
const ACCENT_WASH_START: f32 = 0.14;
pub(crate) const ACCENT_WASH_STEP: f32 = 0.01;
pub(crate) const ACCENT_WASH_MAX: f32 = 0.5;

/// The text-selection wash for a custom accent: the accent at the lowest
/// opacity that is at least as visible on the canvas as the palette's own
/// selection (issue #204 — a fixed 14% read as no highlight at all), raised
/// only while selected ink keeps 7:1 and secondary ink 4.5:1 on top of it.
fn accent_selection(theme: &Theme, base: gpui::Hsla) -> gpui::Hsla {
    let canvas = theme.background;
    let target = contrast(over(theme.selection, canvas), canvas);
    let readable = |alpha: f32| {
        let wash = over(base.opacity(alpha), canvas);
        contrast(theme.selection_fg, wash) >= 7.0 && contrast(theme.text_secondary, wash) >= 4.5
    };
    let mut alpha = ACCENT_WASH_START;
    while alpha + ACCENT_WASH_STEP <= ACCENT_WASH_MAX
        && contrast(over(base.opacity(alpha), canvas), canvas) < target
        && readable(alpha + ACCENT_WASH_STEP)
    {
        alpha += ACCENT_WASH_STEP;
    }
    base.opacity(alpha)
}

/// `top`, at its own alpha, painted over an opaque `bottom`.
pub(crate) fn over(top: gpui::Hsla, bottom: gpui::Hsla) -> gpui::Hsla {
    let (fg, bg) = (gpui::Rgba::from(top), gpui::Rgba::from(bottom));
    let alpha = top.a;
    let mix = |f: f32, b: f32| f * alpha + b * (1. - alpha);
    gpui::Rgba {
        r: mix(fg.r, bg.r),
        g: mix(fg.g, bg.g),
        b: mix(fg.b, bg.b),
        a: 1.,
    }
    .into()
}

/// WCAG contrast for two opaque colors.
pub(crate) fn contrast(a: gpui::Hsla, b: gpui::Hsla) -> f32 {
    let luminance = |color: gpui::Hsla| {
        let color = gpui::Rgba::from(color);
        let linear = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppearancePrefs {
    pub mode: AppearanceMode,
    pub accent_color: AccentColor,
    /// The remembered palette for each appearance. Any palette of the
    /// matching appearance may fill a slot — Orbit, Flexoki and Operational
    /// are one catalog — and each slot is kept while the other changes.
    light_theme: ThemeId,
    dark_theme: ThemeId,
}

impl Global for AppearancePrefs {}

impl Default for AppearancePrefs {
    fn default() -> Self {
        Self {
            mode: AppearanceMode::System,
            accent_color: AccentColor::Default,
            light_theme: ThemeId::OrbitLight,
            dark_theme: ThemeId::Orbit,
        }
    }
}

impl AppearancePrefs {
    /// Read the previous plain theme ID as an explicit appearance choice.
    /// JSON fields are validated independently so one bad value doesn't discard
    /// the user's other selections.
    fn parse(raw: &str) -> Self {
        let mut prefs = Self::default();
        if let Some(id) = ThemeId::parse(raw) {
            prefs.mode = match id.appearance() {
                ThemeMode::Light => AppearanceMode::Light,
                ThemeMode::Dark => AppearanceMode::Dark,
            };
            prefs.store_theme(id.appearance(), id);
            return prefs;
        }
        let Ok(value) = serde_json::from_str::<Value>(raw) else {
            return prefs;
        };
        prefs.mode = match value["mode"].as_str() {
            Some("light") => AppearanceMode::Light,
            Some("dark") => AppearanceMode::Dark,
            _ => AppearanceMode::System,
        };
        prefs.accent_color = AccentColor::ALL
            .into_iter()
            .find(|color| Some(color.as_str()) == value["accent_color"].as_str())
            .unwrap_or_default();
        for (key, mode) in [
            ("light_theme", ThemeMode::Light),
            ("dark_theme", ThemeMode::Dark),
        ] {
            if let Some(id) = value[key].as_str().and_then(ThemeId::parse) {
                prefs.store_theme(mode, id);
            }
        }
        // Preferences written while Classic and Operational were separate
        // design systems kept the Operational choice in its own field and the
        // Classic palettes underneath. The window was painting Operational, so
        // that is what both slots become now that there is one catalog.
        if value["design_system"]
            .as_str()
            .is_some_and(|system| system.trim().eq_ignore_ascii_case("operational"))
        {
            prefs.light_theme = ThemeId::OperationalLight;
            prefs.dark_theme = ThemeId::Operational;
        }
        prefs
    }

    pub fn theme(self, mode: ThemeMode) -> ThemeId {
        match mode {
            ThemeMode::Light => self.light_theme,
            ThemeMode::Dark => self.dark_theme,
        }
    }

    fn store_theme(&mut self, mode: ThemeMode, id: ThemeId) {
        if id.appearance() != mode {
            return;
        }
        match mode {
            ThemeMode::Light => self.light_theme = id,
            ThemeMode::Dark => self.dark_theme = id,
        }
    }

    /// Select the palette remembered for `mode`. A palette of the other
    /// appearance is ignored, so a light palette never lands in the dark slot.
    pub fn set_theme(&mut self, mode: ThemeMode, id: ThemeId) {
        self.store_theme(mode, id);
    }

    /// The appearance [`Self::resolve`] paints for `system`.
    pub fn resolved_mode(self, system: WindowAppearance) -> ThemeMode {
        match self.mode {
            AppearanceMode::Light => ThemeMode::Light,
            AppearanceMode::Dark => ThemeMode::Dark,
            AppearanceMode::System => match system {
                WindowAppearance::Light | WindowAppearance::VibrantLight => ThemeMode::Light,
                WindowAppearance::Dark | WindowAppearance::VibrantDark => ThemeMode::Dark,
            },
        }
    }

    pub fn resolve(self, system: WindowAppearance) -> ThemeId {
        self.theme(self.resolved_mode(system))
    }

    pub fn apply(self, theme: Theme) -> Theme {
        self.accent_color.apply(theme)
    }

    pub(super) fn load() -> Self {
        match std::fs::read_to_string(persist_path()) {
            Ok(raw) => Self::parse(&raw),
            Err(error) => {
                if error.kind() != io::ErrorKind::NotFound {
                    eprintln!("Failed to load appearance preferences: {error}");
                }
                Self::default()
            }
        }
    }

    fn persist_to(self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(
            path,
            json!({
                "mode": self.mode.as_str(),
                "accent_color": self.accent_color.as_str(),
                "light_theme": self.light_theme.as_str(),
                "dark_theme": self.dark_theme.as_str(),
            })
            .to_string(),
        )
    }
}

/// Every palette of `mode` in [`ThemeId::ALL`] order: the set the settings
/// gallery offers for that appearance.
pub fn themes_for(mode: ThemeMode) -> impl Iterator<Item = ThemeId> {
    ThemeId::ALL
        .into_iter()
        .filter(move |id| id.appearance() == mode)
}

pub fn appearance_prefs(cx: &App) -> AppearancePrefs {
    *cx.global::<AppearancePrefs>()
}

/// Only user edits are persisted; OS changes must never overwrite the preference.
pub fn set_appearance_prefs(cx: &mut App, prefs: AppearancePrefs) -> io::Result<()> {
    if appearance_prefs(cx) == prefs {
        return Ok(());
    }
    prefs.persist_to(&persist_path())?;
    cx.set_global(prefs);
    // Notify even when editing the inactive palette or choosing a mode that
    // resolves to the same palette, so the settings controls stay in sync.
    let ui = get(cx).ui;
    super::rebuild_theme_with_ui(cx, ui);
    Ok(())
}

fn apply_system_appearance(cx: &mut App, system: WindowAppearance) {
    let id = appearance_prefs(cx).resolve(system);
    if get(cx).theme_id != id {
        let ui = get(cx).ui;
        super::rebuild_theme_for(cx, ui, system);
    }
}

pub fn watch_system_appearance(window: &Window, cx: &mut App) {
    apply_system_appearance(cx, window.appearance());
    // The subscription belongs to this window and ends when the window closes.
    window
        .observe_window_appearance(|window, cx| {
            apply_system_appearance(cx, window.appearance());
        })
        .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_custom_accent_never_tints_the_selected_row_surface() {
        for id in ThemeId::ALL {
            let palette = Theme::for_id(id);
            for base in [0xE8603C, 0x5B8DEF, 0x9DB86B, 0xC9C5BD] {
                let themed = with_accent(palette, gpui::rgb(base).into());
                assert_eq!(
                    themed.surface_selected, palette.surface_selected,
                    "{id:?}: selected rows keep the palette's neutral step"
                );
                assert_eq!(themed.accent, gpui::rgb(base).into());
                assert_ne!(
                    themed.selection, palette.selection,
                    "{id:?}: the text-selection wash still follows the accent"
                );
            }
        }
    }

    /// Issue #204: a custom accent painted the text selection as a fixed 14%
    /// wash, fainter than any palette's own. It is now raised until it is at
    /// least as visible as the palette's selection, unless selected or
    /// secondary ink would fall below its floor, or the wash reaches its cap,
    /// first.
    #[test]
    fn a_custom_accent_selection_is_as_visible_as_the_palettes() {
        let accents = [
            0xE8603C, 0xE58A4E, 0xE89BB0, 0x9DB86B, 0x4FB3B0, 0x5B8DEF, 0x9D8CE0, 0xE3B341,
            0xC2577E, 0xC9C5BD,
        ];
        for id in ThemeId::ALL {
            let palette = Theme::for_id(id);
            let own = contrast(palette.selection, palette.background);
            for base in accents {
                let themed = with_accent(palette, gpui::rgb(base).into());
                let wash = over(themed.selection, themed.background);
                assert!(
                    contrast(themed.selection_fg, wash) >= 7.0,
                    "{id:?} {base:06X}: selected text on the accent wash"
                );
                assert!(
                    contrast(themed.text_secondary, wash) >= 4.5,
                    "{id:?} {base:06X}: secondary text on the accent wash"
                );
                let seen = contrast(wash, themed.background);
                let stronger = over(
                    themed.selection.opacity(themed.selection.a + ACCENT_WASH_STEP),
                    themed.background,
                );
                assert!(
                    seen >= own - 0.01
                        // A very light accent on a light canvas (gold on
                        // paper) stops at the cap rather than flood the text.
                        || themed.selection.a + ACCENT_WASH_STEP > ACCENT_WASH_MAX
                        || contrast(themed.selection_fg, stronger) < 7.0
                        || contrast(themed.text_secondary, stronger) < 4.5,
                    "{id:?} {base:06X}: accent wash {seen:.2}:1 is fainter than the palette's {own:.2}:1"
                );
            }
        }
    }

    #[test]
    fn new_preferences_follow_system() {
        let prefs = AppearancePrefs::default();
        assert_eq!(prefs.mode, AppearanceMode::System);
        assert_eq!(prefs.theme(ThemeMode::Dark), ThemeId::Orbit);
        assert_eq!(prefs.theme(ThemeMode::Light), ThemeId::OrbitLight);
    }

    #[test]
    fn operational_is_an_ordinary_palette_in_one_catalog() {
        let mut prefs = AppearancePrefs {
            mode: AppearanceMode::Dark,
            light_theme: ThemeId::OrbitPaper,
            ..AppearancePrefs::default()
        };
        prefs.set_theme(ThemeMode::Dark, ThemeId::Operational);
        assert_eq!(prefs.resolve(WindowAppearance::Light), ThemeId::Operational);
        assert_eq!(
            prefs.theme(ThemeMode::Light),
            ThemeId::OrbitPaper,
            "choosing the dark slot leaves the light choice alone"
        );
        prefs.set_theme(ThemeMode::Light, ThemeId::OperationalLight);
        prefs.set_theme(ThemeMode::Dark, ThemeId::Flexoki);
        assert_eq!(prefs.theme(ThemeMode::Light), ThemeId::OperationalLight);
        assert_eq!(prefs.theme(ThemeMode::Dark), ThemeId::Flexoki);
        // A palette of the wrong appearance never fills a slot.
        prefs.set_theme(ThemeMode::Dark, ThemeId::OperationalLight);
        assert_eq!(prefs.theme(ThemeMode::Dark), ThemeId::Flexoki);
    }

    #[test]
    fn operational_palettes_round_trip_on_disk() {
        let raw =
            r#"{"mode":"light","light_theme":"operational-light","dark_theme":"operational"}"#;
        let prefs = AppearancePrefs::parse(raw);
        assert_eq!(prefs.theme(ThemeMode::Light), ThemeId::OperationalLight);
        assert_eq!(prefs.theme(ThemeMode::Dark), ThemeId::Operational);
        assert_eq!(
            prefs.resolve(WindowAppearance::Dark),
            ThemeId::OperationalLight
        );
    }

    #[test]
    fn legacy_operational_design_system_migrates_to_its_palettes() {
        // Written while Operational was a separate design system: the Classic
        // slots held other palettes, and the window painted Operational.
        let json = r#"{"mode":"light","design_system":"operational","light_theme":"orbit-paper","dark_theme":"orbit-cobalt"}"#;
        let prefs = AppearancePrefs::parse(json);
        assert_eq!(prefs.mode, AppearanceMode::Light);
        assert_eq!(
            prefs.resolve(WindowAppearance::Light),
            ThemeId::OperationalLight,
            "what was on screen stays on screen"
        );
        assert_eq!(prefs.theme(ThemeMode::Dark), ThemeId::Operational);
        // A legacy Classic system keeps its stored palettes.
        let classic = AppearancePrefs::parse(
            r#"{"design_system":"classic","light_theme":"orbit-paper","dark_theme":"orbit-cobalt"}"#,
        );
        assert_eq!(classic.theme(ThemeMode::Light), ThemeId::OrbitPaper);
        assert_eq!(classic.theme(ThemeMode::Dark), ThemeId::OrbitCobalt);
    }

    #[test]
    fn legacy_operational_theme_key_selects_the_palette() {
        let prefs = AppearancePrefs::parse("operational-light");
        assert_eq!(prefs.mode, AppearanceMode::Light);
        assert_eq!(
            prefs.resolve(WindowAppearance::Light),
            ThemeId::OperationalLight
        );
        assert_eq!(prefs.theme(ThemeMode::Dark), ThemeId::Orbit);
    }

    #[test]
    fn resolved_mode_follows_the_preference_then_the_system() {
        let system = AppearancePrefs::default();
        assert_eq!(
            system.resolved_mode(WindowAppearance::VibrantDark),
            ThemeMode::Dark
        );
        assert_eq!(
            system.resolved_mode(WindowAppearance::Light),
            ThemeMode::Light
        );
        let light = AppearancePrefs {
            mode: AppearanceMode::Light,
            ..AppearancePrefs::default()
        };
        assert_eq!(
            light.resolved_mode(WindowAppearance::Dark),
            ThemeMode::Light
        );
    }

    #[test]
    fn legacy_dark_theme_preserves_explicit_choice() {
        assert_eq!(
            AppearancePrefs::parse("flexoki\n"),
            AppearancePrefs {
                mode: AppearanceMode::Dark,
                dark_theme: ThemeId::Flexoki,
                ..AppearancePrefs::default()
            }
        );
    }

    #[test]
    fn legacy_light_alias_preserves_explicit_choice() {
        assert_eq!(
            AppearancePrefs::parse("one-light"),
            AppearancePrefs {
                mode: AppearanceMode::Light,
                light_theme: ThemeId::OrbitLight,
                ..AppearancePrefs::default()
            }
        );
    }

    #[test]
    fn system_resolves_normal_and_vibrant_appearances() {
        let prefs = AppearancePrefs {
            dark_theme: ThemeId::Flexoki,
            ..AppearancePrefs::default()
        };
        for (system, expected) in [
            (WindowAppearance::Light, ThemeId::OrbitLight),
            (WindowAppearance::VibrantLight, ThemeId::OrbitLight),
            (WindowAppearance::Dark, ThemeId::Flexoki),
            (WindowAppearance::VibrantDark, ThemeId::Flexoki),
        ] {
            assert_eq!(prefs.resolve(system), expected);
        }
    }

    #[test]
    fn explicit_modes_ignore_system() {
        for (mode, expected) in [
            (AppearanceMode::Light, ThemeId::OrbitLight),
            (AppearanceMode::Dark, ThemeId::Flexoki),
        ] {
            let prefs = AppearancePrefs {
                mode,
                dark_theme: ThemeId::Flexoki,
                ..AppearancePrefs::default()
            };
            for system in [WindowAppearance::Light, WindowAppearance::Dark] {
                assert_eq!(prefs.resolve(system), expected);
            }
        }
    }

    #[test]
    fn inactive_theme_edit_does_not_change_resolved_palette() {
        let mut prefs = AppearancePrefs {
            mode: AppearanceMode::Light,
            ..AppearancePrefs::default()
        };
        prefs.set_theme(ThemeMode::Dark, ThemeId::OrbitDarker);
        assert_eq!(
            prefs.resolve(WindowAppearance::Dark),
            ThemeId::OrbitLight
        );
        prefs.mode = AppearanceMode::Dark;
        assert_eq!(prefs.resolve(WindowAppearance::Light), ThemeId::OrbitDarker);
    }

    #[test]
    fn invalid_fields_fall_back_independently() {
        let prefs = AppearancePrefs::parse(
            r#"{"mode":"unknown","light_theme":"nord","dark_theme":"flexoki"}"#,
        );
        assert_eq!(
            prefs,
            AppearancePrefs {
                dark_theme: ThemeId::Flexoki,
                ..AppearancePrefs::default()
            }
        );
        assert_eq!(
            AppearancePrefs::parse("broken JSON"),
            AppearancePrefs::default()
        );
        assert_eq!(
            AppearancePrefs::parse(r#"{"dark_theme":"orbit-light"}"#),
            AppearancePrefs::default()
        );
    }

    #[test]
    fn preferences_round_trip_on_disk() {
        let dir = std::env::temp_dir().join(format!("orbit-appearance-{}", std::process::id()));
        let path = dir.join("prefs/theme");
        for mode in AppearanceMode::ALL {
            let prefs = AppearancePrefs {
                mode,
                accent_color: AccentColor::Coral,
                dark_theme: ThemeId::OrbitCobalt,
                ..AppearancePrefs::default()
            };
            prefs.persist_to(&path).unwrap();
            assert_eq!(
                AppearancePrefs::parse(&std::fs::read_to_string(&path).unwrap()),
                prefs
            );
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn accent_choices_round_trip_and_apply_in_both_modes() {
        for color in AccentColor::ALL {
            let prefs = AppearancePrefs {
                accent_color: color,
                ..AppearancePrefs::default()
            };
            let raw = json!({"accent_color": color.as_str()}).to_string();
            assert_eq!(AppearancePrefs::parse(&raw).accent_color, color);
            for id in [ThemeId::OrbitAzure, ThemeId::OrbitAzureLight] {
                let base = Theme::for_id(id);
                let applied = prefs.apply(base);
                assert_eq!(applied.theme_id, id);
                assert_eq!(applied.background, base.background);
                if color == AccentColor::Default {
                    assert_eq!(applied.accent, base.accent);
                }
            }
        }
        assert_eq!(
            AppearancePrefs::parse(r#"{"accent_color":"invalid"}"#).accent_color,
            AccentColor::Default
        );
    }

    /// Coral used to borrow the Orbit palettes' colours. Orbit is neutral now,
    /// so the accent has to carry its own.
    #[test]
    fn coral_keeps_its_colours_on_the_neutral_palettes() {
        for (id, accent, text, action) in [
            (ThemeId::Orbit, 0xE2795B, 0xEE9A83, 0xF2F2F3),
            (ThemeId::OrbitLight, 0xB55035, 0xA4462C, 0x111113),
        ] {
            let theme = AccentColor::Coral.apply(Theme::for_id(id));
            assert_eq!(theme.accent, gpui::Hsla::from(gpui::rgb(accent)), "{id:?}");
            assert_eq!(theme.accent_text, gpui::Hsla::from(gpui::rgb(text)), "{id:?}");
            assert_eq!(theme.action, gpui::Hsla::from(gpui::rgb(action)), "{id:?}");
            assert_ne!(theme.accent, Theme::for_id(id).accent, "{id:?}: not grey");
        }
    }

    #[test]
    fn named_accents_keep_requested_bases_and_contrast_on_all_palettes() {
        for (color, value) in [
            (AccentColor::Shu, 0xE8603C),
            (AccentColor::Kaki, 0xE58A4E),
            (AccentColor::Sakura, 0xE89BB0),
            (AccentColor::Matcha, 0x9DB86B),
            (AccentColor::Asagi, 0x4FB3B0),
            (AccentColor::Ruri, 0x5B8DEF),
            (AccentColor::Fuji, 0x9D8CE0),
            (AccentColor::Kogane, 0xE3B341),
            (AccentColor::Ume, 0xC2577E),
            (AccentColor::Gin, 0xC9C5BD),
        ] {
            for id in ThemeId::ALL {
                let base = Theme::for_id(id);
                let theme = color.apply(base);
                assert_eq!(theme.accent, gpui::Hsla::from(gpui::rgb(value)));
                for surface in text_planes(&theme) {
                    assert!(
                        contrast(theme.accent_text, surface) >= 4.5,
                        "{color:?} {id:?}: {}",
                        contrast(theme.accent_text, surface)
                    );
                }
                let step = |fill| contrast(theme.action_fg, fill);
                assert!(step(theme.action_hover) > step(theme.action), "{color:?} {id:?}");
                assert!(step(theme.action_pressed) > step(theme.action_hover), "{color:?} {id:?}");
                for fill in [theme.action, theme.action_hover, theme.action_pressed] {
                    assert!(
                        contrast(theme.action_fg, fill) >= 4.5,
                        "{color:?} {id:?} action: {}",
                        contrast(theme.action_fg, fill)
                    );
                }
                assert_eq!(theme.success, base.success);
                assert_eq!(theme.error, base.error);
                assert_eq!(theme.info, base.info);
            }
        }
    }

    #[test]
    fn persistence_errors_are_returned() {
        let dir =
            std::env::temp_dir().join(format!("orbit-appearance-error-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(AppearancePrefs::default().persist_to(&dir).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[gpui::test]
    fn explicit_mode_ignores_live_system_changes(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let prefs = AppearancePrefs {
                mode: AppearanceMode::Dark,
                dark_theme: ThemeId::Flexoki,
                ..AppearancePrefs::default()
            };
            cx.set_global(prefs);
            cx.set_global(Theme::for_id(ThemeId::Flexoki));
            apply_system_appearance(cx, WindowAppearance::Light);
            assert_eq!(get(cx).theme_id, ThemeId::Flexoki);
            assert_eq!(appearance_prefs(cx), prefs);
        });
    }

    #[test]
    fn gallery_choices_partition_the_catalog() {
        let light: Vec<_> = themes_for(ThemeMode::Light).collect();
        let dark: Vec<_> = themes_for(ThemeMode::Dark).collect();
        assert_eq!(
            light,
            vec![
                ThemeId::OrbitLight,
                ThemeId::OrbitAzureLight,
                ThemeId::OrbitPaper,
                ThemeId::OrbitContrast,
                ThemeId::FlexokiLight,
                ThemeId::OperationalLight,
            ]
        );
        assert_eq!(
            dark,
            vec![
                ThemeId::Orbit,
                ThemeId::OrbitDarker,
                ThemeId::OrbitCarbon,
                ThemeId::OrbitCobalt,
                ThemeId::OrbitAzure,
                ThemeId::Flexoki,
                ThemeId::OrbitOnyx,
                ThemeId::Operational,
            ]
        );
        assert_eq!(light.len() + dark.len(), ThemeId::ALL.len());
        assert!(dark.iter().all(|id| id.appearance() == ThemeMode::Dark));
    }

    #[test]
    fn every_theme_round_trips_through_its_key() {
        for id in ThemeId::ALL {
            assert_eq!(ThemeId::parse(id.as_str()), Some(id));
        }
    }

    #[test]
    fn retired_theme_keys_still_load() {
        assert_eq!(ThemeId::parse("dracula"), Some(ThemeId::Orbit));
        assert_eq!(ThemeId::parse("nord"), Some(ThemeId::Orbit));
        assert_eq!(ThemeId::parse("one-light"), Some(ThemeId::OrbitLight));
        assert_eq!(ThemeId::parse("gruvbox-light"), Some(ThemeId::OrbitLight));
    }

    #[gpui::test]
    fn system_changes_apply_live_and_preserve_ui_preferences(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let prefs = AppearancePrefs {
                accent_color: AccentColor::Coral,
                dark_theme: ThemeId::Flexoki,
                ..AppearancePrefs::default()
            };
            cx.set_global(prefs);
            let ui = super::super::UiPrefs {
                motion: crate::theme::MotionPreference::Reduced,
                ..super::super::UiPrefs::default()
            };
            cx.set_global(Theme::for_id(ThemeId::Flexoki).with_ui(ui));
            apply_system_appearance(cx, WindowAppearance::Light);
            assert_eq!(get(cx).theme_id, ThemeId::OrbitLight);
            assert_eq!(get(cx).accent, gpui::Hsla::from(gpui::rgb(0xB55035)));
            assert_eq!(get(cx).ui, ui);
            apply_system_appearance(cx, WindowAppearance::Dark);
            assert_eq!(get(cx).theme_id, ThemeId::Flexoki);
            assert_eq!(get(cx).accent, gpui::Hsla::from(gpui::rgb(0xE2795B)));
            assert_eq!(appearance_prefs(cx), prefs);
        });
    }
}
