//! Live Dump Runner screen — 5-stage pipeline stepper, pattern progress gauge,
//! filterable & scrollable log stream, and completion summary banner.

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Gauge, Padding, Paragraph, Wrap};

use super::i18n::tr;
use super::state::{AppState, LogFilter, LogKind, RunnerState, StageStatus};
use super::theme;

pub fn render(f: &mut Frame, area: Rect, app: &AppState, runner: &RunnerState) {
    let s = tr(app.cfg.language);

    let has_outcome = runner.outcome.is_some();
    let constraints = if has_outcome {
        vec![
            Constraint::Length(5),
            Constraint::Length(3),
            Constraint::Min(6),
            Constraint::Length(4),
        ]
    } else {
        vec![
            Constraint::Length(5),
            Constraint::Length(3),
            Constraint::Min(6),
        ]
    };

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints(constraints)
        .split(area);

    render_stepper(f, rows[0], app.tick, runner, s);
    render_progress(f, rows[1], runner, s);
    render_logs(f, rows[2], runner, s);
    if has_outcome {
        render_outcome(f, rows[3], runner, s);
    }
}

fn render_stepper(
    f: &mut Frame,
    area: Rect,
    tick: usize,
    runner: &RunnerState,
    s: &super::i18n::Strings,
) {
    let elapsed_secs = runner
        .finished_at
        .map(|end| end.duration_since(runner.started_at))
        .unwrap_or_else(|| runner.started_at.elapsed())
        .as_secs_f32();
    let title = format!("{} ({:.1}s) ", s.runner_stages.trim_end(), elapsed_secs);
    let block = theme::card(&title, runner.running).padding(Padding::horizontal(1));
    let inner = block.inner(area);
    f.render_widget(block, area);

    let n = runner.stages.len().max(1);
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints(vec![Constraint::Ratio(1, n as u32); n])
        .split(inner);

    let spinner = theme::SPINNER_FRAMES[tick % theme::SPINNER_FRAMES.len()];
    for (i, st) in runner.stages.iter().enumerate() {
        let (glyph, color) = match st.status {
            StageStatus::Pending => ("○", theme::TEXT_MUTED),
            StageStatus::Running => (spinner, theme::GOLD),
            StageStatus::Done => ("✓", theme::GREEN),
            StageStatus::Failed => ("✗", theme::RED),
            StageStatus::Skipped => ("–", theme::TEXT_MUTED),
        };
        let dur_str = match (st.status, st.elapsed, st.started_at) {
            (StageStatus::Done | StageStatus::Failed, Some(d), _) => {
                format!(" {:.1}s", d.as_secs_f32())
            }
            (StageStatus::Running, _, Some(s0)) => {
                format!(" {:.1}s", s0.elapsed().as_secs_f32())
            }
            (StageStatus::Skipped, _, _) => " skip".to_string(),
            _ => String::new(),
        };

        let line1 = Line::from(vec![
            Span::styled(
                format!("{glyph} "),
                Style::default().fg(color).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                st.label,
                Style::default().fg(if st.status == StageStatus::Running {
                    theme::TEXT
                } else {
                    color
                }),
            ),
        ]);
        let line2 = Line::from(Span::styled(format!("  {dur_str}"), theme::muted()));
        f.render_widget(Paragraph::new(vec![line1, line2]), cols[i]);
    }
}

fn render_progress(f: &mut Frame, area: Rect, runner: &RunnerState, s: &super::i18n::Strings) {
    let (ratio, label) = if runner.progress_total > 0 {
        let r = (runner.progress_done as f64 / runner.progress_total as f64).clamp(0.0, 1.0);
        let pct = r * 100.0;
        let lbl = format!(
            "{pct:5.1}%  ({}/{})  {}",
            runner.progress_done, runner.progress_total, runner.progress_label
        );
        (r, lbl)
    } else if !runner.running {
        let ok = runner
            .outcome
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .map(|o| o.all_ok)
            .unwrap_or(false);
        (
            if ok { 1.0 } else { 0.0 },
            if ok { "Complete" } else { "Stopped" }.to_string(),
        )
    } else {
        (0.0, "Waiting for pattern scanner...".to_string())
    };

    let gauge = Gauge::default()
        .block(theme::card(s.runner_progress, false))
        .gauge_style(
            Style::default()
                .fg(theme::GOLD)
                .bg(theme::SURFACE_ALT)
                .add_modifier(Modifier::BOLD),
        )
        .ratio(ratio)
        .label(Span::styled(label, Style::default().fg(theme::TEXT)));
    f.render_widget(gauge, area);
}

