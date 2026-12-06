//! Tab 2 — Interactive Settings editor with instant auto-save to `cs2-sdk.toml`
//! and centered modal editor for paths / strings.

use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, List, ListItem, Padding, Paragraph, Wrap};

use crate::config::{AppConfig, Language};
use crate::{process_probe, ui};

use super::i18n::tr;
use super::state::{AppState, InputModal};
use super::theme;

pub const SETTING_COUNT: usize = 17;

struct SettingMeta {
    group_en: &'static str,
    group_ru: &'static str,
    name_en: &'static str,
    name_ru: &'static str,
    desc_en: &'static str,
    desc_ru: &'static str,
    is_text: bool,
}

const SETTINGS: [SettingMeta; SETTING_COUNT] = [
    SettingMeta {
        group_en: "Interface",
        group_ru: "Интерфейс",
        name_en: "Language",
        name_ru: "Язык интерфейса",
        desc_en: "Switch interactive TUI language between English and Russian immediately.",
        desc_ru: "Мгновенно переключает язык интерактивного интерфейса между English и Русский.",
        is_text: false,
    },
    SettingMeta {
        group_en: "SDK Output",
        group_ru: "Вывод SDK",
        name_en: "Output Mode",
        name_ru: "Режим генерации",
        desc_en: "Split (.h + .cpp) gives faster incremental C++23 builds; Header-only (.h) requires zero .cpp files in your project.",
        desc_ru: "Split (.h + .cpp) ускоряет инкрементальную сборку C++23; Header-only (.h) не требует добавлять .cpp в проект.",
        is_text: false,
    },
    SettingMeta {
        group_en: "SDK Output",
        group_ru: "Вывод SDK",
        name_en: "Class Layout",
        name_ru: "Структура классов",
        desc_en: "Compact per-module emits one header per DLL (classes/modules/<mod>.h); Per-class splits every schema class into its own file.",
        desc_ru: "Compact per-module создаёт по одному файлу на DLL (classes/modules/<mod>.h); Per-class создаёт отдельный .h для каждого класса.",
        is_text: false,
    },
    SettingMeta {
        group_en: "SDK Output",
        group_ru: "Вывод SDK",
        name_en: "Output Directory",
        name_ru: "Выходная папка",
        desc_en: "Target folder where sdk.h, subsystems, classes, and .state/ are generated.",
        desc_ru: "Каталог, в который будут сгенерированы sdk.h, подсистемы, классы и .state/.",
        is_text: true,
    },
    SettingMeta {
        group_en: "SDK Output",
        group_ru: "Вывод SDK",
        name_en: "Bundle Vendor Logger",
        name_ru: "Встроить vendor/logger",
        desc_en: "Copy bundled vendor/logger/ C++23 files into sdk/. Turn Off if your project already provides <logger/logger.h> or logging is disabled.",
        desc_ru: "Копировать встроенные файлы vendor/logger/ в sdk/. Выключи, если в проекте уже есть свой <logger/logger.h> или логи отключены.",
        is_text: false,
    },
    SettingMeta {
        group_en: "SDK Output",
        group_ru: "Вывод SDK",
        name_en: "SDK Internal Logging",
        name_ru: "Логи внутри SDK",
        desc_en: "Enable or disable internal SDK log calls (setup, schema/interface errors). When Disabled, SDK has zero logger calls or dependencies.",
        desc_ru: "Включить или выключить внутренние логи SDK (setup, ошибки схемы/интерфейсов). При выключении SDK не делает вызовов логгера и не зависит от него.",
        is_text: false,
    },
    SettingMeta {
        group_en: "Pipeline",
        group_ru: "Пайплайн",
        name_en: "Target Process",
        name_ru: "Целевой процесс",
        desc_en: "Process executable name to attach to in read-only mode (default: cs2.exe).",
        desc_ru: "Имя процесса, к которому дампер подключается в режиме чтения (по умолчанию: cs2.exe).",
        is_text: true,
    },
    SettingMeta {
        group_en: "Pipeline",
        group_ru: "Пайплайн",
        name_en: "Offsets & Schemas",
        name_ru: "Оффсеты и схемы",
        desc_en: "Walk Source 2 interfaces, offsets, SchemaSystem scopes (!GlobalTypes included), and vtables.",
        desc_ru: "Считывание интерфейсов Source 2, оффсетов, SchemaSystem (включая !GlobalTypes) и vtable.",
        is_text: false,
    },
    SettingMeta {
        group_en: "Pipeline",
        group_ru: "Пайплайн",
        name_en: "Pattern Scan",
        name_ru: "Скан паттернов",
        desc_en: "Scan all database signatures with iced-x86 instruction-aware synthesis and prologue self-healing.",
        desc_ru: "Сканирование базы сигнатур с инструкционным синтезатором iced-x86 и авто-лечением по прологам.",
        is_text: false,
    },
    SettingMeta {
        group_en: "Pipeline",
        group_ru: "Пайплайн",
        name_en: "Previous State Dir",
        name_ru: "Папка прошлого дампа",
        desc_en: "Optional directory containing a previous patterns.json for self-healing. Leave empty to use <output>/.state.",
        desc_ru: "Опциональная папка с прошлым patterns.json для self-healing. Пустое значение = <output>/.state.",
        is_text: true,
    },
    SettingMeta {
        group_en: "Customization",
        group_ru: "Кастомизация",
        name_en: "Overrides File",
        name_ru: "Файл overrides.toml",
        desc_en: "Path to manual accessor name overrides (\"Class::m_field\" = \"custom_name\").",
        desc_ru: "Путь к файлу ручного переименования полей (\"Class::m_field\" = \"custom_name\").",
        is_text: true,
    },
    SettingMeta {
        group_en: "Customization",
        group_ru: "Кастомизация",
        name_en: "Methods File",
        name_ru: "Файл methods.toml",
        desc_en: "Path to explicit C++ class method definitions bound to patterns or dynamic vfuncs.",
        desc_ru: "Путь к файлу явных методов классов, привязанных к сигнатурам или динамическим vfunc.",
        is_text: true,
    },
    SettingMeta {
        group_en: "Customization",
        group_ru: "Кастомизация",
        name_en: "Names Lockfile",
        name_ru: "Файл names.lock.toml",
        desc_en: "Persistent lockfile pinning assigned accessor names across CS2 updates.",
        desc_ru: "Lock-файл, фиксирующий выданные имена аксессоров между обновлениями CS2.",
        is_text: true,
    },
    SettingMeta {
        group_en: "Interface",
        group_ru: "Интерфейс",
        name_en: "Sound Cues",
        name_ru: "Звуковые сигналы",
        desc_en: "Play subtle audio cues on dump start, step transitions, success, and failure.",
        desc_ru: "Проигрывать короткие звуковые сигналы при старте, этапах, успехе и ошибке дампа.",
        is_text: false,
    },
    SettingMeta {
        group_en: "Interface",
        group_ru: "Интерфейс",
        name_en: "Log Verbosity",
        name_ru: "Уровень логов",
        desc_en: "Minimum log level for cs2-sdk.log and headless terminal output (Warn / Info / Debug / Trace).",
        desc_ru: "Минимальный уровень логирования для cs2-sdk.log и headless-режима (Warn / Info / Debug / Trace).",
        is_text: false,
    },
    SettingMeta {
        group_en: "Advanced",
        group_ru: "Продвинутые",
        name_en: "Memflow Connector",
        name_ru: "Коннектор memflow",
        desc_en: "Leave empty to use native Windows ReadProcessMemory, or enter a memflow connector name (e.g. qemu, pcileech).",
        desc_ru: "Оставь пустым для нативного Windows ReadProcessMemory или укажи имя коннектора memflow (qemu, pcileech).",
        is_text: true,
    },
    SettingMeta {
        group_en: "Advanced",
        group_ru: "Продвинутые",
        name_en: "Connector Args",
        name_ru: "Аргументы коннектора",
        desc_en: "Optional arguments passed to the selected memflow connector.",
        desc_ru: "Опциональные аргументы для выбранного коннектора memflow.",
        is_text: true,
    },
];

