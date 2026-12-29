//! Follows the currently installed Omarchy theme.
//!
//! Omarchy stages the active theme at
//! `~/.local/state/omarchy/current/theme/colors.toml`.
//! We parse that file, map its palette onto egui visuals and the app's
//! status colours, and re-read it when it changes so switching themes while
//! Compare is open retints it too.

use eframe::egui::style::{Selection, WidgetVisuals};
use eframe::egui::{self, Color32, CornerRadius, Stroke, Visuals};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

/// How often the theme file is checked for a change.
const POLL_INTERVAL: Duration = Duration::from_millis(750);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub light: bool,
    pub background: Color32,
    pub dark_background: Color32,
    pub darker_background: Color32,
    pub lighter_background: Color32,
    pub foreground: Color32,
    pub dark_foreground: Color32,
    pub light_foreground: Color32,
    pub bright_foreground: Color32,
    pub accent: Color32,
    pub selection: Color32,
    pub muted: Color32,
    pub red: Color32,
    pub yellow: Color32,
    pub orange: Color32,
    pub green: Color32,
    pub cyan: Color32,
    pub blue: Color32,
    pub magenta: Color32,
    pub brown: Color32,
}

impl Theme {
    /// Used when Compare runs outside Omarchy, or the theme file is unreadable.
    /// Keeps the app's original dark look.
    pub const fn fallback_dark() -> Self {
        Self {
            light: false,
            background: Color32::from_rgb(27, 27, 27),
            dark_background: Color32::from_rgb(20, 20, 20),
            darker_background: Color32::from_rgb(12, 12, 12),
            lighter_background: Color32::from_rgb(45, 45, 45),
            foreground: Color32::from_rgb(235, 235, 235),
            dark_foreground: Color32::from_rgb(120, 120, 120),
            light_foreground: Color32::from_rgb(200, 200, 200),
            bright_foreground: Color32::WHITE,
            accent: Color32::from_rgb(90, 170, 255),
            selection: Color32::from_rgb(0, 92, 128),
            muted: Color32::from_rgb(142, 142, 142),
            red: Color32::from_rgb(229, 67, 80),
            yellow: Color32::from_rgb(224, 160, 64),
            orange: Color32::from_rgb(224, 135, 92),
            green: Color32::from_rgb(169, 182, 101),
            cyan: Color32::from_rgb(137, 180, 130),
            blue: Color32::from_rgb(90, 170, 255),
            magenta: Color32::from_rgb(151, 97, 228),
            brown: Color32::from_rgb(112, 67, 46),
        }
    }

    pub const fn fallback_light() -> Self {
        Self {
            light: true,
            background: Color32::from_rgb(248, 248, 248),
            dark_background: Color32::from_rgb(236, 236, 236),
            darker_background: Color32::from_rgb(220, 220, 220),
            lighter_background: Color32::from_rgb(226, 226, 226),
            foreground: Color32::from_rgb(40, 40, 40),
            dark_foreground: Color32::from_rgb(150, 150, 150),
            light_foreground: Color32::from_rgb(90, 90, 90),
            bright_foreground: Color32::from_rgb(0, 0, 0),
            accent: Color32::from_rgb(30, 102, 245),
            selection: Color32::from_rgb(204, 208, 218),
            muted: Color32::from_rgb(130, 130, 130),
            red: Color32::from_rgb(210, 15, 57),
            yellow: Color32::from_rgb(223, 142, 29),
            orange: Color32::from_rgb(216, 78, 43),
            green: Color32::from_rgb(64, 160, 43),
            cyan: Color32::from_rgb(23, 146, 153),
            blue: Color32::from_rgb(30, 102, 245),
            magenta: Color32::from_rgb(234, 118, 203),
            brown: Color32::from_rgb(108, 39, 21),
        }
    }

    /// "Newer or different" status colour.
    pub fn status_red(&self) -> Color32 {
        self.red
    }

    /// "Orphan" status colour.
    pub fn status_purple(&self) -> Color32 {
        self.magenta
    }

    /// "Unknown or older" / loading status colour. A mid-tone blended from
    /// the theme's text and background stays readable in every theme.
    pub fn status_gray(&self) -> Color32 {
        blend(self.foreground, self.background, 0.45)
    }

