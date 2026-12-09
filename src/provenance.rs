//! Provenance metadata (`Confidence`, `DataSource`) and version-bound overrides.
//!
//! Every fact emitted by the modular collector pipeline carries explicit
//! [`Confidence`] and [`DataSource`] tags so consumers can distinguish
//! mechanically confirmed data from heuristics and manual overrides.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

/// Certainty level of an extracted fact (method name, prototype, field offset,
/// class size, global type, etc.).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Confidence {
    Confirmed,
    Inferred,
    #[default]
    Unknown,
}

impl Confidence {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Confirmed => "confirmed",
            Self::Inferred => "inferred",
            Self::Unknown => "unknown",
        }
    }
}

/// Origin of an extracted fact.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DataSource {
    Schema,
    Rtti,
    Decompile,
    Pattern,
    Override,
    Pe,
    Protobuf,
    Vpk,
    #[default]
    Unknown,
}

impl DataSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Schema => "schema",
            Self::Rtti => "rtti",
            Self::Decompile => "decompile",
            Self::Pattern => "pattern",
            Self::Override => "override",
            Self::Pe => "pe",
            Self::Protobuf => "protobuf",
            Self::Vpk => "vpk",
            Self::Unknown => "unknown",
        }
    }
}

/// Version-bound override file schema (`overrides/common.toml`, `overrides/<build>.toml`).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct OverrideFile {
    pub build_version: Option<String>,
    pub description: Option<String>,
    pub interface_methods: Vec<InterfaceMethodOverride>,
    pub class_layouts: Vec<ClassLayoutOverride>,
    pub globals: Vec<GlobalOverride>,
    pub functions: Vec<FunctionOverride>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InterfaceMethodOverride {
    pub module: String,
    /// Interface name (e.g. `Source2Client002`) or RTTI class name (e.g. `CSource2Client`).
    pub target: String,
    /// Optional vtable slot index (0-based).
    pub index: Option<usize>,
    /// Optional method RVA (hex string `"0x1234"` or integer) for build-exact matching.
    pub rva: Option<String>,
    pub name: String,
    #[serde(default)]
    pub prototype: Option<String>,
    #[serde(default)]
    pub return_type: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub calling_convention: Option<String>,
    #[serde(default = "default_override_confidence")]
    pub confidence: Confidence,
    #[serde(default = "default_override_source")]
    pub source: DataSource,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ClassFieldOverride {
    pub name: String,
    pub ty: String,
    pub offset: u32,
    #[serde(default)]
    pub size: Option<u32>,
    #[serde(default = "default_override_confidence")]
    pub confidence: Confidence,
    #[serde(default = "default_override_source")]
    pub source: DataSource,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ClassLayoutOverride {
    pub module: String,
    pub class_name: String,
    #[serde(default)]
    pub subsystem: Option<String>,
    #[serde(default)]
    pub size: Option<u32>,
    #[serde(default = "default_inferred")]
    pub size_confidence: Confidence,
    #[serde(default = "default_override_source")]
    pub size_source: DataSource,
    #[serde(default)]
    pub base_classes: Vec<String>,
    #[serde(default)]
    pub fields: Vec<ClassFieldOverride>,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GlobalOverride {
    pub module: String,
    pub name: String,
    #[serde(default)]
    pub inferred_type: Option<String>,
    #[serde(default)]
    pub rva: Option<String>,
    #[serde(default = "default_override_confidence")]
    pub confidence: Confidence,
    #[serde(default = "default_override_source")]
    pub source: DataSource,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FunctionOverride {
    pub module: String,
    pub name: String,
    #[serde(default)]
    pub prototype: Option<String>,
    #[serde(default)]
    pub return_type: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub calling_convention: Option<String>,
    #[serde(default)]
    pub rva: Option<String>,
    #[serde(default)]
    pub vtable_index: Option<usize>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default = "default_override_confidence")]
    pub confidence: Confidence,
    #[serde(default = "default_override_source")]
    pub source: DataSource,
}

fn default_override_confidence() -> Confidence {
    Confidence::Confirmed
}

fn default_inferred() -> Confidence {
    Confidence::Inferred
}

fn default_override_source() -> DataSource {
    DataSource::Override
}

/// Parse an optional hex (`"0x1A2B"`) or decimal RVA string.
pub fn parse_rva_str(s: &str) -> Option<u64> {
    let t = s.trim();
    if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16).ok()
    } else {
        t.parse::<u64>().ok()
    }
}

/// Merged overrides loaded from `overrides/common.toml` and `overrides/<build>.toml`.
#[derive(Clone, Debug, Default)]
pub struct VersionedOverrides {
    pub loaded_files: Vec<String>,
    pub interface_methods: Vec<InterfaceMethodOverride>,
    /// Keyed by `(module_lower, class_name)` for deterministic lookup.
    pub class_layouts: BTreeMap<(String, String), ClassLayoutOverride>,
    /// Keyed by `(module_lower, name)`.
    pub globals: BTreeMap<(String, String), GlobalOverride>,
    /// Keyed by `(module_lower, name)`.
    pub functions: BTreeMap<(String, String), FunctionOverride>,
}

