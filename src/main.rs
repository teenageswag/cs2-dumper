#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use std::process::ExitCode;

#[cfg(target_os = "windows")]
fn run_gui() -> ExitCode {
    use nsh_platform_windows::{AppOptions, AppSource, Appearance, Root};

    let theme = cs2_sdk::gui::theme::nsh_theme();
    let app_id = "com.cs2sdk.dumper";
    nsh_platform_windows::run_app(
        AppSource::Rust(
            Root::of::<cs2_sdk::gui::App>()
                .tokens(theme.into_tokens())
                .app_id(app_id),
        ),
        AppOptions {
            title: format!("cs2-sdk v{}", env!("CARGO_PKG_VERSION")),
            app_id: app_id.to_owned(),
            size: (1100, 720),
            appearance: Appearance::Dark,
            ..Default::default()
        },
    )
}

#[cfg(not(target_os = "windows"))]
fn run_gui() -> ExitCode {
    eprintln!("Error: desktop GUI is supported on Windows only; pass CLI arguments such as --run");
    ExitCode::from(1)
}

fn main() -> ExitCode {
    if std::env::args_os().len() <= 1 {
        run_gui()
    } else {
        let code = cs2_sdk::cli::run();
        ExitCode::from(code as u8)
    }
}