    /// "Same" (and regular scanned folder names).
    pub fn same(&self) -> Color32 {
        self.foreground
    }

    /// Row background for important text differences.
    pub fn diff_bg(&self) -> Color32 {
        blend(self.background, self.red, 0.32)
    }

    /// Row background for unimportant text differences.
    pub fn unimportant_bg(&self) -> Color32 {
        blend(self.background, self.blue, 0.22)
    }

    /// Byte background for differing bytes in Hex Compare.
    pub fn hex_diff_bg(&self) -> Color32 {
        blend(self.background, self.red, 0.40)
    }

    fn separator(&self) -> Color32 {
        blend(self.lighter_background, self.foreground, 0.18)
    }

    fn hover_fill(&self) -> Color32 {
        blend(self.lighter_background, self.accent, 0.30)
    }

    fn active_fill(&self) -> Color32 {
        blend(self.lighter_background, self.accent, 0.50)
    }

    pub fn visuals(&self) -> Visuals {
        let mut v = if self.light {
            Visuals::light()
        } else {
            Visuals::dark()
        };
        v.dark_mode = !self.light;
        v.override_text_color = None;

        let fg = self.foreground;
        let sep = self.separator();
        let strong = self.bright_foreground;

        v.widgets.noninteractive = WidgetVisuals {
            bg_fill: self.background,
            weak_bg_fill: self.background,
            bg_stroke: Stroke::new(1.0_f32, sep),
            fg_stroke: Stroke::new(1.0_f32, fg),
            corner_radius: CornerRadius::same(2),
            expansion: 0.0,
        };
        v.widgets.inactive = WidgetVisuals {
            bg_fill: self.lighter_background,
            weak_bg_fill: self.lighter_background,
            bg_stroke: Stroke::new(1.0_f32, sep),
            fg_stroke: Stroke::new(1.0_f32, fg),
            corner_radius: CornerRadius::same(2),
            expansion: 0.0,
        };
        v.widgets.hovered = WidgetVisuals {
            bg_fill: self.hover_fill(),
            weak_bg_fill: self.hover_fill(),
            bg_stroke: Stroke::new(1.0_f32, self.accent),
            fg_stroke: Stroke::new(1.5_f32, strong),
            corner_radius: CornerRadius::same(3),
            expansion: 1.0,
        };
        v.widgets.active = WidgetVisuals {
            bg_fill: self.active_fill(),
            weak_bg_fill: self.active_fill(),
            bg_stroke: Stroke::new(1.0_f32, self.accent),
            fg_stroke: Stroke::new(2.0_f32, strong),
            corner_radius: CornerRadius::same(2),
            expansion: 1.0,
        };
        v.widgets.open = WidgetVisuals {
            bg_fill: self.dark_background,
            weak_bg_fill: self.lighter_background,
            bg_stroke: Stroke::new(1.0_f32, sep),
            fg_stroke: Stroke::new(1.0_f32, fg),
            corner_radius: CornerRadius::same(2),
            expansion: 0.0,
        };

        v.selection = Selection {
            bg_fill: self.selection,
            // Selected labels use this as their text colour; focused text
            // fields use it as the frame border.
            stroke: Stroke::new(1.0_f32, fg),
        };

        v.hyperlink_color = self.accent;
        v.faint_bg_color = self.lighter_background;
        // Text fields: darker than the panel in dark themes, the content
        // colour itself in light themes (as Omarchy's Qt colours do).
        v.extreme_bg_color = if self.light {
            self.background
        } else {
            self.darker_background
        };
        v.code_bg_color = self.lighter_background;
        v.warn_fg_color = self.yellow;
        v.error_fg_color = self.red;

        v.window_fill = self.dark_background;
        v.window_stroke = Stroke::new(1.0_f32, sep);
        v.panel_fill = self.background;
        v
    }
}

/// Linear blend from `a` (t=0) to `b` (t=1).
pub fn blend(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| -> u8 {
        (x as f32 + (y as f32 - x as f32) * t).round().clamp(0.0, 255.0) as u8
    };
    Color32::from_rgb(mix(a.r(), b.r()), mix(a.g(), b.g()), mix(a.b(), b.b()))
}

static CURRENT: OnceLock<RwLock<Theme>> = OnceLock::new();

