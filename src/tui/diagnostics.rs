//! Tab 3 — Live Schema Diagnostics & Local Config / Self-Healing Inspector.

use std::path::Path;

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Padding, Paragraph, Row, Table, Wrap};

use crate::{patterns, pipeline};

use super::i18n::tr;
use super::state::AppState;
use super::theme;

pub fn render(f: &mut Frame, area: Rect, app: &AppState) {
    let s = tr(app.cfg.language);
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(9), Constraint::Min(8)])
        .split(area);

    render_files_status(f, rows[0], app, s);
    render_diag_table(f, rows[1], app, s);
}

fn file_line<'a>(label: &'a str, path: &Path, extra: Option<String>) -> Line<'a> {
    let exists = path.exists();
    let (glyph, st) = if exists {
        ("✓", theme::ok_style())
    } else {
        ("○", theme::muted())
    };
    let mut spans = vec![
        Span::styled(format!(" {glyph} "), st),
        Span::styled(format!("{label:<22}"), theme::soft()),
        Span::styled(path.display().to_string(), if exists { theme::text() } else { theme::muted() }),
    ];
    if let Some(ex) = extra {
        spans.push(Span::styled(format!("  ({ex})"), theme::muted()));
    }
    Line::from(spans)
}

fn render_files_status(f: &mut Frame, area: Rect, app: &AppState, s: &super::i18n::Strings) {
    let prev_base = app
        .cfg
        .previous
        .clone()
        .unwrap_or_else(|| app.cfg.output.join(".state"));
    let prev_patterns = pipeline::resolve_previous_patterns_path(&prev_base);
    let prologue_count = patterns::load_previous(&prev_patterns)
        .map(|m| m.len())
        .unwrap_or(0);
    let prev_extra = if prev_patterns.exists() {
        Some(format!("{prologue_count} prologues ready for self-healing"))
    } else {
        Some("none yet — created after first dump".to_string())
    };

    let lines = vec![
        file_line("Config", &app.cfg_path, None),
        file_line("Overrides", &app.cfg.overrides, None),
        file_line("Methods", &app.cfg.methods, None),
        file_line("Names Lock", &app.cfg.names_lock, None),
        file_line("Self-Heal State", &prev_patterns, prev_extra),
    ];

    let block = theme::card(s.diag_files_title, false).padding(Padding::new(1, 1, 1, 0));
    f.render_widget(Paragraph::new(lines).block(block), area);
}

fn render_diag_table(f: &mut Frame, area: Rect, app: &AppState, s: &super::i18n::Strings) {
    let block = theme::card(s.diag_title, true).padding(Padding::horizontal(1));

    if app.diag_running {
        let spinner = theme::SPINNER_FRAMES[app.tick % theme::SPINNER_FRAMES.len()];
        f.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(
                    format!(" {spinner} "),
                    Style::default().fg(theme::GOLD).add_modifier(Modifier::BOLD),
                ),
                Span::styled(s.diag_running, theme::text()),
            ]))
            .block(block),
            area,
        );
        return;
    }

    let Some(res) = &app.diag_result else {
        f.render_widget(
            Paragraph::new(s.diag_empty)
                .style(theme::muted())
                .wrap(Wrap { trim: true })
                .block(block),
            area,
        );
        return;
    };

    let diag = match res {
        Ok(d) => d,
        Err(err) => {
            f.render_widget(
                Paragraph::new(format!("✗ {err}"))
                    .style(theme::err_style())
                    .wrap(Wrap { trim: true })
                    .block(block),
                area,
            );
            return;
        }
    };

    let mut all_rows: Vec<Row> = Vec::new();
    for ts in &diag.type_scopes {
        all_rows.push(Row::new(vec![
            Cell::from(format!("[{}] {}", ts.index, ts.name)).style(theme::text()),
            Cell::from(ts.addr.clone()).style(theme::muted()),
            Cell::from(ts.class_count.to_string()).style(Style::default().fg(theme::GOLD)),
            Cell::from(ts.enum_count.to_string()).style(Style::default().fg(theme::CYAN)),
            Cell::from(ts.global_scope_addr.clone()).style(theme::muted()),
        ]));
    }
    for gs in &diag.global_scopes {
        all_rows.push(Row::new(vec![
            Cell::from(format!("global {}", gs.name))
                .style(Style::default().fg(theme::GREEN).add_modifier(Modifier::BOLD)),
            Cell::from(gs.addr.clone()).style(theme::muted()),
            Cell::from(gs.class_count.to_string()).style(Style::default().fg(theme::GOLD)),
            Cell::from(gs.enum_count.to_string()).style(Style::default().fg(theme::CYAN)),
            Cell::from("—").style(theme::muted()),
        ]));
    }

    let skip = app.diag_scroll.min(all_rows.len().saturating_sub(1));
    let visible: Vec<Row> = all_rows.into_iter().skip(skip).collect();

    let header = Row::new(vec![
        Cell::from("Scope"),
        Cell::from("Address"),
        Cell::from("Classes"),
        Cell::from("Enums"),
        Cell::from("Global Scope"),
    ])
    .style(Style::default().fg(theme::GOLD).add_modifier(Modifier::BOLD));

    let title = format!(
        "{} (registrations={}, scopes={}, cross-module bases={}) ",
        s.diag_title.trim_end(),
        diag.registration_count,
        diag.type_scopes.len(),
        diag.cross_module_or_multi_bases.len()
    );
    let table = Table::new(
        visible,
        [
            Constraint::Percentage(34),
            Constraint::Percentage(22),
            Constraint::Percentage(11),
            Constraint::Percentage(11),
            Constraint::Percentage(22),
        ],
    )
    .header(header)
    .block(theme::card(&title, true).padding(Padding::horizontal(1)));

    f.render_widget(table, area);
}