impl VersionedOverrides {
    /// Load `common.toml` and (if present) `<build>.toml` from `dir`.
    /// Missing directory or files are not errors — automatic detection works standalone.
    pub fn load_for_build(dir: &Path, build_id: Option<&str>) -> Result<Self> {
        let mut merged = Self::default();
        if !dir.exists() {
            return Ok(merged);
        }

        let common = dir.join("common.toml");
        if common.exists() {
            merged.apply_file(&common)?;
        }

        if let Some(bid) = build_id
            && !bid.trim().is_empty()
        {
            let specific = dir.join(format!("{}.toml", bid.trim()));
            if specific.exists() {
                merged.apply_file(&specific)?;
            }
        }

        Ok(merged)
    }

    pub fn apply_file(&mut self, path: &Path) -> Result<()> {
        let raw = fs::read_to_string(path)
            .with_context(|| format!("failed to read override file {}", path.display()))?;
        let parsed: OverrideFile = toml::from_str(&raw)
            .with_context(|| format!("failed to parse override file {}", path.display()))?;
        self.loaded_files.push(path.display().to_string());
        self.interface_methods.extend(parsed.interface_methods);
        for cl in parsed.class_layouts {
            let key = (cl.module.to_ascii_lowercase(), cl.class_name.clone());
            self.class_layouts.insert(key, cl);
        }
        for g in parsed.globals {
            let key = (g.module.to_ascii_lowercase(), g.name.clone());
            self.globals.insert(key, g);
        }
        for f in parsed.functions {
            let key = (f.module.to_ascii_lowercase(), f.name.clone());
            self.functions.insert(key, f);
        }
        Ok(())
    }

    pub fn find_interface_method(
        &self,
        module: &str,
        iface_name: &str,
        rtti_class: Option<&str>,
        index: usize,
        rva: u64,
    ) -> Option<&InterfaceMethodOverride> {
        let matches = |m: &&InterfaceMethodOverride| {
            if !m.module.eq_ignore_ascii_case(module) {
                return false;
            }
            let target_matches = m.target.eq_ignore_ascii_case(iface_name)
                || rtti_class.is_some_and(|rc| m.target.eq_ignore_ascii_case(rc));
            if !target_matches {
                return false;
            }
            if let Some(ref mrva) = m.rva
                && let Some(parsed) = parse_rva_str(mrva)
            {
                return parsed == rva;
            }
            m.index == Some(index)
        };

        // Later files (build-specific) take precedence over common.toml,
        // but an unnamed prototype-only entry ("unknown") never shadows a named entry.
        self.interface_methods
            .iter()
            .rev()
            .filter(matches)
            .find(|m| !m.name.is_empty() && m.name != "unknown")
            .or_else(|| self.interface_methods.iter().rev().find(matches))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_rva_formats() {
        assert_eq!(parse_rva_str("0x1A2B"), Some(0x1A2B));
        assert_eq!(parse_rva_str("0Xff"), Some(0xFF));
        assert_eq!(parse_rva_str("4096"), Some(4096));
        assert_eq!(parse_rva_str("not_a_number"), None);
    }

    #[test]
    fn override_precedence_build_over_common() {
        let mut ov = VersionedOverrides::default();
        ov.interface_methods.push(InterfaceMethodOverride {
            module: "engine2.dll".into(),
            target: "Source2EngineToClient001".into(),
            index: Some(35),
            rva: None,
            name: "IsInGame_Common".into(),
            prototype: Some("bool __fastcall IsInGame(void* this)".into()),
            return_type: Some("bool".into()),
            args: vec![],
            calling_convention: Some("__fastcall".into()),
            confidence: Confidence::Inferred,
            source: DataSource::Override,
        });
        ov.interface_methods.push(InterfaceMethodOverride {
            module: "engine2.dll".into(),
            target: "CEngineClient".into(),
            index: Some(35),
            rva: None,
            name: "IsInGame".into(),
            prototype: Some("bool __fastcall IsInGame(CEngineClient* this)".into()),
            return_type: Some("bool".into()),
            args: vec![],
            calling_convention: Some("__fastcall".into()),
            confidence: Confidence::Confirmed,
            source: DataSource::Decompile,
        });

        let found = ov
            .find_interface_method("engine2.dll", "Source2EngineToClient001", Some("CEngineClient"), 35, 0x1000)
            .expect("override match");
        assert_eq!(found.name, "IsInGame");
        assert_eq!(found.confidence, Confidence::Confirmed);
        assert_eq!(found.source, DataSource::Decompile);
    }
}
