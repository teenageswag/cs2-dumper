use std::fs;
use std::path::PathBuf;

use nsh_core::prelude::px;
use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;

fn start_gui() -> Headless {
    let root = Root::of::<cs2_sdk::gui::App>()
        .tokens(cs2_sdk::gui::theme::nsh_theme().into_tokens())
        .app_id("com.cs2sdk.dumper.test");
    let mut cfg = EngineConfig::new(root);
    cfg.viewport = nsh_core::Size::new(px(1100.0), px(720.0));
    let mut app = Headless::start(cfg).expect("start headless NSH engine");
    app.wait_for("[ PARAMS ]").expect("params panel rendered");
    app
}

#[test]
fn gui_renders_all_panels_and_toggles_update_state() {
    let mut app = start_gui();

    assert!(app.screen().shows("[ PARAMS ]"));
    assert!(app.screen().shows("[ LOG ]"));
    assert!(app.screen().shows("[RUN DUMP ^R]"));
    assert!(app.screen().shows("[DIAGNOSE ^D]"));
    assert!(app.screen().shows("[CANCEL Esc]"));
    assert!(app.screen().shows("[CLEAR ^L]"));
    assert!(app.screen().shows("IDLE"));

    // Point config path to a temp file so toggling auto-save does not touch workspace files.
    let tmp_cfg: PathBuf =
        std::env::temp_dir().join(format!("cs2_sdk_gui_test_{}.toml", std::process::id()));
    let _ = fs::remove_file(&tmp_cfg);
    app.type_text("id:input-config", &tmp_cfg.display().to_string())
        .expect("set temp config path");

    // Toggle --header-only
    app.press("id:toggle-header-only")
        .expect("press header-only");
    app.wait_for("[x]").expect("header-only toggled on");

    // Cycle verbosity WARN -> INFO
    app.wait_for("[WARN]").expect("initial verbosity");
    app.press("id:btn-verbosity").expect("cycle verbosity");
    app.wait_for("[INFO]").expect("verbosity cycled to INFO");

    // Cycle log filter IMPORTANT -> ALL
    app.wait_for("[FILTER: IMPORTANT]")
        .expect("initial log filter");
    app.press("id:btn-log-filter").expect("cycle log filter");
    app.wait_for("[FILTER: ALL]")
        .expect("log filter cycled to ALL");

    // Clear log
    app.press("id:btn-clear").expect("clear log");
    app.wait_for("0 lines").expect("log cleared");

    let _ = fs::remove_file(&tmp_cfg);
}

#[test]
fn gui_handles_narrow_viewport_without_layout_failure() {
    let root = Root::of::<cs2_sdk::gui::App>()
        .tokens(cs2_sdk::gui::theme::nsh_theme().into_tokens())
        .app_id("com.cs2sdk.dumper.test.narrow");
    let mut cfg = EngineConfig::new(root);
    cfg.viewport = nsh_core::Size::new(px(640.0), px(420.0));
    let mut app = Headless::start(cfg).expect("start narrow headless NSH engine");
    app.wait_for("[ PARAMS ]").expect("narrow params panel");
    app.wait_for("[ LOG ]").expect("narrow log panel");

    let nodes = app.screen().layout_nodes();
    assert!(!nodes.is_empty());
    for node in &nodes {
        assert!(node.bounds.size.width.0 >= 0.0);
        assert!(node.bounds.size.height.0 >= 0.0);
    }
}