fn value_display(cfg: &AppConfig, idx: usize) -> (String, Style) {
    match idx {
        0 => (
            cfg.language.label().to_string(),
            Style::default().fg(theme::GOLD).add_modifier(Modifier::BOLD),
        ),
        1 => {
            if cfg.header_only {
                (
                    "Header-only (.h)".to_string(),
                    Style::default().fg(theme::CYAN).add_modifier(Modifier::BOLD),
                )
            } else {
                (
                    "Split (.h + .cpp)".to_string(),
                    Style::default().fg(theme::GREEN).add_modifier(Modifier::BOLD),
                )
            }
        }
        2 => {
            if cfg.per_class_headers {
                (
                    "Per-class headers".to_string(),
                    Style::default().fg(theme::CYAN),
                )
            } else {
                (
                    "Compact per-module".to_string(),
                    Style::default().fg(theme::GREEN),
                )
            }
        }
        3 => (cfg.output.display().to_string(), theme::text()),
        4 => {
            if cfg.include_logger {
                ("Included".to_string(), theme::ok_style())
            } else {
                ("Excluded".to_string(), theme::muted())
            }
        }
        5 => {
            if cfg.enable_logging {
                ("Enabled".to_string(), theme::ok_style())
            } else {
                ("Disabled".to_string(), theme::muted())
            }
        }
        6 => (cfg.process_name.clone(), theme::text()),
        7 => {
            if cfg.skip_offsets {
                ("Skipped".to_string(), theme::warn_style())
            } else {
                ("Enabled".to_string(), theme::ok_style())
            }
        }
        8 => {
            if cfg.skip_patterns {
                ("Skipped".to_string(), theme::warn_style())
            } else {
                ("Enabled".to_string(), theme::ok_style())
            }
        }
        9 => match &cfg.previous {
            Some(p) => (p.display().to_string(), theme::text()),
            None => ("<output>/.state (auto)".to_string(), theme::muted()),
        },
        10 => (cfg.overrides.display().to_string(), theme::text()),
        11 => (cfg.methods.display().to_string(), theme::text()),
        12 => (cfg.names_lock.display().to_string(), theme::text()),
        13 => {
            if cfg.sound {
                ("On".to_string(), theme::ok_style())
            } else {
                ("Off".to_string(), theme::muted())
            }
        }
        14 => (
            cfg.verbosity.label().to_string(),
            Style::default().fg(theme::CYAN),
        ),
        15 => match cfg.connector.as_deref().filter(|s| !s.is_empty()) {
            Some(c) => (c.to_string(), theme::text()),
            None => ("Native Windows".to_string(), theme::muted()),
        },
        16 => match cfg.connector_args.as_deref().filter(|s| !s.is_empty()) {
            Some(a) => (a.to_string(), theme::text()),
            None => ("(none)".to_string(), theme::muted()),
        },
        _ => (String::new(), theme::muted()),
    }
}