fn current_lock() -> &'static RwLock<Theme> {
    CURRENT.get_or_init(|| RwLock::new(Theme::fallback_dark()))
}

pub fn current() -> Theme {
    *current_lock()
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn set_current(theme: Theme) {
    *current_lock()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = theme;
}

pub fn red() -> Color32 {
    current().status_red()
}

pub fn purple() -> Color32 {
    current().status_purple()
}

pub fn gray() -> Color32 {
    current().status_gray()
}

pub fn same() -> Color32 {
    current().same()
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

/// The active Omarchy theme's `colors.toml`, if Omarchy staged one.
pub fn colors_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("COMPARE_THEME_COLORS").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(path));
    }

    let mut candidates = Vec::new();
    if let Some(home) = home_dir() {
        candidates.push(home.join(".local/state/omarchy/current/theme/colors.toml"));
    }
    if let Some(state) = std::env::var_os("XDG_STATE_HOME").filter(|s| !s.is_empty()) {
        candidates.push(PathBuf::from(state).join("omarchy/current/theme/colors.toml"));
    }
    candidates
        .iter()
        .find(|p| p.is_file())
        .or_else(|| candidates.first())
        .cloned()
}

fn read_colors() -> Option<String> {
    let path = colors_path()?;
    std::fs::read_to_string(path).ok()
}

fn parse_hex(value: &str) -> Option<Color32> {
    let hex = value.trim().trim_matches('"').trim_matches('\'');
    let hex = hex.strip_prefix('#').unwrap_or(hex);
    if hex.len() != 6 || !hex.is_ascii() {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some(Color32::from_rgb(r, g, b))
}

fn parse_value(raw: &str) -> &str {
    let raw = raw.trim();
    if let Some(rest) = raw.strip_prefix('"') {
        return rest.split('"').next().unwrap_or("");
    }
    if let Some(rest) = raw.strip_prefix('\'') {
        return rest.split('\'').next().unwrap_or("");
    }
    raw.split('#').next().unwrap_or("").trim()
}

/// Parse Omarchy's `colors.toml`. Returns None if it is not a usable theme
/// (no colours at all).
pub fn parse_colors(text: &str) -> Option<Theme> {
    let mut values: HashMap<String, String> = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, raw)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = parse_value(raw);
        if !key.is_empty() && !value.is_empty() {
            values.insert(key, value.to_string());
        }
    }

    let get_color = |key: &str| values.get(key).and_then(|v| parse_hex(v));
    if !values.keys().any(|k| get_color(k).is_some()) {
        return None;
    }

    let light = values
        .get("mode")
        .map(|m| m.eq_ignore_ascii_case("light"))
        .unwrap_or(false);
    let mut theme = if light {
        Theme::fallback_light()
    } else {
        Theme::fallback_dark()
    };
    theme.light = light;

    let pick = |key: &str, slot: &mut Color32| {
        if let Some(c) = values.get(key).and_then(|v| parse_hex(v)) {
            *slot = c;
        }
    };
    pick("background", &mut theme.background);
    pick("dark_background", &mut theme.dark_background);
    pick("darker_background", &mut theme.darker_background);
    pick("lighter_background", &mut theme.lighter_background);
    pick("foreground", &mut theme.foreground);
    pick("dark_foreground", &mut theme.dark_foreground);
    pick("light_foreground", &mut theme.light_foreground);
    pick("bright_foreground", &mut theme.bright_foreground);
    pick("accent", &mut theme.accent);
    pick("selection", &mut theme.selection);
    pick("muted", &mut theme.muted);
    pick("red", &mut theme.red);
    pick("yellow", &mut theme.yellow);
    pick("orange", &mut theme.orange);
    pick("green", &mut theme.green);
    pick("cyan", &mut theme.cyan);
    pick("blue", &mut theme.blue);
    pick("magenta", &mut theme.magenta);
    pick("brown", &mut theme.brown);

    // Bright variants refine the semantic accents when present.
    pick("bright_red", &mut theme.red);
    pick("bright_yellow", &mut theme.yellow);
    pick("bright_green", &mut theme.green);
    pick("bright_cyan", &mut theme.cyan);
    pick("bright_blue", &mut theme.blue);
    pick("bright_magenta", &mut theme.magenta);

    Some(theme)
}

