//! Strict 11-color ASCII palette, typography constants, and Native Shell theme tokens.

use nsh_core::{LineHeight, Rgba, prelude::*};

pub const BG_WINDOW: Rgba = rgb(0x0d0d0d);
pub const BG_LOG: Rgba = rgb(0x0d0d0d);
pub const BG_MAIN: Rgba = rgb(0x141414);
pub const BG_SURFACE: Rgba = rgb(0x1a1a1a);
pub const BORDER: Rgba = rgb(0x3d373a);
pub const TEXT_PRIMARY: Rgba = rgb(0xc7c7d1);
pub const TEXT_SECONDARY: Rgba = rgb(0x909ebc);
pub const TEXT_MUTED: Rgba = rgb(0x8fa399);
pub const ACCENT: Rgba = rgb(0xd1ba47);
pub const SUCCESS: Rgba = rgb(0x6abf40);
pub const WARN: Rgba = rgb(0xbf8a40);
pub const ERROR: Rgba = rgb(0xeb4755);

pub const FONT_BYTES: &[u8] = include_bytes!("../../assets/JetBrainsMono-Regular.woff2");
pub const FONT_FAMILY: &str = "JetBrains Mono, Consolas, Lucida Console, monospace";

pub const FONT_SIZE: f32 = 13.0;
pub const LINE_HEIGHT_PT: f32 = 18.0;
pub const ROW_HEIGHT: f32 = 22.0;

pub fn line_height() -> LineHeight {
    LineHeight::Points(px(LINE_HEIGHT_PT))
}

/// Override every default `nsh_base` theme token so no system colors or rounded
/// corners leak into any component.
pub fn nsh_theme() -> nsh_base::Theme {
    const THEME_JSON: &str = r##"{
      "cssVars": {
        "theme": {
          "radius": "0px",
          "font-sans": "JetBrains Mono, Consolas, Lucida Console, monospace",
          "font-mono": "JetBrains Mono, Consolas, Lucida Console, monospace"
        },
        "light": {
          "background": "#0d0d0d",
          "foreground": "#c7c7d1",
          "card": "#141414",
          "card-foreground": "#c7c7d1",
          "popover": "#1a1a1a",
          "popover-foreground": "#c7c7d1",
          "primary": "#d1ba47",
          "primary-foreground": "#0d0d0d",
          "secondary": "#1a1a1a",
          "secondary-foreground": "#c7c7d1",
          "muted": "#1a1a1a",
          "muted-foreground": "#8fa399",
          "accent": "#1a1a1a",
          "accent-foreground": "#d1ba47",
          "destructive": "#eb4755",
          "border": "#3d373a",
          "input": "#3d373a",
          "ring": "#d1ba47"
        },
        "dark": {
          "background": "#0d0d0d",
          "foreground": "#c7c7d1",
          "card": "#141414",
          "card-foreground": "#c7c7d1",
          "popover": "#1a1a1a",
          "popover-foreground": "#c7c7d1",
          "primary": "#d1ba47",
          "primary-foreground": "#0d0d0d",
          "secondary": "#1a1a1a",
          "secondary-foreground": "#c7c7d1",
          "muted": "#1a1a1a",
          "muted-foreground": "#8fa399",
          "accent": "#1a1a1a",
          "accent-foreground": "#d1ba47",
          "destructive": "#eb4755",
          "border": "#3d373a",
          "input": "#3d373a",
          "ring": "#d1ba47"
        }
      }
    }"##;

    nsh_base::Theme::from_json(THEME_JSON).expect("built-in GUI theme JSON is valid")
}
