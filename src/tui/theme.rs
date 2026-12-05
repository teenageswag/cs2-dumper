//! Visual design tokens & reusable Ratatui styles for `cs2-sdk`.

use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::{Block, BorderType, Borders};

/// Brand gold (#FBAC18 — matches cs2-sdk.com and the application icon).
pub const GOLD: Color = Color::Rgb(251, 172, 24);
pub const GOLD_DIM: Color = Color::Rgb(176, 122, 24);
pub const SURFACE: Color = Color::Rgb(18, 20, 25);
pub const SURFACE_ALT: Color = Color::Rgb(26, 29, 36);
pub const BORDER: Color = Color::Rgb(58, 63, 75);
pub const TEXT: Color = Color::Rgb(236, 239, 244);
pub const TEXT_SOFT: Color = Color::Rgb(185, 192, 206);
pub const TEXT_MUTED: Color = Color::Rgb(120, 128, 145);
pub const GREEN: Color = Color::Rgb(118, 214, 139);
pub const YELLOW: Color = Color::Rgb(245, 208, 97);
pub const RED: Color = Color::Rgb(238, 108, 108);
pub const CYAN: Color = Color::Rgb(115, 204, 232);

pub const SPINNER_FRAMES: &[&str] = &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

pub fn base_bg() -> Style {
    Style::default().bg(SURFACE).fg(TEXT)
}

pub fn title_style() -> Style {
    Style::default().fg(GOLD).add_modifier(Modifier::BOLD)
}

pub fn muted() -> Style {
    Style::default().fg(TEXT_MUTED)
}

pub fn soft() -> Style {
    Style::default().fg(TEXT_SOFT)
}

pub fn text() -> Style {
    Style::default().fg(TEXT)
}

pub fn ok_style() -> Style {
    Style::default().fg(GREEN).add_modifier(Modifier::BOLD)
}

pub fn warn_style() -> Style {
    Style::default().fg(YELLOW).add_modifier(Modifier::BOLD)
}

pub fn err_style() -> Style {
    Style::default().fg(RED).add_modifier(Modifier::BOLD)
}

pub fn selected_row() -> Style {
    Style::default()
        .bg(SURFACE_ALT)
        .fg(GOLD)
        .add_modifier(Modifier::BOLD)
}

pub fn card<'a>(title: &'a str, focused: bool) -> Block<'a> {
    let border_color = if focused { GOLD } else { BORDER };
    let title_st = if focused {
        title_style()
    } else {
        Style::default().fg(TEXT_SOFT).add_modifier(Modifier::BOLD)
    };
    Block::default()
        .title(title)
        .title_style(title_st)
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(border_color))
        .style(Style::default().bg(SURFACE))
}