fn render_logs(f: &mut Frame, area: Rect, runner: &RunnerState, s: &super::i18n::Strings) {
    let filter_label = match runner.log_filter {
        LogFilter::Important => s.filter_important,
        LogFilter::All => s.filter_all,
        LogFilter::WarnErr => s.filter_warn_err,
    };
    let filtered = runner.filtered_logs();
    let title = format!(
        "{} [{} · {} lines] ",
        s.runner_log.trim_end(),
        filter_label,
        filtered.len()
    );
    let block = theme::card(&title, !runner.running).padding(Padding::horizontal(1));
    let inner_height = block.inner(area).height as usize;

    let max_scroll = filtered.len().saturating_sub(inner_height);
    let offset = if runner.auto_scroll {
        max_scroll
    } else {
        runner.scroll.min(max_scroll)
    };

    let lines: Vec<Line> = filtered
        .iter()
        .skip(offset)
        .take(inner_height.max(1))
        .map(|entry| match entry.kind {
            LogKind::Section => Line::from(vec![
                Span::styled("▍ ", Style::default().fg(theme::GOLD).add_modifier(Modifier::BOLD)),
                Span::styled(
                    entry.text.clone(),
                    Style::default().fg(theme::TEXT).add_modifier(Modifier::BOLD),
                ),
            ]),
            LogKind::Kv => Line::from(vec![
                Span::styled("  • ", theme::muted()),
                Span::styled(format!("{:<18} ", entry.text), theme::soft()),
                Span::styled(entry.detail.clone().unwrap_or_default(), theme::text()),
            ]),
            LogKind::Ok => Line::from(vec![
                Span::styled("  ✓ ", theme::ok_style()),
                Span::styled(entry.text.clone(), theme::text()),
            ]),
            LogKind::Warn => Line::from(vec![
                Span::styled("  ! ", theme::warn_style()),
                Span::styled(entry.text.clone(), Style::default().fg(theme::YELLOW)),
            ]),
            LogKind::Err => Line::from(vec![
                Span::styled("  ✗ ", theme::err_style()),
                Span::styled(entry.text.clone(), Style::default().fg(theme::RED)),
            ]),
            LogKind::Found => Line::from(vec![
                Span::styled("  ✓ ", Style::default().fg(theme::GREEN)),
                Span::styled(entry.text.clone(), theme::soft()),
                Span::styled(
                    format!("  {}", entry.detail.as_deref().unwrap_or("")),
                    theme::muted(),
                ),
            ]),
            LogKind::NotFound => Line::from(vec![
                Span::styled("  ✗ ", Style::default().fg(theme::RED)),
                Span::styled(entry.text.clone(), theme::text()),
                Span::styled(
                    format!("  ({})", entry.detail.as_deref().unwrap_or("")),
                    theme::muted(),
                ),
            ]),
            LogKind::DoneOk => Line::from(vec![
                Span::styled("✓ ", theme::ok_style()),
                Span::styled(entry.text.clone(), theme::ok_style()),
            ]),
            LogKind::DoneErr => Line::from(vec![
                Span::styled("✗ ", theme::err_style()),
                Span::styled(entry.text.clone(), theme::err_style()),
            ]),
        })
        .collect();

    f.render_widget(Paragraph::new(lines).block(block), area);
}

fn render_outcome(f: &mut Frame, area: Rect, runner: &RunnerState, s: &super::i18n::Strings) {
    let Some(res) = &runner.outcome else {
        return;
    };
    let (title, style, body) = match res {
        Ok(out) if out.all_ok => {
            let build = out
                .build_number
                .map(|b| format!("CS2 build {b}"))
                .unwrap_or_else(|| "unknown build".to_string());
            (
                s.runner_title_ok,
                theme::ok_style(),
                format!(
                    "✓ {build} · {} files ({} classes, {} enums, {} methods, {} interfaces) · {}/{} patterns · written to {}",
                    out.files_emitted,
                    out.classes_count,
                    out.enums_count,
                    out.methods_count,
                    out.interfaces_count,
                    out.patterns_found,
                    out.patterns_total,
                    out.output_dir.display()
                ),
            )
        }
        Ok(out) => (
            s.runner_title_fail,
            theme::err_style(),
            format!(
                "✗ Dump completed with failed checks ({} files, {}/{} patterns) — press [4] to inspect Report.",
                out.files_emitted, out.patterns_found, out.patterns_total
            ),
        ),
        Err(msg) => (s.runner_title_fail, theme::err_style(), format!("✗ {msg}")),
    };

    let block = theme::card(title, true).padding(Padding::horizontal(1));
    f.render_widget(
        Paragraph::new(Line::from(Span::styled(body, style)))
            .wrap(Wrap { trim: true })
            .block(block),
        area,
    );
}
