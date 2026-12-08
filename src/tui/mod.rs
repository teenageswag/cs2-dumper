//! Interactive TUI entry point (`ratatui` + `crossterm`).

pub mod dashboard;
pub mod diagnostics;
pub mod i18n;
pub mod report;
pub mod runner;
pub mod settings;
pub mod state;
pub mod theme;

use std::io;
use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Padding, Paragraph};
use ratatui::{Frame, Terminal};

use crate::config::AppConfig;
use crate::{console, pipeline, ui};
use i18n::tr;
use state::{AppState, DashboardAction, RunnerState, Tab, WorkerMessage};

/// Launch the interactive TUI. Returns exit code `0` on clean exit.
pub fn run_tui(cfg: AppConfig, cfg_path: PathBuf) -> Result<i32> {
    // Install panic hook so terminal raw mode is always restored even on panic.
    let orig_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        ui::set_sink(None);
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen);
        orig_hook(info);
    }));

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;
    terminal.clear()?;

    let mut app = AppState::new(cfg, cfg_path, console::is_elevated());
    let run_res = event_loop(&mut terminal, &mut app);

    ui::set_sink(None);
    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;

    run_res?;
    Ok(0)
}

fn event_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut AppState,
) -> Result<()> {
    while !app.should_quit {
        drain_worker(app);
        app.refresh_probe_if_due();

        terminal.draw(|f| render_root(f, app))?;

        if event::poll(Duration::from_millis(80))? {
            if let Event::Key(key) = event::read()?
                && key.kind == KeyEventKind::Press
            {
                handle_key(app, key);
            }
        } else {
            app.tick = app.tick.wrapping_add(1);
        }
    }
    Ok(())
}

fn drain_worker(app: &mut AppState) {
    let mut finished_dump: Option<Result<pipeline::DumpOutcome, String>> = None;
    let mut finished_diag: Option<Result<crate::analysis::SchemaDiagnostics, String>> = None;
    let mut events_buf = Vec::new();

    if let Some(rx) = &app.worker_rx {
        while let Ok(msg) = rx.try_recv() {
            match msg {
                WorkerMessage::Ui(ev) => events_buf.push(ev),
                WorkerMessage::DumpFinished(res) => finished_dump = Some(res),
                WorkerMessage::DiagFinished(res) => finished_diag = Some(res),
            }
        }
    }

    if let Some(runner) = app.runner.as_mut() {
        for ev in events_buf {
            runner.apply_event(ev);
        }
    }

    if let Some(res) = finished_dump {
        ui::set_sink(None);
        app.worker_rx = None;
        if let Some(runner) = app.runner.as_mut() {
            runner.finish(res);
        }
        app.refresh_reports();
    }

    if let Some(res) = finished_diag {
        ui::set_sink(None);
        app.worker_rx = None;
        app.diag_running = false;
        app.diag_result = Some(res);
    }
}

fn start_dump(app: &mut AppState) {
    let s = tr(app.cfg.language);
    if app.is_busy() {
        app.set_toast(s.toast_dump_busy, true);
        return;
    }

    let cfg = app.cfg.clone();
    app.runner = Some(RunnerState::fresh(&cfg));

    let (tx, rx) = mpsc::channel::<WorkerMessage>();
    let (ui_tx, ui_rx) = mpsc::channel::<ui::UiEvent>();
    ui::set_sink(Some(ui_tx));
    app.worker_rx = Some(rx);

    let fwd_tx = tx.clone();
    thread::spawn(move || {
        while let Ok(ev) = ui_rx.recv() {
            if fwd_tx.send(WorkerMessage::Ui(ev)).is_err() {
                break;
            }
        }
    });

    thread::spawn(move || {
        let cancel = crate::events::CancelToken::new();
        let res = pipeline::run_dump(&cfg, false, &cancel, &mut ui::render_event)
            .map_err(|e| format!("{e:#}"));
        ui::set_sink(None);
        let _ = tx.send(WorkerMessage::DumpFinished(res));
    });
}

