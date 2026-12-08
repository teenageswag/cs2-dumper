//! Dual-mode terminal UI & structured event bus for `cs2-sdk`.
//!
//! - In **headless / `--run` mode** (no sink registered), renders clean ANSI
//!   output directly to stdout with Windows 10+ VT processing.
//! - In **interactive TUI mode** (`set_sink(Some(tx))`), forwards every UI call
//!   as a structured [`UiEvent`] over an `mpsc::Sender` so the TUI renders
//!   live progress bars, pipeline steppers, and scrollable logs at 60 FPS
//!   without any raw stdout corruption.

use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Mutex, OnceLock};

// ---------------------------------------------------------------------------
// Structured events for interactive TUI sink
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub enum UiEvent {
    Section(String),
    Kv { key: String, value: String },
    Ok(String),
    Warn(String),
    Err(String),
    Progress { done: usize, total: usize, label: String },
    ProgressClear,
    Found { name: String, addr: u64, detail: String },
    NotFound { name: String, reason: String },
    Divider,
    Done { ok: bool, msg: String },
}

static SINK: OnceLock<Mutex<Option<Sender<UiEvent>>>> = OnceLock::new();

/// Install or clear the live TUI event sink.
pub fn set_sink(sink: Option<Sender<UiEvent>>) {
    let lock = SINK.get_or_init(|| Mutex::new(None));
    if let Ok(mut guard) = lock.lock() {
        *guard = sink;
    }
}

fn emit_event(ev: UiEvent) -> bool {
    let Some(lock) = SINK.get() else {
        return false;
    };
    let Ok(guard) = lock.lock() else {
        return false;
    };
    if let Some(tx) = guard.as_ref() {
        let _ = tx.send(ev);
        return true;
    }
    false
}

// ---------------------------------------------------------------------------
// ANSI palette (for headless `--run` stdout mode)
// ---------------------------------------------------------------------------

pub const RESET: &str = "\x1b[0m";
pub const DIM: &str = "\x1b[2m";
pub const BOLD: &str = "\x1b[1m";

pub const FG_WHITE: &str = "\x1b[97m";
pub const FG_GRAY: &str = "\x1b[38;5;245m";
pub const FG_SOFT: &str = "\x1b[38;5;250m";
pub const FG_GREEN: &str = "\x1b[38;5;114m";
pub const FG_RED: &str = "\x1b[38;5;203m";
pub const FG_YELLOW: &str = "\x1b[38;5;222m";
/// Brand accent — the same gold as cs2-sdk.com (#fbac18) and the icon.
pub const FG_GOLD: &str = "\x1b[38;5;214m";
pub const FG_RULE: &str = "\x1b[38;5;238m";

// smooth / rounded glyphs only
pub const BULLET: &str = "•";
pub const ARROW: &str = "›";
pub const CHECK: &str = "✓";
pub const CROSS: &str = "✗";
pub const WARN: &str = "!";

pub const HLINE: &str = "─";

static NO_SOUND: AtomicBool = AtomicBool::new(false);

/// Enable Windows 10+ virtual-terminal processing and configure sound cues.
pub fn init(no_sound: bool) {
    NO_SOUND.store(no_sound, Ordering::Relaxed);
    #[cfg(windows)]
    enable_vt();
}

pub fn set_sound_enabled(enabled: bool) {
    NO_SOUND.store(!enabled, Ordering::Relaxed);
}