fn current_text_value(cfg: &AppConfig, idx: usize) -> String {
    match idx {
        3 => cfg.output.display().to_string(),
        6 => cfg.process_name.clone(),
        9 => cfg
            .previous
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default(),
        10 => cfg.overrides.display().to_string(),
        11 => cfg.methods.display().to_string(),
        12 => cfg.names_lock.display().to_string(),
        15 => cfg.connector.clone().unwrap_or_default(),
        16 => cfg.connector_args.clone().unwrap_or_default(),
        _ => String::new(),
    }
}

pub fn apply_text_value(app: &mut AppState, idx: usize, val: String) {
    let trimmed = val.trim().to_string();
    match idx {
        3 => {
            if !trimmed.is_empty() {
                app.cfg.output = PathBuf::from(trimmed);
                app.refresh_reports();
            }
        }
        6 => {
            if !trimmed.is_empty() {
                app.cfg.process_name = trimmed;
                app.proc_status = process_probe::probe_process(&app.cfg.process_name);
            }
        }
        9 => {
            app.cfg.previous = if trimmed.is_empty() {
                None
            } else {
                Some(PathBuf::from(trimmed))
            };
        }
        10 => {
            if !trimmed.is_empty() {
                app.cfg.overrides = PathBuf::from(trimmed);
            }
        }
        11 => {
            if !trimmed.is_empty() {
                app.cfg.methods = PathBuf::from(trimmed);
            }
        }
        12 => {
            if !trimmed.is_empty() {
                app.cfg.names_lock = PathBuf::from(trimmed);
            }
        }
        15 => {
            app.cfg.connector = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            };
        }
        16 => {
            app.cfg.connector_args = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            };
        }
        _ => return,
    }
    let msg = tr(app.cfg.language).settings_saved;
    app.save_config_auto(msg);
}