fn start_diagnostics(app: &mut AppState) {
    let s = tr(app.cfg.language);
    if app.is_busy() {
        app.set_toast(s.toast_dump_busy, true);
        return;
    }

    app.tab = Tab::Diagnostics;
    app.diag_running = true;
    app.diag_result = None;
    app.diag_scroll = 0;

    let cfg = app.cfg.clone();
    let (tx, rx) = mpsc::channel::<WorkerMessage>();
    let (ui_tx, ui_rx) = mpsc::channel::<ui::UiEvent>();
    ui::set_sink(Some(ui_tx));
    app.worker_rx = Some(rx);

    // Discard stdout events into null forwarder during diagnostics.
    thread::spawn(move || while ui_rx.recv().is_ok() {});

    thread::spawn(move || {
        let cancel = crate::events::CancelToken::new();
        let res = pipeline::run_diagnose_schemas(&cfg, false, &cancel, &mut ui::render_event)
            .map_err(|e| format!("{e:#}"));
        ui::set_sink(None);
        let _ = tx.send(WorkerMessage::DiagFinished(res));
    });
}

fn open_output_folder(app: &mut AppState) {
    let s = tr(app.cfg.language);
    if !app.cfg.output.exists() {
        app.set_toast(s.toast_dir_missing, true);
        return;
    }
    #[cfg(windows)]
    {
        let _ = Command::new("explorer.exe").arg(&app.cfg.output).spawn();
        app.set_toast(s.toast_opened_dir, false);
    }
    #[cfg(not(windows))]
    {
        app.set_toast(format!("Output dir: {}", app.cfg.output.display()), false);
    }
}

fn handle_key(app: &mut AppState, key: KeyEvent) {
    // Ctrl+C always exits cleanly.
    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
        app.should_quit = true;
        return;
    }

    // Active modal input captures all typing keys.
    if app.modal.is_some() {
        settings::handle_modal_key(app, key);
        return;
    }

    // Active Live Dump Runner takes priority.
    if app.runner.as_ref().map(|r| r.active).unwrap_or(false) {
        handle_runner_key(app, key);
        return;
    }

    // Global navigation shortcuts
    match key.code {
        KeyCode::Char('q') | KeyCode::Char('Q') => {
            app.should_quit = true;
            return;
        }
        KeyCode::Tab => {
            app.tab = app.tab.next();
            if app.tab == Tab::Report {
                app.refresh_reports();
            }
            return;
        }
        KeyCode::BackTab => {
            app.tab = app.tab.prev();
            if app.tab == Tab::Report {
                app.refresh_reports();
            }
            return;
        }
        KeyCode::Char('1') => {
            app.tab = Tab::Dashboard;
            return;
        }
        KeyCode::Char('2') => {
            app.tab = Tab::Settings;
            return;
        }
        KeyCode::Char('3') => {
            app.tab = Tab::Diagnostics;
            return;
        }
        KeyCode::Char('4') => {
            app.tab = Tab::Report;
            app.refresh_reports();
            return;
        }
        _ => {}
    }

    match app.tab {
        Tab::Dashboard => handle_dashboard_key(app, key),
        Tab::Settings => settings::handle_key(app, key),
        Tab::Diagnostics => handle_diagnostics_key(app, key),
        Tab::Report => handle_report_key(app, key),
    }
}

fn handle_diagnostics_key(app: &mut AppState, key: KeyEvent) {
    match key.code {
        KeyCode::Enter | KeyCode::Char('r') | KeyCode::Char('R') => start_diagnostics(app),
        KeyCode::Up | KeyCode::Char('k') => {
            app.diag_scroll = app.diag_scroll.saturating_sub(1);
        }
        KeyCode::Down | KeyCode::Char('j') => {
            app.diag_scroll = app.diag_scroll.saturating_add(1);
        }
        KeyCode::PageUp => {
            app.diag_scroll = app.diag_scroll.saturating_sub(10);
        }
        KeyCode::PageDown => {
            app.diag_scroll = app.diag_scroll.saturating_add(10);
        }
        _ => {}
    }
}

