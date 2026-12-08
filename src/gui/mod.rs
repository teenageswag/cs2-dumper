//! Native Shell desktop GUI for `cs2-sdk` in strict ASCII monospace style.

pub mod state;
pub mod theme;

use std::path::PathBuf;
use std::time::Duration;

use nsh_base::{button, input};
use nsh_core::{
    desktop::WindowAttributes,
    element::desktop::window as app_window,
    keymap::When,
    prelude::*,
};

use state::{GuiState, LogKind, LogLine, StatusKind, format_progress_line, verbosity_label};

#[component]
pub fn App() -> impl IntoElement {
    let mut attrs = WindowAttributes::default();
    attrs.min_size = Some(Some(size(px(640.0), px(420.0))));
    attrs.resizable = Some(true);

    app_window()
        .id("main")
        .title(format!("cs2-sdk v{}", env!("CARGO_PKG_VERSION")))
        .default_size(size(px(1100.0), px(720.0)))
        .attributes(attrs)
        .content(root_view)
}

fn root_view() -> impl IntoElement {
    let st = GuiState::new();

    spawn(async move {
        let _ = register_font(theme::FONT_BYTES).await;
    });

    set_interval(Duration::from_secs(2), move || {
        st.refresh_probe();
    });

    on_key_with(
        "ctrl+r",
        KeyOptions {
            when: When::Always,
            ..KeyOptions::default()
        },
        move |_| st.start_dump(),
    );
    on_key_with(
        "ctrl+d",
        KeyOptions {
            when: When::Always,
            ..KeyOptions::default()
        },
        move |_| st.start_diagnose(),
    );
    on_key_with(
        "ctrl+l",
        KeyOptions {
            when: When::Always,
            ..KeyOptions::default()
        },
        move |_| st.clear_logs(),
    );
    on_key_with(
        "escape",
        KeyOptions {
            when: When::NotEditing,
            ..KeyOptions::default()
        },
        move |_| st.cancel_run(),
    );

    let narrow = computed(move || window().width < px(760.0));

    view()
        .flex_1()
        .w_full()
        .h_full()
        .flex_col()
        .bg(theme::BG_WINDOW)
        .font_family(theme::FONT_FAMILY)
        .text_size(px(theme::FONT_SIZE))
        .line_height(theme::line_height())
        .text_color(theme::TEXT_PRIMARY)
        .child(top_bar(st))
        .child(
            view()
                .flex_1()
                .min_h(px(0.0))
                .w_full()
                .p(px(6.0))
                .gap(px(6.0))
                .child(
                    when(
                        move || narrow.get(),
                        move || {
                            view()
                                .flex_1()
                                .min_h(px(0.0))
                                .flex_col()
                                .gap(px(6.0))
                                .child(params_panel(st, true))
                                .child(log_panel(st))
                        },
                    )
                    .otherwise(move || {
                        view()
                            .flex_1()
                            .min_h(px(0.0))
                            .flex_row()
                            .gap(px(6.0))
                            .child(params_panel(st, false))
                            .child(log_panel(st))
                    }),
                ),
        )
        .child(status_bar(st))
}