#[cfg(windows)]
fn enable_vt() {
    use std::os::raw::c_void;
    type Dword = u32;
    type Handle = *mut c_void;
    const STD_OUTPUT_HANDLE: i32 = -11;
    const ENABLE_VIRTUAL_TERMINAL_PROCESSING: Dword = 0x0004;
    unsafe extern "system" {
        fn GetStdHandle(h: i32) -> Handle;
        fn GetConsoleMode(h: Handle, m: *mut Dword) -> i32;
        fn SetConsoleMode(h: Handle, m: Dword) -> i32;
        fn SetConsoleOutputCP(cp: u32) -> i32;
    }
    unsafe {
        SetConsoleOutputCP(65001); // UTF-8 for the smooth glyphs
        let h = GetStdHandle(STD_OUTPUT_HANDLE);
        if !h.is_null() {
            let mut mode: Dword = 0;
            if GetConsoleMode(h, &mut mode) != 0 {
                SetConsoleMode(h, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Sound
// ---------------------------------------------------------------------------

#[cfg(windows)]
fn beep(freq: u32, ms: u32) {
    unsafe extern "system" {
        fn Beep(freq: u32, dur: u32) -> i32;
    }
    unsafe {
        let _ = Beep(freq, ms);
    }
}

#[cfg(not(windows))]
fn beep(_: u32, _: u32) {}

pub enum Cue {
    Start,
    Step,
    Success,
    Failure,
}

pub fn sound(cue: Cue) {
    if NO_SOUND.load(Ordering::Relaxed) {
        return;
    }
    match cue {
        Cue::Start => {
            beep(523, 35);
            beep(659, 40);
        }
        Cue::Step => beep(587, 25),
        Cue::Success => {
            beep(587, 35);
            beep(698, 45);
            beep(784, 55);
        }
        Cue::Failure => {
            beep(294, 50);
            beep(247, 65);
        }
    }
}

// ---------------------------------------------------------------------------
// Rendering helpers
// ---------------------------------------------------------------------------

fn flush() {
    let _ = io::stdout().flush();
}

/// Width of rules and the progress line, in columns.
const WIDTH: usize = 72;

pub fn banner() {
    if SINK
        .get()
        .and_then(|l| l.lock().ok())
        .map(|g| g.is_some())
        .unwrap_or(false)
    {
        return;
    }
    let v = env!("CARGO_PKG_VERSION");
    println!();
    println!("    {FG_GOLD}{BOLD} ▄█▀▀▀█▄{RESET}");
    println!("    {FG_GOLD}{BOLD}██      {RESET}   {BOLD}{FG_WHITE}cs2-sdk{RESET} {FG_GOLD}v{v}{RESET}");
    println!("    {FG_GOLD}{BOLD}██      {RESET}   {FG_GRAY}CS2 C++23 SDK generator · https://cs2-sdk.com{RESET}");
    println!("    {FG_GOLD}{BOLD} ▀█▄▄▄█▀{RESET}");
}

pub fn section(title: &str) {
    if emit_event(UiEvent::Section(title.to_string())) {
        return;
    }
    let used = title.chars().count() + 5;
    println!();
    println!(
        "  {FG_GOLD}{BOLD}▍{RESET} {BOLD}{FG_WHITE}{title}{RESET} {FG_RULE}{rule}{RESET}",
        rule = HLINE.repeat(WIDTH.saturating_sub(used))
    );
}

pub fn kv(key: &str, value: &str) {
    if emit_event(UiEvent::Kv {
        key: key.to_string(),
        value: value.to_string(),
    }) {
        return;
    }
    println!(
        "    {FG_GRAY}{BULLET}{RESET} {FG_SOFT}{key:<18}{RESET} {FG_WHITE}{value}{RESET}"
    );
}

pub fn ok(msg: &str) {
    if emit_event(UiEvent::Ok(msg.to_string())) {
        return;
    }
    println!("    {FG_GREEN}{CHECK}{RESET} {FG_WHITE}{msg}{RESET}");
}

pub fn warn(msg: &str) {
    if emit_event(UiEvent::Warn(msg.to_string())) {
        return;
    }
    println!("    {FG_YELLOW}{WARN}{RESET} {FG_WHITE}{msg}{RESET}");
}

pub fn err(msg: &str) {
    if emit_event(UiEvent::Err(msg.to_string())) {
        return;
    }
    println!("    {FG_RED}{CROSS}{RESET} {FG_WHITE}{msg}{RESET}");
}

/// Closing line of a run: one sentence, coloured by outcome.
pub fn done(ok: bool, msg: &str) {
    if emit_event(UiEvent::Done {
        ok,
        msg: msg.to_string(),
    }) {
        return;
    }
    println!();
    if ok {
        println!("  {FG_GREEN}{BOLD}{CHECK} {msg}{RESET}");
    } else {
        println!("  {FG_RED}{BOLD}{CROSS} {msg}{RESET}");
    }
    println!();
}

/// Redrawable progress line (carriage return, no newline).
pub fn progress(done: usize, total: usize, label: &str) {
    if emit_event(UiEvent::Progress {
        done,
        total,
        label: label.to_string(),
    }) {
        return;
    }
    const BAR: usize = 34;
    let pct = if total == 0 {
        1.0
    } else {
        done as f32 / total as f32
    };
    let filled = (pct * BAR as f32).round() as usize;
    let filled = filled.min(BAR);
    let bar_done = "━".repeat(filled);
    let bar_rest = "─".repeat(BAR - filled);
    let label_short = trim_label(label, 28);
    print!(
        "\r    {FG_GOLD}{bar_done}{RESET}{FG_RULE}{bar_rest}{RESET} \
         {FG_WHITE}{pct:>5.1}%{RESET} {FG_GRAY}{done:>4}/{total:<4}{RESET} {FG_GRAY}{label_short}{RESET}   ",
        pct = pct * 100.0
    );
    flush();
}

pub fn progress_clear() {
    if emit_event(UiEvent::ProgressClear) {
        return;
    }
    print!("\r{}\r", " ".repeat(110));
    flush();
}

fn trim_label(s: &str, max: usize) -> String {
    let count = s.chars().count();
    if count <= max {
        format!("{:<width$}", s, width = max)
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

pub fn found(name: &str, addr: u64, detail: &str) {
    if emit_event(UiEvent::Found {
        name: name.to_string(),
        addr,
        detail: detail.to_string(),
    }) {
        return;
    }
    progress_clear();
    println!(
        "    {FG_GREEN}{CHECK}{RESET} {FG_SOFT}{name:<44}{RESET} {FG_RULE}{ARROW}{RESET} \
         {FG_GOLD}0x{addr:012X}{RESET} {FG_GRAY}{detail}{RESET}"
    );
}

pub fn not_found(name: &str, reason: &str) {
    if emit_event(UiEvent::NotFound {
        name: name.to_string(),
        reason: reason.to_string(),
    }) {
        return;
    }
    progress_clear();
    println!(
        "    {FG_RED}{CROSS}{RESET} {FG_WHITE}{name:<44}{RESET} {DIM}{FG_GRAY}{reason}{RESET}"
    );
}

use crate::events::{DumpEvent, SoundCue};

/// Render a [`DumpEvent`] to stdout (or forward to the registered sink).
pub fn render_event(ev: DumpEvent) {
    match ev {
        DumpEvent::Banner => banner(),
        DumpEvent::Section(s) => section(&s),
        DumpEvent::Kv { key, value } => kv(&key, &value),
        DumpEvent::Ok(s) => ok(&s),
        DumpEvent::Warn(s) => warn(&s),
        DumpEvent::Err(s) => err(&s),
        DumpEvent::Progress { done, total, label } => progress(done, total, &label),
        DumpEvent::ProgressClear => progress_clear(),
        DumpEvent::Found { name, addr, detail } => found(&name, addr, &detail),
        DumpEvent::NotFound { name, reason } => not_found(&name, &reason),
        DumpEvent::Divider => divider(),
        DumpEvent::Done { ok, msg } => done(ok, &msg),
        DumpEvent::Cue(c) => sound(match c {
            SoundCue::Start => Cue::Start,
            SoundCue::Step => Cue::Step,
            SoundCue::Success => Cue::Success,
            SoundCue::Failure => Cue::Failure,
        }),
    }
}

pub fn divider() {
    if emit_event(UiEvent::Divider) {
        return;
    }
    println!("  {FG_RULE}{}{RESET}", HLINE.repeat(WIDTH));
}