fn handle_report_key(app: &mut AppState, key: KeyEvent) {
    let count = app.report.checks.len();
    match key.code {
        KeyCode::Up | KeyCode::Char('k') if count > 0 => {
            app.report_idx = (app.report_idx + count - 1) % count;
        }
        KeyCode::Down | KeyCode::Char('j') if count > 0 => {
            app.report_idx = (app.report_idx + 1) % count;
        }
        KeyCode::Char('r') | KeyCode::Char('R') => {
            app.refresh_reports();
            app.set_toast("Reloaded status.json & manifest.json", false);
        }
        _ => {}
    }
}

fn handle_dashboard_key(app: &mut AppState, key: KeyEvent) {
    let count = DashboardAction::ALL.len();
    match key.code {
        KeyCode::Up | KeyCode::Char('k') => {
            app.dashboard_idx = (app.dashboard_idx + count - 1) % count;
        }
        KeyCode::Down | KeyCode::Char('j') => {
            app.dashboard_idx = (app.dashboard_idx + 1) % count;
        }
        KeyCode::Char('d') | KeyCode::Char('D') => start_dump(app),
        KeyCode::Char('o') | KeyCode::Char('O') => open_output_folder(app),
        KeyCode::Enter => {
            match DashboardAction::ALL[app.dashboard_idx] {
                DashboardAction::StartDump => start_dump(app),
                DashboardAction::RunDiagnostics => start_diagnostics(app),
                DashboardAction::OpenSettings => app.tab = Tab::Settings,
                DashboardAction::OpenOutputDir => open_output_folder(app),
                DashboardAction::Quit => app.should_quit = true,
            }
        }
        _ => {}
    }
}

fn handle_runner_key(app: &mut AppState, key: KeyEvent) {
    let is_running = app.runner.as_ref().map(|r| r.running).unwrap_or(false);
    match key.code {
        KeyCode::Up | KeyCode::Char('k') => {
            if let Some(r) = app.runner.as_mut() {
                if r.auto_scroll {
                    r.scroll = r.filtered_logs().len().saturating_sub(1);
                    r.auto_scroll = false;
                }
                r.scroll = r.scroll.saturating_sub(1);
            }
        }
        KeyCode::Down | KeyCode::Char('j') => {
            if let Some(r) = app.runner.as_mut() {
                r.scroll = r.scroll.saturating_add(1);
                let len = r.filtered_logs().len();
                if r.scroll >= len.saturating_sub(1) {
                    r.auto_scroll = true;
                }
            }
        }
        KeyCode::PageUp => {
            if let Some(r) = app.runner.as_mut() {
                if r.auto_scroll {
                    r.scroll = r.filtered_logs().len().saturating_sub(1);
                    r.auto_scroll = false;
                }
                r.scroll = r.scroll.saturating_sub(12);
            }
        }
        KeyCode::PageDown => {
            if let Some(r) = app.runner.as_mut() {
                r.scroll = r.scroll.saturating_add(12);
            }
        }
        KeyCode::End => {
            if let Some(r) = app.runner.as_mut() {
                r.auto_scroll = true;
            }
        }
        KeyCode::Home => {
            if let Some(r) = app.runner.as_mut() {
                r.auto_scroll = false;
                r.scroll = 0;
            }
        }
        KeyCode::Char('f') | KeyCode::Char('F') => {
            if let Some(r) = app.runner.as_mut() {
                r.log_filter = r.log_filter.next();
                r.auto_scroll = true;
            }
        }
        KeyCode::Esc | KeyCode::Enter if !is_running => {
            app.runner = None;
        }
        KeyCode::Char('r') | KeyCode::Char('R') if !is_running => {
            start_dump(app);
        }
        KeyCode::Char('o') | KeyCode::Char('O') if !is_running => {
            open_output_folder(app);
        }
        KeyCode::Char('4') if !is_running => {
            app.runner = None;
            app.tab = Tab::Report;
            app.refresh_reports();
        }
        KeyCode::Char('q') | KeyCode::Char('Q') if !is_running => {
            app.should_quit = true;
        }
        _ => {}
    }
}