fn top_bar(st: GuiState) -> impl IntoElement {
    view()
        .w_full()
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .px(px(8.0))
        .py(px(6.0))
        .bg(theme::BG_MAIN)
        .border_b_1()
        .border_color(theme::BORDER)
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .child(
                    mono_text("cs2-sdk")
                        .text_color(theme::ACCENT)
                        .font_weight(FontWeight::BOLD),
                )
                .child(
                    mono_text(format!("v{}", env!("CARGO_PKG_VERSION")))
                        .text_color(theme::TEXT_MUTED),
                )
                .child(mono_text("|").text_color(theme::BORDER))
                .child(action_button(
                    "[RUN DUMP ^R]",
                    "btn-run-dump",
                    move || st.running.get(),
                    theme::ACCENT,
                    move || st.start_dump(),
                ))
                .child(action_button(
                    "[DIAGNOSE ^D]",
                    "btn-diagnose",
                    move || st.running.get(),
                    theme::TEXT_SECONDARY,
                    move || st.start_diagnose(),
                ))
                .child(action_button(
                    "[CANCEL Esc]",
                    "btn-cancel",
                    move || !st.running.get() || st.cancelling.get(),
                    theme::ERROR,
                    move || st.cancel_run(),
                ))
                .child(action_button(
                    "[CLEAR ^L]",
                    "btn-clear",
                    || false,
                    theme::TEXT_MUTED,
                    move || st.clear_logs(),
                )),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .child(
                    text(move || {
                        let proc_name = st.cfg.with(|c| c.process_name.clone());
                        let ps = st.proc_status.get();
                        if ps.running {
                            format!("{proc_name}:PID {}", ps.pid.unwrap_or(0))
                        } else {
                            format!("{proc_name}:OFFLINE")
                        }
                    })
                    .font_family(theme::FONT_FAMILY)
                    .text_size(px(theme::FONT_SIZE))
                    .line_height(theme::line_height())
                    .text_color(move || {
                        if st.proc_status.get().running {
                            theme::SUCCESS
                        } else {
                            theme::WARN
                        }
                    }),
                )
                .child(mono_text("|").text_color(theme::BORDER))
                .child(
                    mono_text(if st.elevated { "ADMIN" } else { "USER" }).text_color(
                        if st.elevated {
                            theme::SUCCESS
                        } else {
                            theme::WARN
                        },
                    ),
                ),
        )
}

