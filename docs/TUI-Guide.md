# Interactive TUI Guide (`v4.1.0`)

Starting with **v4.1.0**, launching `cs2-sdk.exe` opens a full-screen interactive terminal UI
built with `ratatui` and `crossterm`. Dumps run **only when you trigger them**, and every
setting can be edited live with automatic persistence to `cs2-sdk.toml`.

---

## 1. Launch Behavior

| Invocation | Behavior |
|---|---|
| `cs2-sdk.exe` (double-click or terminal) | Automatically requests UAC elevation (if not already elevated), then opens the interactive TUI. Does **not** dump until you press `D` or `Enter`. |
| `cs2-sdk.exe --header-only -o custom_sdk` | Opens the TUI with those CLI options pre-applied on top of `cs2-sdk.toml`. |
| `cs2-sdk.exe --run [FLAGS]` | Skips the TUI and runs the dump immediately in clean ANSI stdout mode (returns exit code `0` on pass, `1` on failure). |
| `cs2-sdk.exe --diagnose-schemas` | Runs schema diagnostics headlessly and exits. |
| Redirected stdout/stdin (`cs2-sdk.exe > out.log`) | Automatically falls back to headless mode when not attached to an interactive TTY. |

---

## 2. Header & Live Status Bar

Always visible at the top of the screen:
- **Left**: `cs2-sdk v4.1.0` and the 4 tabs — `[1] Dashboard`, `[2] Settings`, `[3] Diagnostics`, `[4] Report`.
- **Right** (auto-refreshes every ~1.5 seconds via lightweight WinAPI `CreateToolhelp32Snapshot`, without opening a process handle):
  - `● cs2.exe (PID 14820)` (green) when the target process is running, or `○ cs2.exe (offline)` (yellow).
  - `● Admin` (green) when elevated, or `○ Standard`.

---

## 3. Tabs & Screens

### `[1] Dashboard`
- **Actions menu** (left):
  - `▶ Start SDK Dump [D]` — launches the full dump in a background thread and opens the Live Dump Runner.
  - `◎ Run Schema Diagnostics [3]` — switches to Diagnostics and runs live `SchemaSystem` inspection without overwriting `sdk/`.
  - `⚙ Configure Settings [2]` — opens the Settings editor.
  - `▣ Open Output Folder [O]` — opens the configured SDK output folder in Windows Explorer.
  - `✕ Exit [Q]` — closes `cs2-sdk`.
- **Active Configuration** (top-right): live preview of the mode (`Split .h+.cpp` vs `Header-only`), class layout, output path, target process, enabled stages, connector, language, sound, and verbosity.
- **Last Dump Summary** (bottom-right): loaded from `<output>/manifest.json` and `<output>/.state/status.json` (CS2 build/patch version, timestamp, file count, classes/enums/methods/interfaces, pattern hit ratio, and self-check totals).

### `Live Dump Runner`
Opens automatically when you start a dump:
- **5-Stage Pipeline Stepper**: `Attach` → `Schemas & VTables` → `Patterns` → `C++23 SDK` → `Self-Checks`, each showing live status (`○ pending`, animated spinner `⠋` while running, `✓ done`, `✗ failed`, `– skipped`) and elapsed seconds.
- **Pattern Scan Progress Gauge**: live percentage, `done / total`, and currently scanned signature name.
- **Scrollable Live Log**: supports manual scrolling (`↑/↓`, `PgUp/PgDn`, `Home`, `End` to re-enable auto-scroll) and 3 filter modes (`[F]`):
  - `Important` (default) — sections, summaries, warnings, errors, and missing patterns (hides per-pattern `found` spam).
  - `All` — every single resolved signature address and event.
  - `Warn/Err` — warnings, errors, and missing signatures only.
- **Completion Banner**: displays full counts and enables `[R]` Run Again, `[O]` Open Output Folder, `[4]` View Report, and `[Enter/Esc]` Return to Dashboard.

### `[2] Settings` (Auto-Saved to `cs2-sdk.toml`)
- Toggle booleans and cycle enums with **`Space`**, **`Enter`**, or **`←` / `→`**.
- Edit text/path fields by pressing **`Enter`** or **`Space`** to open the centered modal input box (`Enter` saves, `Esc` cancels, `Ctrl+U` clears).
- Press **`R`** to reset all settings back to defaults (preserving your chosen UI language).
- Every change is **saved automatically** to `cs2-sdk.toml` with a confirmation toast in the footer.

### `[3] Diagnostics`
- **Local Files & Self-Healing State**: shows presence of `cs2-sdk.toml`, `overrides.toml`, `methods.toml`, `names.lock.toml`, and `<output>/.state/patterns.json` (including how many saved function prologues are ready for self-healing).
- **Schema Type Scopes Table**: press **`Enter`** or **`R`** to run live `SchemaSystem` diagnostics and browse every `type_scope` and `!GlobalTypes` scope with its address, class count, enum count, and cross-module base count.

