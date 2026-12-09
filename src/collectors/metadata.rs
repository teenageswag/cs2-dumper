//! `BuildMetadataCollector` — captures CS2 version provenance (`steam.inf`,
//! build number, module inventory, preferred/live base address, image size,
//! PE timestamp, CodeView PDB metadata, and SHA-256 hash).

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::binary::{PdbInfo, SteamInf};
use crate::provenance::{Confidence, DataSource};

use super::{Collector, CollectorContext, CollectorId};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct BuildMetadata {
    pub build_version: Option<String>,
    pub build_number: Option<u32>,
    pub patch_version: Option<String>,
    pub source_revision: Option<String>,
    pub version_date: Option<String>,
    pub version_time: Option<String>,
    pub game_dir: Option<String>,
    pub steam_inf: Option<SteamInf>,
    pub mode: String,
    pub total_modules: usize,
    pub create_interface_modules: usize,
    pub schema_binding_modules: usize,
    pub modules: Vec<ModuleMetadata>,
    pub confidence: Confidence,
    pub source: DataSource,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModuleMetadata {
    pub name: String,
    pub relative_path: String,
    pub preferred_base: String,
    pub live_base: Option<String>,
    pub image_size: u32,
    pub file_size: u64,
    pub pe_timestamp: u32,
    pub sha256: String,
    pub export_count: usize,
    pub has_create_interface: bool,
    pub create_interface_rva: Option<String>,
    pub has_install_schema_bindings: bool,
    pub install_schema_bindings_rva: Option<String>,
    pub pdb: Option<PdbInfo>,
    pub sections: Vec<ModuleSectionSummary>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModuleSectionSummary {
    pub name: String,
    pub virtual_address: String,
    pub virtual_size: u32,
    pub executable: bool,
    pub writable: bool,
}

pub struct BuildMetadataCollector;

impl Collector for BuildMetadataCollector {
    fn id(&self) -> CollectorId {
        CollectorId::Metadata
    }

    fn name(&self) -> &'static str {
        "BuildMetadataCollector"
    }

    fn collect(&self, ctx: &mut CollectorContext) -> Result<usize> {
        let mut meta = BuildMetadata {
            mode: ctx.effective_mode.as_str().to_string(),
            build_number: ctx.live_build_number,
            confidence: Confidence::Confirmed,
            source: DataSource::Pe,
            ..Default::default()
        };

        if let Some(install) = ctx.install.clone() {
            meta.game_dir = Some(install.game_dir.display().to_string());
            if let Some(ref inf) = install.steam_inf {
                meta.build_version = inf.build_tag();
                meta.patch_version = inf.patch_version.clone();
                meta.source_revision = inf.source_revision.clone();
                meta.version_date = inf.version_date.clone();
                meta.version_time = inf.version_time.clone();
                if meta.build_number.is_none() {
                    meta.build_number = inf
                        .client_version
                        .as_deref()
                        .and_then(|v| v.parse::<u32>().ok());
                }
                meta.steam_inf = Some(inf.clone());
            }

            let dll_list: Vec<(String, std::path::PathBuf)> = install
                .dll_paths
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();

            let mut modules_map: BTreeMap<String, ModuleMetadata> = BTreeMap::new();
            for (lower_name, path) in dll_list {
                let Ok(pe) = ctx.load_pe(&lower_name) else {
                    continue;
                };
                let ci_rva = pe.exports.get("CreateInterface").copied();
                let isb_rva = pe.exports.get("InstallSchemaBindings").copied();
                let live_base = ctx
                    .live_module_bases
                    .get(&lower_name)
                    .map(|b| format!("0x{:X}", b));
                let sections = pe
                    .sections
                    .iter()
                    .map(|s| ModuleSectionSummary {
                        name: s.name.clone(),
                        virtual_address: format!("0x{:X}", s.virtual_address),
                        virtual_size: s.virtual_size,
                        executable: s.is_executable(),
                        writable: s.is_writable(),
                    })
                    .collect();

                let entry = ModuleMetadata {
                    name: pe.name.clone(),
                    relative_path: install.relative_module_path(&path),
                    preferred_base: format!("0x{:X}", pe.image_base),
                    live_base,
                    image_size: pe.size_of_image,
                    file_size: pe.file_size,
                    pe_timestamp: pe.timestamp,
                    sha256: pe.sha256.clone(),
                    export_count: pe.exports.len(),
                    has_create_interface: ci_rva.is_some(),
                    create_interface_rva: ci_rva.map(|r| format!("0x{:X}", r)),
                    has_install_schema_bindings: isb_rva.is_some(),
                    install_schema_bindings_rva: isb_rva.map(|r| format!("0x{:X}", r)),
                    pdb: pe.pdb.clone(),
                    sections,
                };
                modules_map.insert(entry.name.to_ascii_lowercase(), entry);
            }

            meta.modules = modules_map.into_values().collect();
            meta.total_modules = meta.modules.len();
            meta.create_interface_modules =
                meta.modules.iter().filter(|m| m.has_create_interface).count();
            meta.schema_binding_modules = meta
                .modules
                .iter()
                .filter(|m| m.has_install_schema_bindings)
                .count();
        }

        let count = meta.modules.len();
        ctx.build_metadata = Some(meta);
        Ok(count)
    }

    fn export(&self, ctx: &CollectorContext, research_dir: &Path) -> Result<Vec<String>> {
        let Some(ref meta) = ctx.build_metadata else {
            return Ok(Vec::new());
        };
        let dir = research_dir.join("metadata");
        fs::create_dir_all(&dir)?;
        let out_path = dir.join("build_metadata.json");
        fs::write(&out_path, serde_json::to_string_pretty(meta)?)?;
        Ok(vec!["metadata/build_metadata.json".to_string()])
    }
}