fn params_panel(st: GuiState, stacked: bool) -> impl IntoElement {
    let panel = view()
        .flex_col()
        .bg(theme::BG_MAIN)
        .border_1()
        .border_color(theme::BORDER)
        .rounded_none()
        .overflow_hidden()
        .child(
            view()
                .w_full()
                .px(px(8.0))
                .py(px(4.0))
                .bg(theme::BG_SURFACE)
                .border_b_1()
                .border_color(theme::BORDER)
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    mono_text("[ PARAMS ]")
                        .text_color(theme::ACCENT)
                        .font_weight(FontWeight::BOLD),
                )
                .child(mono_text("AUTO-SAVE").text_color(theme::TEXT_MUTED)),
        )
        .child(
            scroll()
                .flex_1()
                .min_h(px(0.0))
                .child(
                    view()
                        .flex_col()
                        .p(px(8.0))
                        .gap(px(4.0))
                        .child(section_header("-- TARGET & OUTPUT --"))
                        .child(text_field_row(
                            st,
                            "-o --output",
                            "input-output",
                            "sdk",
                            move || st.cfg.with(|c| c.output.display().to_string()),
                            move |v| {
                                let trimmed = v.trim();
                                if !trimmed.is_empty() {
                                    st.update_cfg(|c| c.output = PathBuf::from(trimmed));
                                }
                            },
                        ))
                        .child(text_field_row(
                            st,
                            "-p --process-name",
                            "input-process",
                            "cs2.exe",
                            move || st.cfg.with(|c| c.process_name.clone()),
                            move |v| {
                                let trimmed = v.trim();
                                if !trimmed.is_empty() {
                                    st.update_cfg(|c| c.process_name = trimmed.to_string());
                                    st.refresh_probe();
                                }
                            },
                        ))
                        .child(config_row(st))
                        .child(section_header("-- SDK FLAGS --"))
                        .child(toggle_row(
                            st,
                            "--header-only",
                            "toggle-header-only",
                            move || st.cfg.with(|c| c.header_only),
                            move || st.update_cfg(|c| c.header_only = !c.header_only),
                        ))
                        .child(toggle_row(
                            st,
                            "--per-class-headers",
                            "toggle-per-class",
                            move || st.cfg.with(|c| c.per_class_headers),
                            move || st.update_cfg(|c| c.per_class_headers = !c.per_class_headers),
                        ))
                        .child(toggle_row(
                            st,
                            "--no-vendor-logger",
                            "toggle-no-vendor-logger",
                            move || st.cfg.with(|c| !c.include_logger),
                            move || st.update_cfg(|c| c.include_logger = !c.include_logger),
                        ))
                        .child(toggle_row(
                            st,
                            "--no-logging",
                            "toggle-no-logging",
                            move || st.cfg.with(|c| !c.enable_logging),
                            move || st.update_cfg(|c| c.enable_logging = !c.enable_logging),
                        ))
                        .child(section_header("-- PIPELINE --"))
                        .child(toggle_row(
                            st,
                            "--skip-offsets",
                            "toggle-skip-offsets",
                            move || st.cfg.with(|c| c.skip_offsets),
                            move || st.update_cfg(|c| c.skip_offsets = !c.skip_offsets),
                        ))
                        .child(toggle_row(
                            st,
                            "--skip-patterns",
                            "toggle-skip-patterns",
                            move || st.cfg.with(|c| c.skip_patterns),
                            move || st.update_cfg(|c| c.skip_patterns = !c.skip_patterns),
                        ))
                        .child(toggle_row(
                            st,
                            "--no-sound",
                            "toggle-no-sound",
                            move || st.cfg.with(|c| !c.sound),
                            move || st.update_cfg(|c| c.sound = !c.sound),
                        ))
                        .child(verbosity_row(st))
                        .child(section_header("-- CUSTOM FILES --"))
                        .child(text_field_row(
                            st,
                            "--overrides",
                            "input-overrides",
                            "overrides.toml",
                            move || st.cfg.with(|c| c.overrides.display().to_string()),
                            move |v| {
                                let trimmed = v.trim();
                                if !trimmed.is_empty() {
                                    st.update_cfg(|c| c.overrides = PathBuf::from(trimmed));
                                }
                            },
                        ))
                        .child(text_field_row(
                            st,
                            "--names-lock",
                            "input-names-lock",
                            "names.lock.toml",
                            move || st.cfg.with(|c| c.names_lock.display().to_string()),
                            move |v| {
                                let trimmed = v.trim();
                                if !trimmed.is_empty() {
                                    st.update_cfg(|c| c.names_lock = PathBuf::from(trimmed));
                                }
                            },
                        ))
                        .child(text_field_row(
                            st,
                            "--methods",
                            "input-methods",
                            "methods.toml",
                            move || st.cfg.with(|c| c.methods.display().to_string()),
                            move |v| {
                                let trimmed = v.trim();
                                if !trimmed.is_empty() {
                                    st.update_cfg(|c| c.methods = PathBuf::from(trimmed));
                                }
                            },
                        ))
                        .child(text_field_row(
                            st,
                            "--previous",
                            "input-previous",
                            "<output>/.state",
                            move || {
                                st.cfg.with(|c| {
                                    c.previous
                                        .as_ref()
                                        .map(|p| p.display().to_string())
                                        .unwrap_or_default()
                                })
                            },
                            move |v| {
                                let trimmed = v.trim();
                                st.update_cfg(|c| {
                                    c.previous = if trimmed.is_empty() {
                                        None
                                    } else {
                                        Some(PathBuf::from(trimmed))
                                    };
                                });
                            },
                        ))
                        .child(section_header("-- MEMFLOW --"))
                        .child(text_field_row(
                            st,
                            "-c --connector",
                            "input-connector",
                            "native",
                            move || st.cfg.with(|c| c.connector.clone().unwrap_or_default()),
                            move |v| {
                                let trimmed = v.trim();
                                st.update_cfg(|c| {
                                    c.connector = if trimmed.is_empty() {
                                        None
                                    } else {
                                        Some(trimmed.to_string())
                                    };
                                });
                            },
                        ))
                        .child(text_field_row(
                            st,
                            "-a --connector-args",
                            "input-connector-args",
                            "none",
                            move || st.cfg.with(|c| c.connector_args.clone().unwrap_or_default()),
                            move |v| {
                                let trimmed = v.trim();
                                st.update_cfg(|c| {
                                    c.connector_args = if trimmed.is_empty() {
                                        None
                                    } else {
                                        Some(trimmed.to_string())
                                    };
                                });
                            },
                        )),
                ),
        );

    if stacked {
        panel.w_full().h(px(260.0))
    } else {
        panel.w(px(360.0)).min_w(px(280.0)).h_full()
    }
}

