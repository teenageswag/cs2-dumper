# Desktop GUI Guide

`cs2-sdk.exe` launches a Native Shell desktop window (Win32 + Direct2D + DirectWrite) when started without command-line arguments.

## Launch Behavior

| Invocation | Mode |
|---|---|
| `cs2-sdk.exe` | Opens desktop GUI (no console window). |
| `cs2-sdk.exe <ARGS>` | Attaches to parent console (`AttachConsole(ATTACH_PARENT_PROCESS)`) and runs CLI mode. |

## Interface Layout

The window uses an embedded monospace font (`JetBrains Mono`, fallback `Consolas`) with uniform row heights, 1px borders, zero corner rounding, and a fixed 11-color palette defined in `src/gui/theme.rs`.

- **Top bar**: version, action buttons (`[RUN DUMP ^R]`, `[DIAGNOSE ^D]`, `[CANCEL Esc]`, `[CLEAR ^L]`), live target process status (`<process>:PID <n>` / `<process>:OFFLINE`), and privilege indicator (`ADMIN` / `USER`).
- **`[ PARAMS ]` panel**: every CLI option (`-o`, `-p`, `--config` with `[LOAD]`, `--header-only`, `--per-class-headers`, `--no-vendor-logger`, `--no-logging`, `--skip-offsets`, `--skip-patterns`, `--no-sound`, `-v`, `--overrides`, `--names-lock`, `--methods`, `--previous`, `-c`, `-a`). Edits auto-save to the active config file (`cs2-sdk.toml`).
- **`[ LOG ]` panel**: log filter button (`[FILTER: IMPORTANT]`, `[FILTER: ALL]`, `[FILTER: WARN/ERR]`), ASCII progress bar, and scrollable live log output.
- **Bottom status bar**: current run state, keyboard shortcut hints, and version.

Resizing the window below 760 pt switches the `[ PARAMS ]` and `[ LOG ]` panels from side-by-side to stacked layout. Minimum window size is 640x420.

## Background Execution and Cancellation

Dumps and schema diagnostics run on a background worker thread (`nsh_core::prelude::blocking`). Events (`DumpEvent`) stream over `tokio::sync::mpsc` into NSH reactive signals on the engine thread without blocking UI rendering. Pressing `[CANCEL Esc]` or `Esc` triggers `CancelToken` and stops the pipeline cleanly between stages and during pattern scanning.

## Keyboard Shortcuts

| Keys | Action |
|---|---|
| `Tab` / `Shift+Tab` | Move focus between controls and text fields |
| `Enter` / `Space` | Activate focused button or toggle flag |
| `Ctrl+R` | Start SDK dump |
| `Ctrl+D` | Start schema diagnostics (`--diagnose-schemas`) |
| `Ctrl+L` | Clear log |
| `Esc` | Blur focused text field, or cancel running operation |
