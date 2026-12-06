//! Tab 1 — Main Dashboard (action menu, active configuration, last dump summary).

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{List, ListItem, Padding, Paragraph, Wrap};

use super::i18n::tr;
use super::state::{AppState, DashboardAction};
use super::theme;

pub fn render(f: &mut Frame, area: Rect, app: &AppState) {
    let s = tr(app.cfg.language);

    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(46), Constraint::Percentage(54)])
        .split(area);

    // --- Left column: Hero badge + Action Menu + Selected Description -------
    let left_rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(6),
            Constraint::Min(9),
            Constraint::Length(5),
        ])
        .split(cols[0]);

    render_hero(f, left_rows[0], app);
    render_actions(f, left_rows[1], app, s);
    render_action_desc(f, left_rows[2], app, s);

    // --- Right column: Active Profile + Last Dump Summary -------------------
    let right_rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(13), Constraint::Min(8)])
        .split(cols[1]);

    render_profile(f, right_rows[0], app, s);
    render_last_dump(f, right_rows[1], app, s);
}

fn render_hero(f: &mut Frame, area: Rect, app: &AppState) {
    let ver = env!("CARGO_PKG_VERSION");
    let block = theme::card("", false).padding(Padding::horizontal(1));
    let lines = vec![
        Line::from(vec![
            Span::styled(" ▄█▀▀▀█▄   ", Style::default().fg(theme::GOLD).add_modifier(Modifier::BOLD)),
            Span::styled("cs2-sdk", Style::default().fg(theme::TEXT).add_modifier(Modifier::BOLD)),
            Span::styled(format!("  v{ver}"), Style::default().fg(theme::GOLD)),
        ]),
        Line::from(vec![
            Span::styled("██         ", Style::default().fg(theme::GOLD).add_modifier(Modifier::BOLD)),
            Span::styled("Counter-Strike 2 · C++23 SDK Generator", theme::soft()),
        ]),
        Line::from(vec![
            Span::styled("██         ", Style::default().fg(theme::GOLD).add_modifier(Modifier::BOLD)),
            Span::styled(
                format!("Config: {}", app.cfg_path.display()),
                theme::muted(),
            ),
        ]),
        Line::from(vec![
            Span::styled(" ▀█▄▄▄█▀   ", Style::default().fg(theme::GOLD).add_modifier(Modifier::BOLD)),
            Span::styled("iced-x86 patterns · runtime SchemaManager", theme::muted()),
        ]),
    ];
    f.render_widget(Paragraph::new(lines).block(block), area);
}

fn render_actions(f: &mut Frame, area: Rect, app: &AppState, s: &super::i18n::Strings) {
    let items_spec: &[(DashboardAction, &str, &str, &str)] = &[
        (DashboardAction::StartDump, "▶", s.act_dump, "D"),
        (DashboardAction::RunDiagnostics, "◎", s.act_diag, "3"),
        (DashboardAction::OpenSettings, "⚙", s.act_settings, "2"),
        (DashboardAction::OpenOutputDir, "▣", s.act_open_out, "O"),
        (DashboardAction::Quit, "✕", s.act_quit, "Q"),
    ];

    let items: Vec<ListItem> = items_spec
        .iter()
        .enumerate()
        .map(|(i, (act, icon, label, key))| {
            let selected = i == app.dashboard_idx;
            let is_primary = *act == DashboardAction::StartDump;
            let prefix = if selected { " ▸ " } else { "   " };
            let icon_color = if selected {
                theme::GOLD
            } else if is_primary {
                theme::GREEN
            } else {
                theme::TEXT_MUTED
            };
            let label_style = if selected {
                Style::default().fg(theme::GOLD).add_modifier(Modifier::BOLD)
            } else if is_primary {
                Style::default().fg(theme::TEXT).add_modifier(Modifier::BOLD)
            } else {
                theme::text()
            };
            let row_style = if selected {
                Style::default().bg(theme::SURFACE_ALT)
            } else {
                Style::default().bg(theme::SURFACE)
            };

            ListItem::new(Line::from(vec![
                Span::styled(prefix, Style::default().fg(theme::GOLD).add_modifier(Modifier::BOLD)),
                Span::styled(format!("{icon} "), Style::default().fg(icon_color)),
                Span::styled(format!("{label:<26}"), label_style),
                Span::styled(format!("[{key}]"), theme::muted()),
            ]))
            .style(row_style)
        })
        .collect();

    let block = theme::card(s.dash_actions, true).padding(Padding::vertical(1));
    f.render_widget(List::new(items).block(block), area);
}

fn render_action_desc(f: &mut Frame, area: Rect, app: &AppState, s: &super::i18n::Strings) {
    let action = DashboardAction::ALL
        .get(app.dashboard_idx)
        .copied()
        .unwrap_or(DashboardAction::StartDump);
    let desc = match action {
        DashboardAction::StartDump => s.act_dump_desc,
        DashboardAction::RunDiagnostics => s.act_diag_desc,
        DashboardAction::OpenSettings => s.act_settings_desc,
        DashboardAction::OpenOutputDir => s.act_open_out_desc,
        DashboardAction::Quit => s.act_quit_desc,
    };
    let block = theme::card("", false).padding(Padding::horizontal(1));
    f.render_widget(
        Paragraph::new(Line::from(Span::styled(desc, theme::soft())))
            .wrap(Wrap { trim: true })
            .block(block),
        area,
    );
}