fn log_panel(st: GuiState) -> impl IntoElement {
    let filtered = computed(move || {
        let filter = st.log_filter.get();
        st.logs.with(|all| {
            all.iter()
                .filter(|line| filter.accepts(line.kind))
                .cloned()
                .collect::<Vec<_>>()
        })
    });

    view()
        .flex_1()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .bg(theme::BG_LOG)
        .border_1()
        .border_color(theme::BORDER)
        .rounded_none()
        .overflow_hidden()
        .child(
            view()
                .w_full()
                .px(px(8.0))
                .py(px(4.0))
                .bg(theme::BG_MAIN)
                .border_b_1()
                .border_color(theme::BORDER)
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            mono_text("[ LOG ]")
                                .text_color(theme::ACCENT)
                                .font_weight(FontWeight::BOLD),
                        )
                        .child(
                            text(move || format!("{} lines", filtered.with(|v| v.len())))
                                .font_family(theme::FONT_FAMILY)
                                .text_size(px(theme::FONT_SIZE))
                                .line_height(theme::line_height())
                                .text_color(theme::TEXT_MUTED),
                        ),
                )
                .child(
                    button()
                        .test_id("btn-log-filter")
                        .px(px(6.0))
                        .py(px(1.0))
                        .bg(theme::BG_SURFACE)
                        .border_1()
                        .border_color(theme::BORDER)
                        .rounded_none()
                        .hover(|s| s.border_color(theme::TEXT_SECONDARY))
                        .focus_visible(|s| s.border_color(theme::ACCENT))
                        .on_press(move || st.cycle_log_filter())
                        .child(
                            text(move || format!("[FILTER: {}]", st.log_filter.get().label()))
                                .font_family(theme::FONT_FAMILY)
                                .text_size(px(theme::FONT_SIZE))
                                .line_height(theme::line_height())
                                .text_color(theme::TEXT_SECONDARY),
                        ),
                ),
        )
        .child(
            view()
                .w_full()
                .px(px(8.0))
                .py(px(4.0))
                .bg(theme::BG_SURFACE)
                .border_b_1()
                .border_color(theme::BORDER)
                .child(
                    text(move || {
                        format_progress_line(
                            st.running.get(),
                            &st.stage_name.get(),
                            st.progress_done.get(),
                            st.progress_total.get(),
                            &st.progress_label.get(),
                        )
                    })
                    .font_family(theme::FONT_FAMILY)
                    .text_size(px(theme::FONT_SIZE))
                    .line_height(theme::line_height())
                    .text_color(move || {
                        if st.running.get() {
                            theme::ACCENT
                        } else {
                            theme::TEXT_MUTED
                        }
                    }),
                ),
        )
        .child(
            scroll()
                .flex_1()
                .min_h(px(0.0))
                .bg(theme::BG_LOG)
                .child(
                    view()
                        .flex_col()
                        .w_full()
                        .p(px(8.0))
                        .child(each(
                            filtered,
                            |item: &LogLine| item.id,
                            |item, _| log_row(item),
                        )),
                ),
        )
}

fn log_row(item: ReadSignal<LogLine>) -> impl IntoElement {
    let entry = item.get_untracked();
    let (prefix_color, text_color) = match entry.kind {
        LogKind::Section => (theme::ACCENT, theme::ACCENT),
        LogKind::Kv => (theme::TEXT_MUTED, theme::TEXT_SECONDARY),
        LogKind::Ok => (theme::SUCCESS, theme::TEXT_PRIMARY),
        LogKind::Warn => (theme::WARN, theme::WARN),
        LogKind::Err => (theme::ERROR, theme::ERROR),
        LogKind::Found => (theme::SUCCESS, theme::TEXT_MUTED),
        LogKind::NotFound => (theme::ERROR, theme::TEXT_PRIMARY),
        LogKind::DoneOk => (theme::SUCCESS, theme::SUCCESS),
        LogKind::DoneErr => (theme::ERROR, theme::ERROR),
    };

    let line = match entry.detail {
        Some(detail) if !detail.is_empty() => format!("{} {}  {}", entry.prefix, entry.text, detail),
        _ => format!("{} {}", entry.prefix, entry.text),
    };

    view()
        .w_full()
        .flex_row()
        .min_h(px(theme::LINE_HEIGHT_PT))
        .child(
            text(line)
                .selectable(true)
                .font_family(theme::FONT_FAMILY)
                .text_size(px(theme::FONT_SIZE))
                .line_height(theme::line_height())
                .text_color(if matches!(entry.kind, LogKind::Section | LogKind::DoneOk | LogKind::DoneErr | LogKind::Warn | LogKind::Err) {
                    prefix_color
                } else {
                    text_color
                }),
        )
}