fn render_root(f: &mut Frame, app: &AppState) {
    let area = f.area();
    f.render_widget(Paragraph::new("").style(theme::base_bg()), area);

    let root = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(10),
            Constraint::Length(2),
        ])
        .split(area);

    render_header(f, root[0], app);

    if let Some(runner) = app.runner.as_ref().filter(|r| r.active) {
        runner::render(f, root[1], app, runner);
    } else {
        match app.tab {
            Tab::Dashboard => dashboard::render(f, root[1], app),
            Tab::Settings => settings::render(f, root[1], app),
            Tab::Diagnostics => diagnostics::render(f, root[1], app),
            Tab::Report => report::render(f, root[1], app),
        }
    }

    render_footer(f, root[2], app);
}

fn render_header(f: &mut Frame, area: Rect, app: &AppState) {
    let s = tr(app.cfg.language);
    let block = theme::card("", false).padding(Padding::horizontal(1));
    let inner = block.inner(area);
    f.render_widget(block, area);

    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Min(38), Constraint::Length(42)])
        .split(inner);

    // Left: Brand + Tabs
    let tabs = [
        (Tab::Dashboard, "1", s.tab_dashboard),
        (Tab::Settings, "2", s.tab_settings),
        (Tab::Diagnostics, "3", s.tab_diagnostics),
        (Tab::Report, "4", s.tab_report),
    ];
    let mut left_spans = vec![
        Span::styled(
            "cs2-sdk ",
            Style::default().fg(theme::GOLD).add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!("v{}  ", env!("CARGO_PKG_VERSION")), theme::muted()),
    ];
    let runner_open = app.runner.as_ref().map(|r| r.active).unwrap_or(false);
    for (t, num, lbl) in tabs {
        let active = !runner_open && app.tab == t;
        if active {
            left_spans.push(Span::styled(
                format!(" [{num}] {lbl} "),
                Style::default()
                    .bg(theme::GOLD)
                    .fg(theme::SURFACE)
                    .add_modifier(Modifier::BOLD),
            ));
        } else {
            left_spans.push(Span::styled(format!(" [{num}] {lbl} "), theme::soft()));
        }
        left_spans.push(Span::raw(" "));
    }
    f.render_widget(Paragraph::new(Line::from(left_spans)), cols[0]);

    // Right: Process probe + Admin badge
    let proc_span = if app.proc_status.running {
        Span::styled(
            format!(
                "● {} (PID {})",
                app.cfg.process_name,
                app.proc_status.pid.unwrap_or(0)
            ),
            theme::ok_style(),
        )
    } else {
        Span::styled(
            format!("○ {} ({})", app.cfg.process_name, s.status_offline),
            theme::warn_style(),
        )
    };
    let admin_span = if app.elevated {
        Span::styled(format!("  ● {}", s.status_admin), theme::ok_style())
    } else {
        Span::styled(format!("  ○ {}", s.status_standard), theme::muted())
    };
    let right = Paragraph::new(Line::from(vec![proc_span, admin_span]))
        .alignment(ratatui::layout::Alignment::Right);
    f.render_widget(right, cols[1]);
}

