//! ANSI console renderer for CLI mode.

use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::events::{DumpEvent, SoundCue};

const RESET: &str = "\x1b[0m";
const DIM: &str = "\x1b[2m";
const BOLD: &str = "\x1b[1m";

const FG_WHITE: &str = "\x1b[97m";
const FG_GRAY: &str = "\x1b[38;5;245m";
const FG_SOFT: &str = "\x1b[38;5;250m";
const FG_GREEN: &str = "\x1b[38;5;114m";
const FG_RED: &str = "\x1b[38;5;203m";
const FG_YELLOW: &str = "\x1b[38;5;222m";
const FG_GOLD: &str = "\x1b[38;5;214m";
const FG_RULE: &str = "\x1b[38;5;238m";

const BULLET: &str = "•";
const ARROW: &str = "›";
const CHECK: &str = "✓";
const CROSS: &str = "✗";
const WARN: &str = "!";
const HLINE: &str = "─";

const WIDTH: usize = 72;

static NO_SOUND: AtomicBool = AtomicBool::new(false);

pub fn init(no_sound: bool) {
    NO_SOUND.store(no_sound, Ordering::Relaxed);
    #[cfg(windows)]
    enable_vt();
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
        SetConsoleOutputCP(65001);
        let h = GetStdHandle(STD_OUTPUT_HANDLE);
        if !h.is_null() {
            let mut mode: Dword = 0;
            if GetConsoleMode(h, &mut mode) != 0 {
                SetConsoleMode(h, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING);
            }
        }
    }
}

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

pub fn play_cue(cue: SoundCue) {
    if NO_SOUND.load(Ordering::Relaxed) {
        return;
    }
    match cue {
        SoundCue::Start => {
            beep(523, 35);
            beep(659, 40);
        }
        SoundCue::Step => beep(587, 25),
        SoundCue::Success => {
            beep(587, 35);
            beep(698, 45);
            beep(784, 55);
        }
        SoundCue::Failure => {
            beep(294, 50);
            beep(247, 65);
        }
    }
}

fn flush() {
    let _ = io::stdout().flush();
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

pub fn render_event(ev: DumpEvent) {
    match ev {
        DumpEvent::Banner => {
            let v = env!("CARGO_PKG_VERSION");
            println!();
            println!("    {FG_GOLD}{BOLD} ▄█▀▀▀█▄{RESET}");
            println!(
                "    {FG_GOLD}{BOLD}██      {RESET}   {BOLD}{FG_WHITE}cs2-sdk{RESET} {FG_GOLD}v{v}{RESET}"
            );
            println!(
                "    {FG_GOLD}{BOLD}██      {RESET}   {FG_GRAY}CS2 C++23 SDK generator · https://cs2-sdk.com{RESET}"
            );
            println!("    {FG_GOLD}{BOLD} ▀█▄▄▄█▀{RESET}");
        }
        DumpEvent::Section(title) => {
            let used = title.chars().count() + 5;
            println!();
            println!(
                "  {FG_GOLD}{BOLD}▍{RESET} {BOLD}{FG_WHITE}{title}{RESET} {FG_RULE}{rule}{RESET}",
                rule = HLINE.repeat(WIDTH.saturating_sub(used))
            );
        }
        DumpEvent::Kv { key, value } => {
            println!(
                "    {FG_GRAY}{BULLET}{RESET} {FG_SOFT}{key:<18}{RESET} {FG_WHITE}{value}{RESET}"
            );
        }
        DumpEvent::Ok(msg) => {
            println!("    {FG_GREEN}{CHECK}{RESET} {FG_WHITE}{msg}{RESET}");
        }
        DumpEvent::Warn(msg) => {
            println!("    {FG_YELLOW}{WARN}{RESET} {FG_WHITE}{msg}{RESET}");
        }
        DumpEvent::Err(msg) => {
            println!("    {FG_RED}{CROSS}{RESET} {FG_WHITE}{msg}{RESET}");
        }
        DumpEvent::Progress { done, total, label } => {
            const BAR: usize = 34;
            let pct = if total == 0 {
                1.0
            } else {
                done as f32 / total as f32
            };
            let filled = ((pct * BAR as f32).round() as usize).min(BAR);
            let bar_done = "━".repeat(filled);
            let bar_rest = "─".repeat(BAR - filled);
            let label_short = trim_label(&label, 28);
            print!(
                "\r    {FG_GOLD}{bar_done}{RESET}{FG_RULE}{bar_rest}{RESET} \
                 {FG_WHITE}{pct:>5.1}%{RESET} {FG_GRAY}{done:>4}/{total:<4}{RESET} {FG_GRAY}{label_short}{RESET}   ",
                pct = pct * 100.0
            );
            flush();
        }
        DumpEvent::ProgressClear => {
            print!("\r{}\r", " ".repeat(110));
            flush();
        }
        DumpEvent::Found { name, addr, detail } => {
            print!("\r{}\r", " ".repeat(110));
            flush();
            println!(
                "    {FG_GREEN}{CHECK}{RESET} {FG_SOFT}{name:<44}{RESET} {FG_RULE}{ARROW}{RESET} \
                 {FG_GOLD}0x{addr:012X}{RESET} {FG_GRAY}{detail}{RESET}"
            );
        }
        DumpEvent::NotFound { name, reason } => {
            print!("\r{}\r", " ".repeat(110));
            flush();
            println!(
                "    {FG_RED}{CROSS}{RESET} {FG_WHITE}{name:<44}{RESET} {DIM}{FG_GRAY}{reason}{RESET}"
            );
        }
        DumpEvent::Divider => {
            println!("  {FG_RULE}{}{RESET}", HLINE.repeat(WIDTH));
        }
        DumpEvent::Done { ok, msg } => {
            println!();
            if ok {
                println!("  {FG_GREEN}{BOLD}{CHECK} {msg}{RESET}");
            } else {
                println!("  {FG_RED}{BOLD}{CROSS} {msg}{RESET}");
            }
            println!();
        }
        DumpEvent::Cue(cue) => play_cue(cue),
    }
}
