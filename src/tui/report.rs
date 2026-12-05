//! Tab 4 — Last Dump Report viewer (`.state/status.json` + `manifest.json` BuildReport).

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{List, ListItem, Padding, Paragraph, Wrap};

use super::i18n::tr;
use super::state::AppState;
use super::theme;

pub fn render(f: &mut Frame, area: Rect, app: &AppState) {
    let s = tr(app.cfg.language);
    if !app.report.present && !app.summary.present {
        let block = theme::card(s.report_checks_title, true).padding(Padding::uniform(1));
        f.render_widget(
            Paragraph::new(s.report_empty)
                .style(theme::muted())
                .wrap(Wrap { trim: true })
                .block(block),
            area,
        );
        return;
    }

    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(52), Constraint::Percentage(48)])
        .split(area);

    render_checks_list(f, cols[0], app, s);

    let right = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(10), Constraint::Min(6)])
        .split(cols[1]);

    render_build_report(f, right[0], app, s);
    render_selected_detail(f, right[1], app, s);
}

fn render_checks_list(f: &mut Frame, area: Rect, app: &AppState, s: &super::i18n::Strings) {
    let items: Vec<ListItem> = app
        .report
        .checks
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let selected = i == app.report_idx;
            let (glyph, st) = match c.status.as_str() {
                "pass" => ("✓", theme::ok_style()),
                "warn" => ("!", theme::warn_style()),
                _ => ("✗", theme::err_style()),
            };
            let prefix = if selected { " ▸ " } else { "   " };
            let row_style = if selected {
                Style::default().bg(theme::SURFACE_ALT)
            } else {
                Style::default().bg(theme::SURFACE)
            };
            ListItem::new(Line::from(vec![
                Span::styled(prefix, Style::default().fg(theme::GOLD).add_modifier(Modifier::BOLD)),
                Span::styled(format!("{glyph} "), st),
                Span::styled(
                    format!("{:<22} ", c.name),
                    if selected {
                        Style::default().fg(theme::GOLD).add_modifier(Modifier::BOLD)
                    } else {
                        theme::text()
                    },
                ),
                Span::styled(c.detail.clone(), theme::soft()),
            ]))
            .style(row_style)
        })
        .collect();

    let block = theme::card(s.report_checks_title, true).padding(Padding::vertical(1));
    f.render_widget(List::new(items).block(block), area);
}

fn count_line<'a>(label: &'a str, count: usize) -> Line<'a> {
    let st = if count == 0 {
        theme::ok_style()
    } else {
        theme::warn_style()
    };
    Line::from(vec![
        Span::styled(" • ", Style::default().fg(theme::GOLD_DIM)),
        Span::styled(format!("{label:<28}"), theme::muted()),
        Span::styled(count.to_string(), st),
    ])
}

fn render_build_report(f: &mut Frame, area: Rect, app: &AppState, s: &super::i18n::Strings) {
    let r = &app.report;
    let build_str = r
        .build_number
        .map(|b| format!("build {b}"))
        .unwrap_or_else(|| "unknown".to_string());
    let ver_str = match (r.client_version.as_deref(), r.patch_version.as_deref()) {
        (Some(c), Some(p)) => format!("client {c} · patch {p}"),
        (Some(c), None) => format!("client {c}"),
        _ => "—".to_string(),
    };

    let lines = vec![
        Line::from(vec![
            Span::styled(" • ", Style::default().fg(theme::GOLD_DIM)),
            Span::styled(format!("{:<28}", "Build / Version"), theme::muted()),
            Span::styled(
                format!("{build_str} ({ver_str})"),
                Style::default().fg(theme::GOLD).add_modifier(Modifier::BOLD),
            ),
        ]),
        count_line("Skipped methods", r.skipped_methods),
        count_line("Unresolved bases", r.unresolved_bases),
        count_line("Shadowed fields (diff off)", r.shadowed_fields),
        count_line("Out-of-bounds fields", r.out_of_bounds_fields),
    ];

    let block = theme::card(s.report_build_title, false).padding(Padding::new(1, 1, 1, 0));
    f.render_widget(Paragraph::new(lines).block(block), area);
}

fn render_selected_detail(f: &mut Frame, area: Rect, app: &AppState, s: &super::i18n::Strings) {
    let block = theme::card(s.report_detail_title, false).padding(Padding::new(1, 1, 1, 0));
    let Some(check) = app.report.checks.get(app.report_idx) else {
        f.render_widget(Paragraph::new("—").style(theme::muted()).block(block), area);
        return;
    };

    let st = match check.status.as_str() {
        "pass" => theme::ok_style(),
        "warn" => theme::warn_style(),
        _ => theme::err_style(),
    };
    let mut lines = vec![
        Line::from(vec![
            Span::styled(
                format!("{} ", check.name),
                Style::default().fg(theme::GOLD).add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!("[{}]", check.status.to_uppercase()), st),
        ]),
        Line::from(Span::styled(check.detail.clone(), theme::text())),
        Line::from(""),
    ];

    if check.items.is_empty() {
        lines.push(Line::from(Span::styled("No issue items reported.", theme::muted())));
    } else {
        for it in check.items.iter().take(20) {
            lines.push(Line::from(Span::styled(format!("• {it}"), theme::soft())));
        }
        if check.items.len() > 20 {
            lines.push(Line::from(Span::styled(
                format!("… and {} more (see .state/status.json)", check.items.len() - 20),
                theme::muted(),
            )));
        }
    }

    f.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: true }).block(block),
        area,
    );
}