fn render_footer(f: &mut Frame, area: Rect, app: &AppState) {
    let s = tr(app.cfg.language);
    let hint = if let Some(runner) = app.runner.as_ref().filter(|r| r.active) {
        if runner.running {
            s.footer_runner_busy
        } else {
            s.footer_runner_done
        }
    } else {
        match app.tab {
            Tab::Dashboard => s.footer_dash,
            Tab::Settings => s.footer_settings,
            Tab::Diagnostics => s.footer_diag,
            Tab::Report => s.footer_report,
        }
    };

    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Min(30), Constraint::Length(44)])
        .split(area);

    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::raw(" "),
            Span::styled(hint, theme::muted()),
        ]))
        .style(Style::default().bg(theme::SURFACE_ALT)),
        cols[0],
    );

    if let Some(toast) = &app.toast {
        let st = if toast.is_error {
            Style::default()
                .bg(theme::SURFACE_ALT)
                .fg(theme::RED)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default()
                .bg(theme::SURFACE_ALT)
                .fg(theme::GREEN)
                .add_modifier(Modifier::BOLD)
        };
        f.render_widget(
            Paragraph::new(Line::from(Span::styled(format!("{} ", toast.message), st)))
                .alignment(ratatui::layout::Alignment::Right)
                .style(Style::default().bg(theme::SURFACE_ALT)),
            cols[1],
        );
    } else {
        f.render_widget(
            Paragraph::new("").style(Style::default().bg(theme::SURFACE_ALT)),
            cols[1],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AppConfig, Language};
    use ratatui::backend::TestBackend;

    #[test]
    fn renders_all_tabs_runner_and_modal_without_panicking() {
        for (w, h) in [(120, 36), (80, 24)] {
            for lang in [Language::En, Language::Ru] {
                let cfg = AppConfig {
                    language: lang,
                    ..Default::default()
                };
                let mut app = AppState::new(cfg, PathBuf::from("cs2-sdk.toml"), true);
                let backend = TestBackend::new(w, h);
                let mut term = Terminal::new(backend).expect("test terminal");

                for tab in Tab::ALL {
                    app.tab = tab;
                    term.draw(|f| render_root(f, &app)).expect("draw tab");
                }

                // Settings modal overlay
                app.tab = Tab::Settings;
                app.modal = Some(state::InputModal {
                    title: " Edit: Output Directory ".to_string(),
                    field_idx: 3,
                    buffer: "custom_sdk".to_string(),
                });
                term.draw(|f| render_root(f, &app)).expect("draw modal");
                app.modal = None;

                // Live Dump Runner (running + finished)
                let mut r = RunnerState::fresh(&app.cfg);
                r.apply_event(ui::UiEvent::Section("Attach".into()));
                r.apply_event(ui::UiEvent::Ok("attached to cs2.exe (pid 4242)".into()));
                r.apply_event(ui::UiEvent::Section("Patterns".into()));
                r.apply_event(ui::UiEvent::Progress {
                    done: 300,
                    total: 590,
                    label: "CreateMove".into(),
                });
                r.apply_event(ui::UiEvent::Warn("1 pattern healed".into()));
                app.runner = Some(r);
                term.draw(|f| render_root(f, &app)).expect("draw running");

                if let Some(runner) = app.runner.as_mut() {
                    runner.finish(Ok(pipeline::DumpOutcome {
                        exit_code: 0,
                        all_ok: true,
                        build_number: Some(14201),
                        output_dir: PathBuf::from("sdk"),
                        files_emitted: 62,
                        patterns_found: 590,
                        patterns_total: 590,
                        classes_count: 5108,
                        enums_count: 1101,
                        methods_count: 10,
                        interfaces_count: 111,
                        checks_ok: true,
                    }));
                }
                term.draw(|f| render_root(f, &app)).expect("draw finished");
            }
        }
    }

    #[test]
    fn settings_auto_saves_on_toggle_and_modal_edit() {
        let tmp = std::env::temp_dir().join(format!("cs2_sdk_tui_test_{}.toml", std::process::id()));
        let _ = std::fs::remove_file(&tmp);

        let mut app = AppState::new(AppConfig::default(), tmp.clone(), true);
        app.tab = Tab::Settings;

        // Toggle language (idx 0) -> Ru
        app.settings_idx = 0;
        handle_key(&mut app, KeyEvent::from(KeyCode::Char(' ')));
        assert_eq!(app.cfg.language, Language::Ru);

        // Toggle header_only (idx 1) -> true
        app.settings_idx = 1;
        handle_key(&mut app, KeyEvent::from(KeyCode::Enter));
        assert!(app.cfg.header_only);

        // Open modal for Output Directory (idx 3), clear & type "my_sdk", press Enter
        app.settings_idx = 3;
        handle_key(&mut app, KeyEvent::from(KeyCode::Enter));
        assert!(app.modal.is_some());
        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL),
        );
        for c in "my_sdk".chars() {
            handle_key(&mut app, KeyEvent::from(KeyCode::Char(c)));
        }
        handle_key(&mut app, KeyEvent::from(KeyCode::Enter));
        assert!(app.modal.is_none());
        assert_eq!(app.cfg.output, PathBuf::from("my_sdk"));

        // Verify persisted automatically to cs2-sdk.toml
        let reloaded = AppConfig::load_or_default(&tmp).expect("reload saved config");
        assert_eq!(reloaded.language, Language::Ru);
        assert!(reloaded.header_only);
        assert_eq!(reloaded.output, PathBuf::from("my_sdk"));

        let _ = std::fs::remove_file(&tmp);
    }
}