fn toggle_or_cycle(app: &mut AppState, idx: usize, reverse: bool) {
    match idx {
        0 => app.cfg.language = app.cfg.language.toggle(),
        1 => app.cfg.header_only = !app.cfg.header_only,
        2 => app.cfg.per_class_headers = !app.cfg.per_class_headers,
        4 => app.cfg.include_logger = !app.cfg.include_logger,
        5 => app.cfg.enable_logging = !app.cfg.enable_logging,
        7 => app.cfg.skip_offsets = !app.cfg.skip_offsets,
        8 => app.cfg.skip_patterns = !app.cfg.skip_patterns,
        13 => {
            app.cfg.sound = !app.cfg.sound;
            ui::set_sound_enabled(app.cfg.sound);
        }
        14 => {
            app.cfg.verbosity = if reverse {
                app.cfg.verbosity.prev()
            } else {
                app.cfg.verbosity.next()
            };
        }
        _ => return,
    }
    let msg = tr(app.cfg.language).settings_saved;
    app.save_config_auto(msg);
}

pub fn handle_key(app: &mut AppState, key: KeyEvent) {
    match key.code {
        KeyCode::Up | KeyCode::Char('k') => {
            app.settings_idx = (app.settings_idx + SETTING_COUNT - 1) % SETTING_COUNT;
        }
        KeyCode::Down | KeyCode::Char('j') => {
            app.settings_idx = (app.settings_idx + 1) % SETTING_COUNT;
        }
        KeyCode::Left => {
            if !SETTINGS[app.settings_idx].is_text {
                toggle_or_cycle(app, app.settings_idx, true);
            }
        }
        KeyCode::Right => {
            if !SETTINGS[app.settings_idx].is_text {
                toggle_or_cycle(app, app.settings_idx, false);
            }
        }
        KeyCode::Char(' ') | KeyCode::Enter => {
            let meta = &SETTINGS[app.settings_idx];
            if meta.is_text {
                let title = match app.cfg.language {
                    Language::En => meta.name_en,
                    Language::Ru => meta.name_ru,
                };
                app.modal = Some(InputModal {
                    title: format!(" Edit: {title} "),
                    field_idx: app.settings_idx,
                    buffer: current_text_value(&app.cfg, app.settings_idx),
                });
            } else {
                toggle_or_cycle(app, app.settings_idx, false);
            }
        }
        KeyCode::Char('r') | KeyCode::Char('R') => {
            let lang = app.cfg.language;
            app.cfg = AppConfig::default();
            app.cfg.language = lang;
            ui::set_sound_enabled(app.cfg.sound);
            app.refresh_reports();
            app.proc_status = process_probe::probe_process(&app.cfg.process_name);
            let msg = tr(app.cfg.language).settings_reset;
            app.save_config_auto(msg);
        }
        _ => {}
    }
}

pub fn handle_modal_key(app: &mut AppState, key: KeyEvent) {
    match key.code {
        KeyCode::Esc => {
            app.modal = None;
        }
        KeyCode::Enter => {
            if let Some(m) = app.modal.take() {
                apply_text_value(app, m.field_idx, m.buffer);
            }
        }
        KeyCode::Backspace => {
            if let Some(m) = app.modal.as_mut() {
                m.buffer.pop();
            }
        }
        KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            if let Some(m) = app.modal.as_mut() {
                m.buffer.clear();
            }
        }
        KeyCode::Char(c) => {
            if let Some(m) = app.modal.as_mut() {
                m.buffer.push(c);
            }
        }
        _ => {}
    }
}

