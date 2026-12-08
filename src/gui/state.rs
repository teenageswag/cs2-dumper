//! Reactive state and background pipeline orchestration for the Native Shell GUI.

use std::path::PathBuf;

use nsh_core::prelude::*;
use tokio::sync::mpsc;

use crate::cli_output;
use crate::config::{AppConfig, LogVerbosity};
use crate::console;
use crate::events::{CancelToken, DumpEvent, is_cancelled_error};
use crate::pipeline;
use crate::process_probe::{self, ProcessStatus};

const MAX_LOG_LINES: usize = 2000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusKind {
    Idle,
    Running,
    Cancelling,
    Ok,
    Warn,
    Err,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogKind {
    Section,
    Kv,
    Ok,
    Warn,
    Err,
    Found,
    NotFound,
    DoneOk,
    DoneErr,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogLine {
    pub id: u64,
    pub kind: LogKind,
    pub prefix: &'static str,
    pub text: String,
    pub detail: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LogFilter {
    #[default]
    Important,
    All,
    WarnErr,
}

impl LogFilter {
    pub fn next(self) -> Self {
        match self {
            Self::Important => Self::All,
            Self::All => Self::WarnErr,
            Self::WarnErr => Self::Important,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Important => "IMPORTANT",
            Self::All => "ALL",
            Self::WarnErr => "WARN/ERR",
        }
    }

    pub fn accepts(self, kind: LogKind) -> bool {
        match self {
            Self::All => true,
            Self::Important => !matches!(kind, LogKind::Found),
            Self::WarnErr => matches!(
                kind,
                LogKind::Warn | LogKind::Err | LogKind::NotFound | LogKind::DoneErr
            ),
        }
    }
}

#[derive(Clone, Copy)]
pub struct GuiState {
    pub cfg: Signal<AppConfig>,
    pub cfg_path: Signal<String>,
    pub running: Signal<bool>,
    pub cancelling: Signal<bool>,
    pub status_kind: Signal<StatusKind>,
    pub status_text: Signal<String>,
    pub stage_name: Signal<String>,
    pub progress_done: Signal<usize>,
    pub progress_total: Signal<usize>,
    pub progress_label: Signal<String>,
    pub logs: Signal<Vec<LogLine>>,
    pub log_filter: Signal<LogFilter>,
    pub proc_status: Signal<ProcessStatus>,
    pub elevated: bool,
    next_log_id: Stored<u64>,
    cancel_token: Stored<Option<CancelToken>>,
}

impl Default for GuiState {
    fn default() -> Self {
        Self::new()
    }
}

impl GuiState {
    pub fn new() -> Self {
        let default_path = AppConfig::default_path();
        let cfg = AppConfig::load_or_default(&default_path).unwrap_or_default();
        let proc_status = process_probe::probe_process(&cfg.process_name);
        let elevated = console::is_elevated();

        let initial_logs = vec![LogLine {
            id: 1,
            kind: LogKind::Kv,
            prefix: "--",
            text: format!(
                "cs2-sdk v{} ready | config: {}",
                env!("CARGO_PKG_VERSION"),
                default_path.display()
            ),
            detail: None,
        }];

        Self {
            cfg: signal(cfg),
            cfg_path: signal(default_path.display().to_string()),
            running: signal(false),
            cancelling: signal(false),
            status_kind: signal(StatusKind::Idle),
            status_text: signal("IDLE".to_string()),
            stage_name: signal("IDLE".to_string()),
            progress_done: signal(0),
            progress_total: signal(0),
            progress_label: signal(String::new()),
            logs: signal(initial_logs),
            log_filter: signal(LogFilter::Important),
            proc_status: signal(proc_status),
            elevated,
            next_log_id: stored(2),
            cancel_token: stored(None),
        }
    }

    pub fn update_cfg(&self, f: impl FnOnce(&mut AppConfig)) {
        if self.running.get_untracked() {
            return;
        }
        self.cfg.update(f);
        self.save_cfg();
    }

    pub fn save_cfg(&self) {
        let path_str = self.cfg_path.get_untracked();
        let trimmed = path_str.trim();
        if trimmed.is_empty() {
            return;
        }
        let path = PathBuf::from(trimmed);
        let cfg = self.cfg.get_untracked();
        if let Err(e) = cfg.save(&path) {
            self.push_log(
                LogKind::Warn,
                "WRN",
                format!("config save failed: {e}"),
                None,
            );
        }
    }

    pub fn reload_cfg(&self) {
        if self.running.get_untracked() {
            return;
        }
        let path_str = self.cfg_path.get_untracked();
        let trimmed = path_str.trim();
        let path = if trimmed.is_empty() {
            AppConfig::default_path()
        } else {
            PathBuf::from(trimmed)
        };
        match AppConfig::load_or_default(&path) {
            Ok(loaded) => {
                let proc_name = loaded.process_name.clone();
                batch(|| {
                    self.cfg.set(loaded);
                    self.status_kind.set(StatusKind::Ok);
                    self.status_text.set(format!("LOADED {}", path.display()));
                });
                self.push_log(
                    LogKind::Ok,
                    "OK",
                    format!("loaded config {}", path.display()),
                    None,
                );
                self.refresh_probe_for(proc_name);
            }
            Err(e) => {
                batch(|| {
                    self.status_kind.set(StatusKind::Err);
                    self.status_text.set(format!("CONFIG ERROR: {e}"));
                });
                self.push_log(
                    LogKind::Err,
                    "ERR",
                    format!("config load failed: {e}"),
                    None,
                );
            }
        }
    }

    pub fn cycle_verbosity(&self) {
        self.update_cfg(|c| {
            c.verbosity = c.verbosity.next();
        });
    }

    pub fn cycle_log_filter(&self) {
        self.log_filter.update(|f| *f = f.next());
    }

    pub fn clear_logs(&self) {
        self.logs.set(Vec::new());
    }

    pub fn refresh_probe(&self) {
        let proc_name = self.cfg.with_untracked(|c| c.process_name.clone());
        self.refresh_probe_for(proc_name);
    }

    fn refresh_probe_for(&self, proc_name: String) {
        let proc_sig = self.proc_status;
        spawn(async move {
            if let Ok(status) = blocking(move || process_probe::probe_process(&proc_name)).await
                && proc_sig.get_untracked() != status
            {
                proc_sig.set(status);
            }
        });
    }

    pub fn push_log(
        &self,
        kind: LogKind,
        prefix: &'static str,
        text: String,
        detail: Option<String>,
    ) {
        let id = self.next_log_id.with(|n| {
            let cur = *n;
            *n += 1;
            cur
        });
        self.logs.update(|list| {
            list.push(LogLine {
                id,
                kind,
                prefix,
                text,
                detail,
            });
            if list.len() > MAX_LOG_LINES {
                let excess = list.len() - MAX_LOG_LINES;
                list.drain(0..excess);
            }
        });
    }

    pub fn apply_event(&self, ev: DumpEvent) {
        match ev {
            DumpEvent::Banner | DumpEvent::Divider => {}
            DumpEvent::Cue(cue) => {
                let sound = self.cfg.with_untracked(|c| c.sound);
                if sound {
                    cli_output::init(false);
                    cli_output::play_cue(cue);
                }
            }
            DumpEvent::Section(title) => {
                batch(|| {
                    self.stage_name.set(title.clone());
                    self.status_text.set(format!("RUNNING: {title}"));
                });
                self.push_log(LogKind::Section, "==", title, None);
            }
            DumpEvent::Kv { key, value } => {
                self.push_log(LogKind::Kv, "  ", format!("{key:<18} {value}"), None);
            }
            DumpEvent::Ok(msg) => {
                self.push_log(LogKind::Ok, "OK", msg, None);
            }
            DumpEvent::Warn(msg) => {
                self.push_log(LogKind::Warn, "WRN", msg, None);
            }
            DumpEvent::Err(msg) => {
                self.push_log(LogKind::Err, "ERR", msg, None);
            }
            DumpEvent::Progress { done, total, label } => {
                batch(|| {
                    self.progress_done.set(done);
                    self.progress_total.set(total);
                    self.progress_label.set(label);
                });
            }
            DumpEvent::ProgressClear => {
                self.progress_label.set(String::new());
            }
            DumpEvent::Found { name, addr, detail } => {
                self.push_log(
                    LogKind::Found,
                    "[+]",
                    format!("{name:<40} 0x{addr:012X}"),
                    Some(detail),
                );
            }
            DumpEvent::NotFound { name, reason } => {
                self.push_log(LogKind::NotFound, "[-]", name, Some(reason));
            }
            DumpEvent::Done { ok, msg } => {
                self.push_log(
                    if ok {
                        LogKind::DoneOk
                    } else {
                        LogKind::DoneErr
                    },
                    if ok { "OK" } else { "ERR" },
                    msg,
                    None,
                );
            }
        }
    }

    pub fn start_dump(&self) {
        self.start_operation(false);
    }

    pub fn start_diagnose(&self) {
        self.start_operation(true);
    }

    fn start_operation(&self, diagnose_only: bool) {
        if self.running.get_untracked() {
            return;
        }

        let cfg = self.cfg.get_untracked();
        let token = CancelToken::new();
        self.cancel_token.replace(Some(token.clone()));

        let (tx, mut rx) = mpsc::unbounded_channel::<DumpEvent>();
        let op_label = if diagnose_only {
            "SCHEMA DIAGNOSTICS"
        } else {
            "SDK DUMP"
        };

        batch(|| {
            self.running.set(true);
            self.cancelling.set(false);
            self.status_kind.set(StatusKind::Running);
            self.status_text.set(format!("RUNNING: {op_label}"));
            self.stage_name.set(op_label.to_string());
            self.progress_done.set(0);
            self.progress_total.set(0);
            self.progress_label.set(String::new());
            self.logs.set(Vec::new());
        });

        let state = *self;
        let worker_cfg = cfg.clone();
        let handle = blocking(move || -> anyhow::Result<RunSummary> {
            let mut emit = |ev: DumpEvent| {
                let _ = tx.send(ev);
            };
            if diagnose_only {
                let diag = pipeline::run_diagnose_schemas(&worker_cfg, false, &token, &mut emit)?;
                Ok(RunSummary::Diagnose {
                    scopes: diag.type_scopes.len(),
                    globals: diag.global_scopes.len(),
                })
            } else {
                let out = pipeline::run_dump(&worker_cfg, false, &token, &mut emit)?;
                Ok(RunSummary::Dump(out))
            }
        });

        spawn(async move {
            while let Some(first) = rx.recv().await {
                batch(|| {
                    state.apply_event(first);
                    while let Ok(more) = rx.try_recv() {
                        state.apply_event(more);
                    }
                });
            }

            let finished = handle.await;
            state.cancel_token.replace(None);

            match finished {
                Ok(Ok(RunSummary::Dump(out))) => {
                    let msg = if out.all_ok {
                        format!(
                            "DONE: {} files, {}/{} patterns -> {}",
                            out.files_emitted,
                            out.patterns_found,
                            out.patterns_total,
                            out.output_dir.display()
                        )
                    } else {
                        format!(
                            "DONE WITH FAILURES: {} files, {}/{} patterns",
                            out.files_emitted, out.patterns_found, out.patterns_total
                        )
                    };
                    batch(|| {
                        state.running.set(false);
                        state.cancelling.set(false);
                        state.stage_name.set("DONE".to_string());
                        state.status_kind.set(if out.all_ok {
                            StatusKind::Ok
                        } else {
                            StatusKind::Err
                        });
                        state.status_text.set(msg);
                    });
                }
                Ok(Ok(RunSummary::Diagnose { scopes, globals })) => {
                    let msg = format!("DIAGNOSE OK: {scopes} type scopes, {globals} global scopes");
                    batch(|| {
                        state.running.set(false);
                        state.cancelling.set(false);
                        state.stage_name.set("DONE".to_string());
                        state.status_kind.set(StatusKind::Ok);
                        state.status_text.set(msg);
                    });
                }
                Ok(Err(err)) if is_cancelled_error(&err) => {
                    batch(|| {
                        state.running.set(false);
                        state.cancelling.set(false);
                        state.stage_name.set("CANCELLED".to_string());
                        state.status_kind.set(StatusKind::Warn);
                        state.status_text.set("CANCELLED".to_string());
                    });
                    state.push_log(
                        LogKind::Warn,
                        "WRN",
                        "operation cancelled by user".to_string(),
                        None,
                    );
                }
                Ok(Err(err)) => {
                    let detail = format!("{err:#}");
                    batch(|| {
                        state.running.set(false);
                        state.cancelling.set(false);
                        state.stage_name.set("ERROR".to_string());
                        state.status_kind.set(StatusKind::Err);
                        state.status_text.set(format!("ERROR: {detail}"));
                    });
                    state.push_log(LogKind::DoneErr, "ERR", detail, None);
                }
                Err(join_err) => {
                    let detail = format!("worker panicked: {join_err}");
                    batch(|| {
                        state.running.set(false);
                        state.cancelling.set(false);
                        state.stage_name.set("ERROR".to_string());
                        state.status_kind.set(StatusKind::Err);
                        state.status_text.set(format!("ERROR: {detail}"));
                    });
                    state.push_log(LogKind::DoneErr, "ERR", detail, None);
                }
            }
        });
    }

    pub fn cancel_run(&self) {
        if !self.running.get_untracked() || self.cancelling.get_untracked() {
            return;
        }
        let cancelled = self.cancel_token.with(|slot| {
            if let Some(tok) = slot.as_ref() {
                tok.cancel();
                true
            } else {
                false
            }
        });
        if cancelled {
            batch(|| {
                self.cancelling.set(true);
                self.status_kind.set(StatusKind::Warn);
                self.status_text.set("CANCELLING...".to_string());
            });
            self.push_log(
                LogKind::Warn,
                "WRN",
                "cancellation requested".to_string(),
                None,
            );
        }
    }
}

enum RunSummary {
    Dump(pipeline::DumpOutcome),
    Diagnose { scopes: usize, globals: usize },
}

pub fn verbosity_label(v: LogVerbosity) -> &'static str {
    match v {
        LogVerbosity::Warn => "WARN",
        LogVerbosity::Info => "INFO",
        LogVerbosity::Debug => "DEBUG",
        LogVerbosity::Trace => "TRACE",
    }
}

pub fn format_progress_line(
    running: bool,
    stage: &str,
    done: usize,
    total: usize,
    label: &str,
) -> String {
    const BAR_WIDTH: usize = 20;
    if total > 0 {
        let ratio = (done as f32 / total as f32).clamp(0.0, 1.0);
        let filled = ((ratio * BAR_WIDTH as f32).round() as usize).min(BAR_WIDTH);
        let bar = format!("[{}{}]", "#".repeat(filled), "-".repeat(BAR_WIDTH - filled));
        if label.is_empty() {
            format!("{bar} {:5.1}% {done}/{total}", ratio * 100.0)
        } else {
            format!("{bar} {:5.1}% {done}/{total} {label}", ratio * 100.0)
        }
    } else if running {
        format!("[{}] {stage}", "=".repeat(BAR_WIDTH))
    } else {
        format!("[{}] {stage}", "-".repeat(BAR_WIDTH))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_bar_formats_idle_running_and_counted_states() {
        assert_eq!(
            format_progress_line(false, "IDLE", 0, 0, ""),
            "[--------------------] IDLE"
        );
        assert_eq!(
            format_progress_line(true, "Attach", 0, 0, ""),
            "[====================] Attach"
        );
        assert_eq!(
            format_progress_line(true, "Patterns", 50, 100, "CreateMove"),
            "[##########----------]  50.0% 50/100 CreateMove"
        );
    }

    #[test]
    fn log_filter_cycles_and_filters_entries() {
        let f = LogFilter::Important;
        assert!(f.accepts(LogKind::Ok));
        assert!(!f.accepts(LogKind::Found));
        assert!(f.accepts(LogKind::Err));

        let f = f.next();
        assert_eq!(f, LogFilter::All);
        assert!(f.accepts(LogKind::Found));

        let f = f.next();
        assert_eq!(f, LogFilter::WarnErr);
        assert!(!f.accepts(LogKind::Ok));
        assert!(f.accepts(LogKind::Warn));
        assert!(f.accepts(LogKind::NotFound));
        assert_eq!(f.next(), LogFilter::Important);
    }
}