### `[4] Report`
- **Self-Checks List** (left): every check from `<output>/.state/status.json` (`signatures_resolve`, `patterns_unique`, `patterns_healed`, `global_twins`, `globals_in_data`, `function_prologues`, `globals_not_code`, `protobufs_vs_engine`).
- **BuildReport** (top-right): `skipped_methods`, `unresolved_bases`, `shadowed_fields_diff_offset`, and `out_of_bounds_fields` from `manifest.json`.
- **Selected Check Details** (bottom-right): lists the exact `items` reported for the highlighted check. Press **`R`** to reload from disk.

---

## 4. Complete Settings Reference (`cs2-sdk.toml`)

| Setting in TUI | `cs2-sdk.toml` Key | CLI Flag | Default | Description |
|---|---|---|---|---|
| Language | `language` | — | `"en"` (`"en"` \| `"ru"`) | TUI language (`English` ↔ `Русский`), switches live |
| Output Mode | `header_only` | `--header-only` | `false` | `false` = Split (`.h + .cpp`), `true` = Header-only (`.h`) |
| Class Layout | `per_class_headers` | `--per-class-headers` | `false` | `false` = Compact per-module, `true` = One `.h` per class |
| Output Directory | `output` | `-o, --output` | `"sdk"` | Target folder for generated SDK |
| Bundle Vendor Logger | `include_logger` | `--no-vendor-logger` | `true` | Copy bundled `vendor/logger/` into `sdk/` (`false` omits the directory) |
| SDK Internal Logging | `enable_logging` | `--no-logging` | `true` | Enable internal `SDK_LOG_*` calls (`false` strips all SDK logs to no-ops) |
| Target Process | `process_name` | `-p, --process-name` | `"cs2.exe"` | Executable name to attach to |
| Offsets & Schemas | `skip_offsets` | `--skip-offsets` | `false` | Skip interfaces/offsets/schemas/vtables pass when `true` |
| Pattern Scan | `skip_patterns` | `--skip-patterns` | `false` | Skip pattern scan pass when `true` |
| Previous State Dir | `previous` | `--previous` | `None` (`<out>/.state`) | Folder with previous `patterns.json` for self-healing |
| Overrides File | `overrides` | `--overrides` | `"overrides.toml"` | Manual field accessor overrides |
| Methods File | `methods` | `--methods` | `"methods.toml"` | Explicit C++ class method definitions |
| Names Lockfile | `names_lock` | `--names-lock` | `"names.lock.toml"` | Persistent accessor name lockfile |
| Sound Cues | `sound` | `--no-sound` | `true` | Play subtle audio cues on start/step/success/fail |
| Log Verbosity | `verbosity` | `-v` / `-vv` / `-vvv` | `"warn"` | `"warn"` \| `"info"` \| `"debug"` \| `"trace"` |
| Memflow Connector | `connector` | `-c, --connector` | `None` (Native Windows) | Optional custom `memflow` connector |
| Connector Args | `connector_args` | `-a, --connector-args` | `None` | Optional arguments for the custom connector |

### Example `cs2-sdk.toml`

```toml
# cs2-sdk configuration (auto-saved by interactive CLI)

language = "en"
output = "sdk"
header_only = false
per_class_headers = false
process_name = "cs2.exe"
skip_offsets = false
skip_patterns = false
sound = true
verbosity = "warn"
overrides = "overrides.toml"
names_lock = "names.lock.toml"
methods = "methods.toml"
```

---

## 5. Keybindings Cheat Sheet

| Scope | Keys | Action |
|---|---|---|
| Global (tabs) | `1` / `2` / `3` / `4` | Jump directly to Dashboard / Settings / Diagnostics / Report |
| Global (tabs) | `Tab` / `Shift+Tab` | Cycle tabs forward / backward |
| Global | `Q` / `Ctrl+C` | Exit `cs2-sdk` |
| Dashboard | `↑` `↓` (`j`/`k`) · `Enter` | Navigate and execute action |
| Dashboard | `D` | Start SDK dump immediately |
| Dashboard | `O` | Open output directory in Explorer |
| Live Runner | `↑` `↓` · `PgUp` `PgDn` · `Home` `End` | Scroll live log (`End` re-attaches auto-scroll) |
| Live Runner | `F` | Cycle log filter (`Important` → `All` → `Warn/Err`) |
| Live Runner (done) | `R` / `O` / `4` / `Esc` | Dump again / Open folder / View Report / Back to Dashboard |
| Settings | `↑` `↓` · `Space` / `Enter` · `←` `→` | Select, toggle, cycle, or open text modal |
| Settings | `R` | Reset settings to defaults (auto-saved) |
| Text Modal | `Enter` / `Esc` / `Ctrl+U` / `Backspace` | Save / Cancel / Clear input / Delete character |
| Diagnostics | `Enter` / `R` · `↑` `↓` / `PgUp` `PgDn` | Run schema diagnostics / Scroll scope table |
| Report | `↑` `↓` · `R` | Select self-check to inspect details / Reload from disk |