struct Watch {
    last_check: Instant,
    last_text: Option<String>,
    last_path: Option<PathBuf>,
}

static WATCH: OnceLock<Mutex<Watch>> = OnceLock::new();

fn watch_lock() -> &'static Mutex<Watch> {
    WATCH.get_or_init(|| {
        Mutex::new(Watch {
            last_check: Instant::now() - POLL_INTERVAL,
            last_text: None,
            last_path: None,
        })
    })
}

fn apply(ctx: &egui::Context, theme: Theme) {
    // Both style slots: egui swaps styles when the desktop's light/dark
    // preference changes, and Compare must stay on the Omarchy palette.
    ctx.all_styles_mut(|style| {
        style.visuals = theme.visuals();
    });
}

/// Load the active theme and install its visuals. Call once at startup,
/// after the app's own text styles are set.
pub fn init(ctx: &egui::Context) {
    let path = colors_path();
    let text = read_colors();
    let theme = text
        .as_deref()
        .and_then(parse_colors)
        .unwrap_or_else(Theme::fallback_dark);
    set_current(theme);
    apply(ctx, theme);

    let mut watch = watch_lock()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    watch.last_path = path;
    watch.last_text = text;
    watch.last_check = Instant::now();
}

/// Poll the active theme file occasionally and retint when it changes.
pub fn sync(ctx: &egui::Context) {
    let path = colors_path();
    let Some(path) = path else {
        return;
    };
    // No staged theme to follow (outside Omarchy): don't wake the UI for it.
    if !path.is_file() && std::env::var_os("COMPARE_THEME_COLORS").is_none() {
        return;
    }

    let mut watch = watch_lock()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if watch.last_check.elapsed() < POLL_INTERVAL {
        // Keep waking up so a theme switch is picked up while idle.
        ctx.request_repaint_after(POLL_INTERVAL);
        return;
    }
    watch.last_check = Instant::now();

    let text = std::fs::read_to_string(&path).ok();
    let path_changed = watch.last_path.as_deref() != Some(path.as_path());
    if !path_changed && text == watch.last_text {
        ctx.request_repaint_after(POLL_INTERVAL);
        return;
    }

    watch.last_path = Some(path);
    watch.last_text = text.clone();
    let theme = text
        .as_deref()
        .and_then(parse_colors)
        .unwrap_or_else(Theme::fallback_dark);
    set_current(theme);
    apply(ctx, theme);
    ctx.request_repaint_after(POLL_INTERVAL);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_omarchy_gruvbox_palette() {
        let t = parse_colors(
            r##"
mode = "dark"
accent = "#7daea3"
selection = "#504945"
background = "#282828"
foreground = "#d4be98"
red = "#ea6962"
magenta = "#d3869b"
"##,
        )
        .expect("theme");
        assert!(!t.light);
        assert_eq!(t.background, Color32::from_rgb(0x28, 0x28, 0x28));
        assert_eq!(t.foreground, Color32::from_rgb(0xd4, 0xbe, 0x98));
        assert_eq!(t.accent, Color32::from_rgb(0x7d, 0xae, 0xa3));
        assert_eq!(t.selection, Color32::from_rgb(0x50, 0x49, 0x45));
        assert_eq!(t.status_red(), Color32::from_rgb(0xea, 0x69, 0x62));
        assert_eq!(t.status_purple(), Color32::from_rgb(0xd3, 0x86, 0x9b));
    }

    #[test]
    fn parses_light_mode() {
        let t = parse_colors(
            r##"
mode = "light"
background = "#eff1f5"
foreground = "#4c4f69"
"##,
        )
        .expect("theme");
        assert!(t.light);
        assert!(!t.visuals().dark_mode);
        assert_eq!(t.background, Color32::from_rgb(0xef, 0xf1, 0xf5));
        // Missing keys fall back to a light palette, not the dark one.
        assert_eq!(t.foreground, Color32::from_rgb(0x4c, 0x4f, 0x69));
    }

    #[test]
    fn rejects_empty_or_uncoloured_files() {
        assert!(parse_colors("").is_none());
        assert!(parse_colors("mode = \"dark\"\n").is_none());
    }
}