pub fn render(f: &mut Frame, area: Rect, app: &AppState) {
    let s = tr(app.cfg.language);
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(10), Constraint::Length(5)])
        .split(area);

    let items: Vec<ListItem> = SETTINGS
        .iter()
        .enumerate()
        .map(|(i, meta)| {
            let selected = i == app.settings_idx;
            let (group, name) = match app.cfg.language {
                Language::En => (meta.group_en, meta.name_en),
                Language::Ru => (meta.group_ru, meta.name_ru),
            };
            let (val_str, val_style) = value_display(&app.cfg, i);
            let hint = if meta.is_text { "[edit]" } else { "[⇄]" };
            let prefix = if selected { " ▸ " } else { "   " };
            let row_style = if selected {
                Style::default().bg(theme::SURFACE_ALT)
            } else {
                Style::default().bg(theme::SURFACE)
            };
            let name_style = if selected {
                Style::default().fg(theme::GOLD).add_modifier(Modifier::BOLD)
            } else {
                theme::text()
            };

            ListItem::new(Line::from(vec![
                Span::styled(prefix, Style::default().fg(theme::GOLD).add_modifier(Modifier::BOLD)),
                Span::styled(format!("{group:<14} "), theme::muted()),
                Span::styled(format!("{name:<24} "), name_style),
                Span::styled(format!("{val_str:<30} "), val_style),
                Span::styled(hint, theme::muted()),
            ]))
            .style(row_style)
        })
        .collect();

    let list_block = theme::card(s.settings_title, app.modal.is_none()).padding(Padding::vertical(0));
    let inner_h = list_block.inner(rows[0]).height as usize;
    let scroll_off = if app.settings_idx >= inner_h && inner_h > 0 {
        app.settings_idx + 1 - inner_h
    } else {
        0
    };
    let visible_items: Vec<ListItem> = items.into_iter().skip(scroll_off).collect();
    f.render_widget(List::new(visible_items).block(list_block), rows[0]);

    // Bottom description panel
    let meta = &SETTINGS[app.settings_idx];
    let desc = match app.cfg.language {
        Language::En => meta.desc_en,
        Language::Ru => meta.desc_ru,
    };
    let desc_block = theme::card(s.settings_desc_title, false).padding(Padding::horizontal(1));
    f.render_widget(
        Paragraph::new(Line::from(Span::styled(desc, theme::soft())))
            .wrap(Wrap { trim: true })
            .block(desc_block),
        rows[1],
    );

    // Optional modal overlay for text editing
    if let Some(modal) = &app.modal {
        render_modal(f, area, modal, s);
    }
}

fn render_modal(f: &mut Frame, area: Rect, modal: &InputModal, s: &super::i18n::Strings) {
    let w = area.width.clamp(36, 68);
    let h = 7u16;
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y + area.height.saturating_sub(h) / 2;
    let popup = Rect::new(x, y, w, h);

    f.render_widget(Clear, popup);
    let block = theme::card(&modal.title, true)
        .padding(Padding::new(1, 1, 1, 0))
        .style(Style::default().bg(theme::SURFACE_ALT));
    let lines = vec![
        Line::from(vec![
            Span::styled(" › ", Style::default().fg(theme::GOLD).add_modifier(Modifier::BOLD)),
            Span::styled(
                modal.buffer.clone(),
                Style::default().fg(theme::TEXT).add_modifier(Modifier::BOLD),
            ),
            Span::styled("█", Style::default().fg(theme::GOLD)),
        ]),
        Line::from(""),
        Line::from(Span::styled(s.modal_edit_hint, theme::muted())),
    ];
    f.render_widget(Paragraph::new(lines).block(block), popup);
}