fn status_bar(st: GuiState) -> impl IntoElement {
    view()
        .w_full()
        .px(px(8.0))
        .py(px(4.0))
        .bg(theme::BG_MAIN)
        .border_t_1()
        .border_color(theme::BORDER)
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .flex_1()
                .min_w(px(180.0))
                .child(mono_text("STATUS:").text_color(theme::TEXT_MUTED))
                .child(
                    text(move || st.status_text.get())
                        .test_id("status-text")
                        .font_family(theme::FONT_FAMILY)
                        .text_size(px(theme::FONT_SIZE))
                        .line_height(theme::line_height())
                        .text_color(move || match st.status_kind.get() {
                            StatusKind::Idle => theme::TEXT_SECONDARY,
                            StatusKind::Running => theme::ACCENT,
                            StatusKind::Cancelling | StatusKind::Warn => theme::WARN,
                            StatusKind::Ok => theme::SUCCESS,
                            StatusKind::Err => theme::ERROR,
                        }),
                ),
        )
        .child(
            mono_text(format!(
                "Tab:Focus  Enter:Toggle  Ctrl+R:Dump  Ctrl+D:Diag  Esc:Cancel  |  v{}",
                env!("CARGO_PKG_VERSION")
            ))
            .text_color(theme::TEXT_MUTED),
        )
}

fn section_header(title: &'static str) -> impl IntoElement {
    view()
        .w_full()
        .pt(px(6.0))
        .pb(px(2.0))
        .child(mono_text(title).text_color(theme::TEXT_SECONDARY))
}

fn action_button(
    label: &'static str,
    tid: &'static str,
    disabled: impl Fn() -> bool + Copy + 'static,
    fg: nsh_core::Rgba,
    on_click: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .test_id(tid)
        .disabled(disabled)
        .px(px(8.0))
        .py(px(2.0))
        .min_h(px(theme::ROW_HEIGHT))
        .bg(theme::BG_SURFACE)
        .border_1()
        .border_color(move || if disabled() { theme::BORDER } else { fg })
        .rounded_none()
        .hover(move |s| {
            s.bg(theme::BG_MAIN)
                .border_color(move || if disabled() { theme::BORDER } else { theme::ACCENT })
        })
        .focus_visible(|s| s.border_color(theme::ACCENT).bg(theme::BG_SURFACE))
        .on_press(on_click)
        .child(
            mono_text(label).text_color(move || if disabled() { theme::BORDER } else { fg }),
        )
}

fn toggle_row(
    st: GuiState,
    flag: &'static str,
    tid: &'static str,
    checked: impl Fn() -> bool + Copy + 'static,
    on_toggle: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .test_id(tid)
        .disabled(move || st.running.get())
        .w_full()
        .min_h(px(theme::ROW_HEIGHT))
        .px(px(6.0))
        .py(px(2.0))
        .bg(theme::BG_MAIN)
        .border_1()
        .border_color(theme::BORDER)
        .rounded_none()
        .hover(|s| s.bg(theme::BG_SURFACE))
        .focus_visible(|s| s.bg(theme::BG_SURFACE).border_color(theme::ACCENT))
        .on_press(on_toggle)
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .justify_between()
                .child(mono_text(flag).text_color(theme::TEXT_PRIMARY))
                .child(
                    text(move || if checked() { "[x]" } else { "[ ]" })
                        .font_family(theme::FONT_FAMILY)
                        .text_size(px(theme::FONT_SIZE))
                        .line_height(theme::line_height())
                        .text_color(move || {
                            if checked() {
                                theme::ACCENT
                            } else {
                                theme::TEXT_MUTED
                            }
                        }),
                ),
        )
}

