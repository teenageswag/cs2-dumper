//! Persistent user configuration (`cs2-sdk.toml`) shared by the interactive
//! TUI and headless (`--run`) CLI modes.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

pub const DEFAULT_CONFIG_FILE: &str = "cs2-sdk.toml";

/// UI display language for the interactive TUI.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    En,
    Ru,
}

impl Language {
    pub fn toggle(self) -> Self {
        match self {
            Language::En => Language::Ru,
            Language::Ru => Language::En,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Language::En => "English",
            Language::Ru => "Русский",
        }
    }
}

/// Terminal / file log verbosity.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogVerbosity {
    #[default]
    Warn,
    Info,
    Debug,
    Trace,
}

impl LogVerbosity {
    pub fn from_count(v: u8) -> Self {
        match v {
            0 => Self::Warn,
            1 => Self::Info,
            2 => Self::Debug,
            _ => Self::Trace,
        }
    }

    pub fn to_level_filter(self) -> log::LevelFilter {
        match self {
            Self::Warn => log::LevelFilter::Warn,
            Self::Info => log::LevelFilter::Info,
            Self::Debug => log::LevelFilter::Debug,
            Self::Trace => log::LevelFilter::Trace,
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Warn => Self::Info,
            Self::Info => Self::Debug,
            Self::Debug => Self::Trace,
            Self::Trace => Self::Warn,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::Warn => Self::Trace,
            Self::Info => Self::Warn,
            Self::Debug => Self::Info,
            Self::Trace => Self::Debug,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Warn => "Warn",
            Self::Info => "Info",
            Self::Debug => "Debug",
            Self::Trace => "Trace",
        }
    }
}

/// Complete generator configuration persisted in `cs2-sdk.toml`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub language: Language,
    pub output: PathBuf,
    pub header_only: bool,
    pub per_class_headers: bool,
    pub include_logger: bool,
    pub enable_logging: bool,
    pub process_name: String,
    pub skip_offsets: bool,
    pub skip_patterns: bool,
    pub sound: bool,
    pub verbosity: LogVerbosity,
    pub overrides: PathBuf,
    pub names_lock: PathBuf,
    pub methods: PathBuf,
    pub previous: Option<PathBuf>,
    pub connector: Option<String>,
    pub connector_args: Option<String>,
    /// Execution mode: `auto` (live if cs2.exe running, else static), `static`, or `live`.
    pub mode: crate::collectors::DumpMode,
    /// Explicit path to CS2 `game/` directory for static/hybrid analysis.
    pub game_dir: Option<PathBuf>,
    /// Explicit directory for versioned override TOML files (default: `overrides`).
    pub overrides_dir: PathBuf,
    /// Optional explicit output directory for collector exports (defaults to `<output>` itself).
    pub research_output: Option<PathBuf>,
    /// Also emit machine-readable JSON files under `<output>/data/` (default: false — pure C++ SDK).
    pub emit_json: bool,
    /// If non-empty, only run these collectors (comma-separated or repeated).
    pub collectors: Vec<String>,
    /// Collectors to skip (comma-separated or repeated).
    pub skip_collectors: Vec<String>,
    /// Disable the modular research collector export pass.
    pub no_research: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            language: Language::En,
            output: PathBuf::from("sdk"),
            header_only: false,
            per_class_headers: false,
            include_logger: true,
            enable_logging: true,
            process_name: "cs2.exe".to_string(),
            skip_offsets: false,
            skip_patterns: false,
            sound: true,
            verbosity: LogVerbosity::Warn,
            overrides: PathBuf::from("overrides.toml"),
            names_lock: PathBuf::from("names.lock.toml"),
            methods: PathBuf::from("methods.toml"),
            previous: None,
            connector: None,
            connector_args: None,
            mode: crate::collectors::DumpMode::Auto,
            game_dir: None,
            overrides_dir: PathBuf::from("overrides"),
            research_output: None,
            emit_json: false,
            collectors: Vec::new(),
            skip_collectors: Vec::new(),
            no_research: false,
        }
    }
}

impl AppConfig {
    /// Load from `path` if present, otherwise return defaults.
    pub fn load_or_default(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path)
            .with_context(|| format!("failed to read config {}", path.display()))?;
        let cfg: Self = toml::from_str(&raw)
            .with_context(|| format!("failed to parse config {}", path.display()))?;
        Ok(cfg)
    }

    /// Persist configuration to `path` as clean TOML.
    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let header = "# cs2-sdk configuration (auto-saved by interactive CLI)\n\n";
        let body = toml::to_string_pretty(self).context("failed to serialize AppConfig")?;
        fs::write(path, format!("{header}{body}"))
            .with_context(|| format!("failed to write config {}", path.display()))?;
        Ok(())
    }

    /// Resolve the default config path (`cs2-sdk.toml` in the current working directory).
    pub fn default_path() -> PathBuf {
        PathBuf::from(DEFAULT_CONFIG_FILE)
    }

    /// Build `sdk::EmitOptions` from this config.
    pub fn emit_options(&self) -> crate::sdk::EmitOptions {
        crate::sdk::EmitOptions {
            header_only: self.header_only,
            per_class_headers: self.per_class_headers,
            include_logger: self.include_logger,
            enable_logging: self.enable_logging,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_default_and_custom_config() {
        let cfg = AppConfig {
            language: Language::Ru,
            header_only: true,
            per_class_headers: true,
            output: PathBuf::from("out/my_sdk"),
            sound: false,
            verbosity: LogVerbosity::Debug,
            previous: Some(PathBuf::from("prev_state")),
            ..Default::default()
        };

        let serialized = toml::to_string_pretty(&cfg).expect("serialize");
        let parsed: AppConfig = toml::from_str(&serialized).expect("deserialize");
        assert_eq!(cfg, parsed);
    }

    #[test]
    fn partial_toml_falls_back_to_defaults() {
        let parsed: AppConfig = toml::from_str(
            r#"
            language = "ru"
            header_only = true
            "#,
        )
        .expect("parse partial");
        assert_eq!(parsed.language, Language::Ru);
        assert!(parsed.header_only);
        assert_eq!(parsed.output, PathBuf::from("sdk"));
        assert_eq!(parsed.process_name, "cs2.exe");
        assert!(parsed.sound);
    }
}