fn kv_line<'a>(k: &'a str, v: String, v_style: Style) -> Line<'a> {
    Line::from(vec![
        Span::styled(" • ", Style::default().fg(theme::GOLD_DIM)),
        Span::styled(format!("{k:<18}"), theme::muted()),
        Span::styled(v, v_style),
    ])
}

fn render_profile(f: &mut Frame, area: Rect, app: &AppState, s: &super::i18n::Strings) {
    let cfg = &app.cfg;
    let mode_str = if cfg.header_only {
        "Header-only (.h)"
    } else {
        "Split (.h + .cpp)"
    };
    let cls_str = if cfg.per_class_headers {
        "Per-class headers"
    } else {
        "Compact per-module"
    };
    let stages_str = format!(
        "Offsets: {} · Patterns: {}",
        if cfg.skip_offsets { "skip" } else { "on" },
        if cfg.skip_patterns { "skip" } else { "on" }
    );
    let conn_str = cfg
        .connector
        .as_deref()
        .filter(|c| !c.trim().is_empty())
        .unwrap_or("Native Windows (memflow)");

    let lines = vec![
        kv_line("Output mode", mode_str.to_string(), Style::default().fg(theme::CYAN).add_modifier(Modifier::BOLD)),
        kv_line("Class layout", cls_str.to_string(), theme::text()),
        kv_line(
            "Logger / Logs",
            format!(
                "vendor/logger: {} · SDK logs: {}",
                if cfg.include_logger { "on" } else { "off" },
                if cfg.enable_logging { "on" } else { "off" }
            ),
            theme::soft(),
        ),
        kv_line("Output directory", cfg.output.display().to_string(), Style::default().fg(theme::GOLD)),
        kv_line("Target process", cfg.process_name.clone(), theme::text()),
        kv_line("Pipeline", stages_str, theme::soft()),
        kv_line("Connector", conn_str.to_string(), theme::soft()),
        kv_line(
            "UI & Sound",
            format!(
                "{} · Sound: {} · Log: {}",
                cfg.language.label(),
                if cfg.sound { "on" } else { "off" },
                cfg.verbosity.label()
            ),
            theme::soft(),
        ),
    ];

    let block = theme::card(s.dash_profile, false).padding(Padding::new(1, 1, 1, 0));
    f.render_widget(Paragraph::new(lines).block(block), area);
}

fn render_last_dump(f: &mut Frame, area: Rect, app: &AppState, s: &super::i18n::Strings) {
    let block = theme::card(s.dash_last_dump, false).padding(Padding::new(1, 1, 1, 0));
    let sum = &app.summary;
    if !sum.present {
        f.render_widget(
            Paragraph::new(s.dash_no_dump)
                .style(theme::muted())
                .wrap(Wrap { trim: true })
                .block(block),
            area,
        );
        return;
    }

    let build_str = match (sum.build_number, sum.patch_version.as_deref()) {
        (Some(b), Some(p)) => format!("build {b} (patch {p})"),
        (Some(b), None) => format!("build {b}"),
        _ => "unknown".to_string(),
    };
    let checks_style = if sum.checks_fail > 0 || !sum.checks_ok {
        theme::err_style()
    } else if sum.checks_warn > 0 {
        theme::warn_style()
    } else {
        theme::ok_style()
    };
    let checks_str = format!(
        "{} pass · {} warn · {} fail",
        sum.checks_pass, sum.checks_warn, sum.checks_fail
    );

    let lines = vec![
        kv_line("CS2 build", build_str, Style::default().fg(theme::GOLD).add_modifier(Modifier::BOLD)),
        kv_line("Generated at", sum.generated_at.clone(), theme::soft()),
        kv_line(
            "SDK output",
            format!(
                "{} files ({})",
                sum.files,
                if sum.header_only { "header-only" } else { "split .h/.cpp" }
            ),
            theme::text(),
        ),
        kv_line(
            "Schemas",
            format!(
                "{} classes · {} enums · {} modules",
                sum.classes, sum.enums, sum.modules
            ),
            theme::text(),
        ),
        kv_line(
            "Methods / Ifaces",
            format!("{} methods · {} interfaces", sum.methods, sum.interfaces),
            theme::soft(),
        ),
        kv_line(
            "Patterns",
            format!("{} / {} resolved", sum.sig_found, sum.sig_total),
            if sum.sig_total > 0 && sum.sig_found == sum.sig_total {
                theme::ok_style()
            } else {
                theme::warn_style()
            },
        ),
        kv_line("Self-checks", checks_str, checks_style),
    ];

    f.render_widget(Paragraph::new(lines).block(block), area);
}