fn verbosity_row(st: GuiState) -> impl IntoElement {
    button()
        .test_id("btn-verbosity")
        .disabled(move || st.running.get())
        .w_full()
        .min_h(px(theme::ROW_HEIGHT))
        .px(px(6.0))
        .py(px(2.0))
        .bg(theme::BG_MAIN)
        .border_1()
        .border_color(theme::BORDER)
        .rounded_none()
        .hover(|s| s.bg(theme::BG_SURFACE))
        .focus_visible(|s| s.bg(theme::BG_SURFACE).border_color(theme::ACCENT))
        .on_press(move || st.cycle_verbosity())
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .justify_between()
                .child(mono_text("-v --verbose").text_color(theme::TEXT_PRIMARY))
                .child(
                    text(move || format!("[{}]", verbosity_label(st.cfg.with(|c| c.verbosity))))
                        .font_family(theme::FONT_FAMILY)
                        .text_size(px(theme::FONT_SIZE))
                        .line_height(theme::line_height())
                        .text_color(theme::ACCENT),
                ),
        )
}

fn config_row(st: GuiState) -> impl IntoElement {
    view()
        .w_full()
        .flex_col()
        .gap(px(2.0))
        .child(mono_text("--config").text_color(theme::TEXT_SECONDARY))
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .child(
                    input()
                        .test_id("input-config")
                        .flex_1()
                        .min_h(px(theme::ROW_HEIGHT))
                        .px(px(6.0))
                        .py(px(2.0))
                        .bg(theme::BG_SURFACE)
                        .border_1()
                        .border_color(theme::BORDER)
                        .rounded_none()
                        .font_family(theme::FONT_FAMILY)
                        .text_size(px(theme::FONT_SIZE))
                        .line_height(theme::line_height())
                        .text_color(theme::TEXT_MUTED)
                        .placeholder("cs2-sdk.toml")
                        .placeholder_color(theme::BORDER)
                        .caret_color(theme::ACCENT)
                        .selection_color(theme::BORDER)
                        .focus(|s| s.border_color(theme::ACCENT).text_color(theme::TEXT_PRIMARY))
                        .readonly(move || st.running.get())
                        .value(move || st.cfg_path.get())
                        .on_change(move |v: &str| st.cfg_path.set(v.to_string()))
                        .on_submit(move |_: &str| st.reload_cfg()),
                )
                .child(action_button(
                    "[LOAD]",
                    "btn-load-config",
                    move || st.running.get(),
                    theme::TEXT_SECONDARY,
                    move || st.reload_cfg(),
                )),
        )
}

fn text_field_row(
    st: GuiState,
    label: &'static str,
    tid: &'static str,
    placeholder: &'static str,
    get_val: impl Fn() -> String + 'static,
    on_set: impl Fn(&str) + 'static,
) -> impl IntoElement {
    view()
        .w_full()
        .flex_col()
        .gap(px(2.0))
        .child(mono_text(label).text_color(theme::TEXT_SECONDARY))
        .child(
            input()
                .test_id(tid)
                .w_full()
                .min_h(px(theme::ROW_HEIGHT))
                .px(px(6.0))
                .py(px(2.0))
                .bg(theme::BG_SURFACE)
                .border_1()
                .border_color(theme::BORDER)
                .rounded_none()
                .font_family(theme::FONT_FAMILY)
                .text_size(px(theme::FONT_SIZE))
                .line_height(theme::line_height())
                .text_color(theme::TEXT_MUTED)
                .placeholder(placeholder)
                .placeholder_color(theme::BORDER)
                .caret_color(theme::ACCENT)
                .selection_color(theme::BORDER)
                .focus(|s| s.border_color(theme::ACCENT).text_color(theme::TEXT_PRIMARY))
                .readonly(move || st.running.get())
                .value(get_val)
                .on_change(on_set),
        )
}

fn mono_text(s: impl IntoReactive<SharedString>) -> Text {
    text(s)
        .font_family(theme::FONT_FAMILY)
        .text_size(px(theme::FONT_SIZE))
        .line_height(theme::line_height())
}
