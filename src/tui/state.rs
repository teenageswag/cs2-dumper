//! Application state model for the interactive TUI.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::analysis::SchemaDiagnostics;
use crate::config::AppConfig;
use crate::pipeline::DumpOutcome;
use crate::process_probe::{self, ProcessStatus};
use crate::ui::UiEvent;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Dashboard,
    Settings,
    Diagnostics,
    Report,
}

impl Tab {
    pub const ALL: [Tab; 4] = [Tab::Dashboard, Tab::Settings, Tab::Diagnostics, Tab::Report];

    pub fn next(self) -> Self {
        match self {
            Tab::Dashboard => Tab::Settings,
            Tab::Settings => Tab::Diagnostics,
            Tab::Diagnostics => Tab::Report,
            Tab::Report => Tab::Dashboard,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Tab::Dashboard => Tab::Report,
            Tab::Settings => Tab::Dashboard,
            Tab::Diagnostics => Tab::Settings,
            Tab::Report => Tab::Diagnostics,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DashboardAction {
    StartDump,
    RunDiagnostics,
    OpenSettings,
    OpenOutputDir,
    Quit,
}

impl DashboardAction {
    pub const ALL: [DashboardAction; 5] = [
        DashboardAction::StartDump,
        DashboardAction::RunDiagnostics,
        DashboardAction::OpenSettings,
        DashboardAction::OpenOutputDir,
        DashboardAction::Quit,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StageStatus {
    Pending,
    Running,
    Done,
    Failed,
    Skipped,
}

#[derive(Clone, Debug)]
pub struct PipelineStage {
    pub id: &'static str,
    pub label: &'static str,
    pub status: StageStatus,
    pub started_at: Option<Instant>,
    pub elapsed: Option<Duration>,
}

impl PipelineStage {
    fn new(id: &'static str, label: &'static str) -> Self {
        Self {
            id,
            label,
            status: StageStatus::Pending,
            started_at: None,
            elapsed: None,
        }
    }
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

#[derive(Clone, Debug)]
pub struct LogEntry {
    pub kind: LogKind,
    pub text: String,
    pub detail: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogFilter {
    Important,
    All,
    WarnErr,
}

impl LogFilter {
    pub fn next(self) -> Self {
        match self {
            LogFilter::Important => LogFilter::All,
            LogFilter::All => LogFilter::WarnErr,
            LogFilter::WarnErr => LogFilter::Important,
        }
    }

    pub fn accepts(self, kind: LogKind) -> bool {
        match self {
            LogFilter::All => true,
            LogFilter::Important => !matches!(kind, LogKind::Found),
            LogFilter::WarnErr => matches!(
                kind,
                LogKind::Warn | LogKind::Err | LogKind::NotFound | LogKind::DoneErr
            ),
        }
    }
}

/// Live state for the background dump runner overlay.
pub struct RunnerState {
    pub active: bool,
    pub running: bool,
    pub stages: Vec<PipelineStage>,
    pub current_stage: Option<usize>,
    pub progress_done: usize,
    pub progress_total: usize,
    pub progress_label: String,
    pub logs: Vec<LogEntry>,
    pub log_filter: LogFilter,
    pub scroll: usize,
    pub auto_scroll: bool,
    pub started_at: Instant,
    pub finished_at: Option<Instant>,
    pub outcome: Option<Result<DumpOutcome, String>>,
}

impl RunnerState {
    pub fn fresh(cfg: &AppConfig) -> Self {
        let mut stages = vec![
            PipelineStage::new("attach", "Attach"),
            PipelineStage::new("schemas", "Schemas & VTables"),
            PipelineStage::new("patterns", "Patterns"),
            PipelineStage::new("sdk", "C++23 SDK"),
            PipelineStage::new("checks", "Self-Checks"),
        ];
        if cfg.skip_offsets {
            stages[1].status = StageStatus::Skipped;
        }
        if cfg.skip_patterns {
            stages[2].status = StageStatus::Skipped;
        }
        Self {
            active: true,
            running: true,
            stages,
            current_stage: None,
            progress_done: 0,
            progress_total: 0,
            progress_label: String::new(),
            logs: Vec::new(),
            log_filter: LogFilter::Important,
            scroll: 0,
            auto_scroll: true,
            started_at: Instant::now(),
            finished_at: None,
            outcome: None,
        }
    }

    pub fn filtered_logs(&self) -> Vec<&LogEntry> {
        self.logs
            .iter()
            .filter(|e| self.log_filter.accepts(e.kind))
            .collect()
    }

    fn enter_stage(&mut self, idx: usize) {
        if let Some(prev) = self.current_stage
            && prev != idx
            && let Some(st) = self.stages.get_mut(prev)
            && st.status == StageStatus::Running
        {
            st.status = StageStatus::Done;
            if let Some(s) = st.started_at {
                st.elapsed = Some(s.elapsed());
            }
        }
        if let Some(st) = self.stages.get_mut(idx) {
            st.status = StageStatus::Running;
            st.started_at = Some(Instant::now());
        }
        self.current_stage = Some(idx);
    }

    pub fn apply_event(&mut self, ev: UiEvent) {
        match ev {
            UiEvent::Section(title) => {
                let lower = title.to_ascii_lowercase();
                if lower.starts_with("attach") {
                    self.enter_stage(0);
                } else if lower.starts_with("offsets") {
                    self.enter_stage(1);
                } else if lower.starts_with("patterns") {
                    self.enter_stage(2);
                } else if lower.contains("sdk generation") {
                    self.enter_stage(3);
                } else if lower.starts_with("self-checks") {
                    self.enter_stage(4);
                }
                self.logs.push(LogEntry {
                    kind: LogKind::Section,
                    text: title,
                    detail: None,
                });
            }
            UiEvent::Kv { key, value } => {
                self.logs.push(LogEntry {
                    kind: LogKind::Kv,
                    text: key,
                    detail: Some(value),
                });
            }
            UiEvent::Ok(msg) => {
                self.logs.push(LogEntry {
                    kind: LogKind::Ok,
                    text: msg,
                    detail: None,
                });
            }
            UiEvent::Warn(msg) => {
                self.logs.push(LogEntry {
                    kind: LogKind::Warn,
                    text: msg,
                    detail: None,
                });
            }
            UiEvent::Err(msg) => {
                if let Some(cur) = self.current_stage
                    && let Some(st) = self.stages.get_mut(cur)
                {
                    st.status = StageStatus::Failed;
                }
                self.logs.push(LogEntry {
                    kind: LogKind::Err,
                    text: msg,
                    detail: None,
                });
            }
            UiEvent::Progress { done, total, label } => {
                self.progress_done = done;
                self.progress_total = total;
                self.progress_label = label;
            }
            UiEvent::ProgressClear => {}
            UiEvent::Found { name, addr, detail } => {
                self.logs.push(LogEntry {
                    kind: LogKind::Found,
                    text: format!("{name:<40} 0x{addr:012X}"),
                    detail: Some(detail),
                });
            }
            UiEvent::NotFound { name, reason } => {
                self.logs.push(LogEntry {
                    kind: LogKind::NotFound,
                    text: name,
                    detail: Some(reason),
                });
            }
            UiEvent::Divider => {}
            UiEvent::Done { ok, msg } => {
                if let Some(cur) = self.current_stage
                    && let Some(st) = self.stages.get_mut(cur)
                    && st.status == StageStatus::Running
                {
                    st.status = if ok { StageStatus::Done } else { StageStatus::Failed };
                    if let Some(s) = st.started_at {
                        st.elapsed = Some(s.elapsed());
                    }
                }
                self.logs.push(LogEntry {
                    kind: if ok { LogKind::DoneOk } else { LogKind::DoneErr },
                    text: msg,
                    detail: None,
                });
            }
        }
    }

    pub fn finish(&mut self, res: Result<DumpOutcome, String>) {
        self.running = false;
        self.finished_at = Some(Instant::now());
        if let Some(cur) = self.current_stage
            && let Some(st) = self.stages.get_mut(cur)
            && st.status == StageStatus::Running
        {
            st.status = if res.as_ref().map(|o| o.all_ok).unwrap_or(false) {
                StageStatus::Done
            } else {
                StageStatus::Failed
            };
            if let Some(s) = st.started_at {
                st.elapsed = Some(s.elapsed());
            }
        }
        if let Err(err_msg) = &res {
            self.logs.push(LogEntry {
                kind: LogKind::DoneErr,
                text: format!("Error: {err_msg}"),
                detail: None,
            });
        }
        self.outcome = Some(res);
    }
}

/// Summary parsed from `<output>/manifest.json` and `<output>/.state/status.json`.
#[derive(Clone, Debug, Default)]
pub struct LastDumpSummary {
    pub present: bool,
    pub generated_at: String,
    pub build_number: Option<u64>,
    pub header_only: bool,
    pub per_class_headers: bool,
    pub files: u64,
    pub modules: u64,
    pub classes: u64,
    pub enums: u64,
    pub methods: u64,
    pub interfaces: u64,
    pub sig_found: u64,
    pub sig_total: u64,
    pub checks_ok: bool,
    pub checks_pass: u64,
    pub checks_warn: u64,
    pub checks_fail: u64,
    pub client_version: Option<String>,
    pub patch_version: Option<String>,
}

#[derive(Clone, Debug)]
pub struct CheckItemReport {
    pub name: String,
    pub status: String,
    pub detail: String,
    pub items: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct ReportData {
    pub present: bool,
    pub build_number: Option<u64>,
    pub client_version: Option<String>,
    pub patch_version: Option<String>,
    pub checks: Vec<CheckItemReport>,
    pub skipped_methods: usize,
    pub unresolved_bases: usize,
    pub shadowed_fields: usize,
    pub out_of_bounds_fields: usize,
}

#[derive(Clone, Debug)]
pub struct InputModal {
    pub title: String,
    pub field_idx: usize,
    pub buffer: String,
}

#[derive(Clone, Debug)]
pub struct Toast {
    pub message: String,
    pub is_error: bool,
    pub expires_at: Instant,
}

pub enum WorkerMessage {
    Ui(UiEvent),
    DumpFinished(Result<DumpOutcome, String>),
    DiagFinished(Result<SchemaDiagnostics, String>),
}

pub struct AppState {
    pub cfg: AppConfig,
    pub cfg_path: PathBuf,
    pub tab: Tab,
    pub dashboard_idx: usize,
    pub settings_idx: usize,
    pub diag_scroll: usize,
    pub report_idx: usize,

    pub elevated: bool,
    pub proc_status: ProcessStatus,
    pub last_probe: Instant,
    pub tick: usize,

    pub summary: LastDumpSummary,
    pub report: ReportData,
    pub diag_running: bool,
    pub diag_result: Option<Result<SchemaDiagnostics, String>>,

    pub runner: Option<RunnerState>,
    pub worker_rx: Option<Receiver<WorkerMessage>>,
    pub modal: Option<InputModal>,
    pub toast: Option<Toast>,
    pub should_quit: bool,
}

impl AppState {
    pub fn new(cfg: AppConfig, cfg_path: PathBuf, elevated: bool) -> Self {
        let proc_status = process_probe::probe_process(&cfg.process_name);
        let (summary, report) = load_disk_reports(&cfg.output);
        Self {
            cfg,
            cfg_path,
            tab: Tab::Dashboard,
            dashboard_idx: 0,
            settings_idx: 0,
            diag_scroll: 0,
            report_idx: 0,
            elevated,
            proc_status,
            last_probe: Instant::now(),
            tick: 0,
            summary,
            report,
            diag_running: false,
            diag_result: None,
            runner: None,
            worker_rx: None,
            modal: None,
            toast: None,
            should_quit: false,
        }
    }

    pub fn is_busy(&self) -> bool {
        self.diag_running || self.runner.as_ref().map(|r| r.running).unwrap_or(false)
    }

    pub fn set_toast(&mut self, msg: impl Into<String>, is_error: bool) {
        self.toast = Some(Toast {
            message: msg.into(),
            is_error,
            expires_at: Instant::now() + Duration::from_secs(3),
        });
    }

    pub fn refresh_reports(&mut self) {
        let (summary, report) = load_disk_reports(&self.cfg.output);
        self.summary = summary;
        self.report = report;
        if !self.report.checks.is_empty() && self.report_idx >= self.report.checks.len() {
            self.report_idx = self.report.checks.len() - 1;
        }
    }

    pub fn refresh_probe_if_due(&mut self) {
        if self.last_probe.elapsed() >= Duration::from_millis(1500) {
            self.proc_status = process_probe::probe_process(&self.cfg.process_name);
            self.last_probe = Instant::now();
        }
        if let Some(t) = &self.toast
            && Instant::now() >= t.expires_at
        {
            self.toast = None;
        }
    }

    pub fn save_config_auto(&mut self, msg: &'static str) {
        match self.cfg.save(&self.cfg_path) {
            Ok(()) => self.set_toast(msg, false),
            Err(e) => self.set_toast(format!("Failed to save config: {e}"), true),
        }
    }
}

pub fn load_disk_reports(out_dir: &Path) -> (LastDumpSummary, ReportData) {
    let mut summary = LastDumpSummary::default();
    let mut report = ReportData::default();

    if let Ok(raw) = fs::read_to_string(out_dir.join("manifest.json"))
        && let Ok(v) = serde_json::from_str::<Value>(&raw)
    {
        summary.present = true;
        summary.generated_at = v
            .get("generated_at")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .chars()
            .take(19)
            .collect::<String>()
            .replace('T', " ");
        summary.build_number = v.get("build_number").and_then(|x| x.as_u64());
        summary.header_only = v
            .get("header_only")
            .and_then(|x| x.as_bool())
            .unwrap_or(false);
        summary.per_class_headers = v
            .get("per_class_headers")
            .and_then(|x| x.as_bool())
            .unwrap_or(false);
        summary.checks_ok = v
            .get("checks_ok")
            .and_then(|x| x.as_bool())
            .unwrap_or(true);
        if let Some(sc) = v.get("sdk_counts") {
            summary.files = sc.get("files").and_then(|x| x.as_u64()).unwrap_or(0);
            summary.modules = sc.get("modules").and_then(|x| x.as_u64()).unwrap_or(0);
            summary.classes = sc.get("classes").and_then(|x| x.as_u64()).unwrap_or(0);
            summary.enums = sc.get("enums").and_then(|x| x.as_u64()).unwrap_or(0);
            summary.methods = sc.get("methods").and_then(|x| x.as_u64()).unwrap_or(0);
            summary.interfaces = sc.get("interfaces").and_then(|x| x.as_u64()).unwrap_or(0);
        }
        if let Some(sig) = v.get("signature_counts") {
            summary.sig_found = sig.get("found").and_then(|x| x.as_u64()).unwrap_or(0);
            summary.sig_total = sig.get("total").and_then(|x| x.as_u64()).unwrap_or(0);
        }
        if let Some(br) = v.get("build_report") {
            report.skipped_methods = br
                .get("skipped_methods")
                .and_then(|x| x.as_array())
                .map(|a| a.len())
                .unwrap_or(0);
            report.unresolved_bases = br
                .get("unresolved_bases")
                .and_then(|x| x.as_array())
                .map(|a| a.len())
                .unwrap_or(0);
            report.shadowed_fields = br
                .get("shadowed_fields_diff_offset")
                .and_then(|x| x.as_array())
                .map(|a| a.len())
                .unwrap_or(0);
            report.out_of_bounds_fields = br
                .get("out_of_bounds_fields")
                .and_then(|x| x.as_array())
                .map(|a| a.len())
                .unwrap_or(0);
        }
    }

    if let Ok(raw) = fs::read_to_string(out_dir.join(".state").join("status.json"))
        && let Ok(v) = serde_json::from_str::<Value>(&raw)
    {
        report.present = true;
        report.build_number = v.get("build_number").and_then(|x| x.as_u64());
        report.client_version = v
            .get("client_version")
            .and_then(|x| x.as_str())
            .map(str::to_string);
        report.patch_version = v
            .get("patch_version")
            .and_then(|x| x.as_str())
            .map(str::to_string);
        summary.client_version = report.client_version.clone();
        summary.patch_version = report.patch_version.clone();
        if let Some(sum) = v.get("summary") {
            summary.checks_pass = sum.get("pass").and_then(|x| x.as_u64()).unwrap_or(0);
            summary.checks_warn = sum.get("warn").and_then(|x| x.as_u64()).unwrap_or(0);
            summary.checks_fail = sum.get("fail").and_then(|x| x.as_u64()).unwrap_or(0);
        }
        if let Some(arr) = v.get("checks").and_then(|x| x.as_array()) {
            for c in arr {
                let name = c
                    .get("name")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string();
                let status = c
                    .get("status")
                    .and_then(|x| x.as_str())
                    .unwrap_or("pass")
                    .to_string();
                let detail = c
                    .get("detail")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string();
                let items = c
                    .get("items")
                    .and_then(|x| x.as_array())
                    .map(|xs| xs.iter().map(|it| it.to_string()).collect())
                    .unwrap_or_default();
                report.checks.push(CheckItemReport {
                    name,
                    status,
                    detail,
                    items,
                });
            }
        }
    }

    (summary, report)
}
