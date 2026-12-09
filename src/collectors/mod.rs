//! Modular collector framework for static and live Source 2 architecture analysis.
//!
//! Each data domain (build metadata, interfaces, vtables, MSVC RTTI, non-schema
//! class layouts, Schema System, global objects, functions, ConVars, network
//! protobufs/events, and VPK game resources) is implemented as an independent
//! [`Collector`] with:
//! - Independent lifecycle (`collect` -> normalize -> `export`)
//! - Fault isolation (one failing collector never halts remaining collectors)
//! - Shared cached [`PeImage`] instances (zero duplicate binary reading)
//! - Deterministic sorted output across JSON, HPP, and PROTO formats

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};

use crate::analysis::{AnalysisResult, ProtobufMap};
use crate::binary::{GameInstall, PeImage};
use crate::events::{CancelToken, DumpEvent};
use crate::patterns::PatternReport;
use crate::provenance::VersionedOverrides;

pub mod class_layouts;
pub mod convars;
pub mod functions;
pub mod globals;
pub mod interfaces;
pub mod metadata;
pub mod network;
pub mod resources;
pub mod rtti;
pub mod schemas;
pub mod vtables;

pub use class_layouts::{ClassLayoutCollector, ClassLayoutsDump};
pub use convars::{ConVarCollector, ConVarRecord, ConVarsDump};
pub use functions::{FunctionCatalogEntry, FunctionCollector, FunctionsDump};
pub use globals::{GlobalObjectRecord, GlobalObjectsCollector, GlobalsDump};
pub use interfaces::{DiscoveredInterface, InterfaceCollector, InterfacesDump};
pub use metadata::{BuildMetadata, BuildMetadataCollector, ModuleMetadata};
pub use network::{NetworkCollector, NetworkDump, ProtoFileDef, ProtoMessageDef};
pub use resources::{GameEventRecord, ResourceCollector, ResourcesDump};
pub use rtti::{RTTICollector, RttiClass, RttiDump};
pub use schemas::{SchemaCollector, SchemasDump};
pub use vtables::{InterfaceVTableRecord, VTableCollector, VTableMethodEntry, VTablesDump};

/// Execution mode for the dumper pipeline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DumpMode {
    /// Attach to live `cs2.exe` if running, otherwise fall back to static analysis
    /// of the installed CS2 game directory.
    #[default]
    Auto,
    /// Pure static analysis of CS2 DLLs, VPK archives, and `steam.inf` (no process required).
    Static,
    /// Live process memory analysis via `memflow` (plus optional static enrichment if game_dir is found).
    Live,
}

impl DumpMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Static => "static",
            Self::Live => "live",
        }
    }

    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "static" | "offline" => Ok(Self::Static),
            "live" | "dynamic" => Ok(Self::Live),
            other => Err(anyhow!(
                "unknown dump mode '{}' (expected auto, static, or live)",
                other
            )),
        }
    }
}

/// Stable identifier for every modular collector, usable in `--collectors` / `--skip-collector`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollectorId {
    Metadata,
    Interfaces,
    Vtables,
    Rtti,
    ClassLayouts,
    Schemas,
    Globals,
    Functions,
    Convars,
    Network,
    Resources,
}

impl CollectorId {
    pub const ALL: &'static [CollectorId] = &[
        Self::Metadata,
        Self::Interfaces,
        Self::Vtables,
        Self::Rtti,
        Self::ClassLayouts,
        Self::Schemas,
        Self::Globals,
        Self::Functions,
        Self::Convars,
        Self::Network,
        Self::Resources,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Metadata => "metadata",
            Self::Interfaces => "interfaces",
            Self::Vtables => "vtables",
            Self::Rtti => "rtti",
            Self::ClassLayouts => "class_layouts",
            Self::Schemas => "schemas",
            Self::Globals => "globals",
            Self::Functions => "functions",
            Self::Convars => "convars",
            Self::Network => "network",
            Self::Resources => "resources",
        }
    }

    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "metadata" | "build" | "build_metadata" => Ok(Self::Metadata),
            "interfaces" | "iface" | "ifaces" => Ok(Self::Interfaces),
            "vtables" | "vtable" => Ok(Self::Vtables),
            "rtti" => Ok(Self::Rtti),
            "class_layouts" | "layouts" | "classes" => Ok(Self::ClassLayouts),
            "schemas" | "schema" => Ok(Self::Schemas),
            "globals" | "global" | "offsets" => Ok(Self::Globals),
            "functions" | "funcs" | "patterns" => Ok(Self::Functions),
            "convars" | "convar" | "cvars" => Ok(Self::Convars),
            "network" | "protobufs" | "proto" | "net" => Ok(Self::Network),
            "resources" | "vpk" | "items" => Ok(Self::Resources),
            other => Err(anyhow!(
                "unknown collector '{}'. Valid collectors: {}",
                other,
                Self::ALL
                    .iter()
                    .map(|c| c.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
        }
    }
}

/// Filter controlling which collectors run.
#[derive(Clone, Debug, Default)]
pub struct CollectorSelection {
    /// If non-empty, ONLY these collectors run.
    pub only: BTreeSet<CollectorId>,
    /// Collectors explicitly excluded.
    pub skip: BTreeSet<CollectorId>,
}

impl CollectorSelection {
    pub fn is_enabled(&self, id: CollectorId) -> bool {
        if !self.only.is_empty() && !self.only.contains(&id) {
            return false;
        }
        !self.skip.contains(&id)
    }

    pub fn from_lists(only: &[String], skip: &[String]) -> Result<Self> {
        let mut sel = Self::default();
        for item in only {
            for part in item.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                sel.only.insert(CollectorId::parse(part)?);
            }
        }
        for item in skip {
            for part in item.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                sel.skip.insert(CollectorId::parse(part)?);
            }
        }
        Ok(sel)
    }
}

/// Shared execution context passed across collectors in dependency order.
pub struct CollectorContext {
    pub effective_mode: DumpMode,
    pub install: Option<GameInstall>,
    pub overrides: VersionedOverrides,
    pub build_version: Option<String>,
    pub live_build_number: Option<u32>,
    /// Live module base addresses (lowercase dll name -> base VA), populated in live mode.
    pub live_module_bases: BTreeMap<String, u64>,
    /// Optional live analysis artifacts when attached to `cs2.exe`.
    pub live_analysis: Option<AnalysisResult>,
    pub live_patterns: Option<PatternReport>,
    pub live_protobufs: Option<ProtobufMap>,
    /// Optional path to a previous/baseline `include/` dump for cross-referencing.
    pub baseline_dir: Option<PathBuf>,
    /// When true, collectors also write machine-readable JSON artifacts under `<out>/data/`.
    pub emit_json: bool,
    /// Lazily loaded & shared PE64 images (lowercase dll name -> Arc<PeImage>).
    pe_cache: BTreeMap<String, Arc<PeImage>>,
    /// Cached static scan of `CS2_PATTERNS` `(index -> Option<(rva, matches)>)` shared across collectors.
    static_pattern_hits: Option<Vec<Option<(u64, u32)>>>,

    // Collector outputs (populated sequentially by each collector)
    pub build_metadata: Option<BuildMetadata>,
    pub interfaces_dump: Option<InterfacesDump>,
    pub rtti_dump: Option<RttiDump>,
    pub vtables_dump: Option<VTablesDump>,
    pub schemas_dump: Option<SchemasDump>,
    pub class_layouts_dump: Option<ClassLayoutsDump>,
    pub globals_dump: Option<GlobalsDump>,
    pub functions_dump: Option<FunctionsDump>,
    pub convars_dump: Option<ConVarsDump>,
    pub resources_dump: Option<ResourcesDump>,
    pub network_dump: Option<NetworkDump>,
    /// VPK `*.gameevents` discovered by ResourceCollector and shared with NetworkCollector.
    pub vpk_game_events: Vec<GameEventRecord>,
    /// Set of known Schema System class names (populated by SchemaCollector or live analysis).
    pub known_schema_classes: BTreeSet<String>,
}

impl CollectorContext {
    pub fn new(
        effective_mode: DumpMode,
        install: Option<GameInstall>,
        overrides: VersionedOverrides,
    ) -> Self {
        let build_version = install
            .as_ref()
            .and_then(|i| i.steam_inf.as_ref())
            .and_then(|s| s.build_tag());
        Self {
            effective_mode,
            install,
            overrides,
            build_version,
            live_build_number: None,
            live_module_bases: BTreeMap::new(),
            live_analysis: None,
            live_patterns: None,
            live_protobufs: None,
            baseline_dir: None,
            emit_json: false,
            pe_cache: BTreeMap::new(),
            static_pattern_hits: None,
            build_metadata: None,
            interfaces_dump: None,
            rtti_dump: None,
            vtables_dump: None,
            schemas_dump: None,
            class_layouts_dump: None,
            globals_dump: None,
            functions_dump: None,
            convars_dump: None,
            resources_dump: None,
            network_dump: None,
            vpk_game_events: Vec::new(),
            known_schema_classes: BTreeSet::new(),
        }
    }

    /// Return the best available game version string (steam.inf ClientVersion or live build number).
    pub fn version_tag(&self) -> String {
        self.build_version
            .clone()
            .or_else(|| self.live_build_number.map(|b| b.to_string()))
            .unwrap_or_else(|| "unknown".to_string())
    }

    /// Load (or retrieve cached) [`PeImage`] for `module_name` (case-insensitive).
    pub fn load_pe(&mut self, module_name: &str) -> Result<Arc<PeImage>> {
        let key = module_name.to_ascii_lowercase();
        if let Some(cached) = self.pe_cache.get(&key) {
            return Ok(Arc::clone(cached));
        }
        let path = self
            .install
            .as_ref()
            .and_then(|i| i.module_path(&key))
            .cloned()
            .ok_or_else(|| anyhow!("module '{}' not found in CS2 game directory", module_name))?;
        let pe = Arc::new(
            PeImage::from_file(&path)
                .with_context(|| format!("failed to load PE '{}'", path.display()))?,
        );
        self.pe_cache.insert(key, Arc::clone(&pe));
        Ok(pe)
    }

    /// List all discovered DLL filenames (lowercase) in deterministic sorted order.
    pub fn all_dll_names(&self) -> Vec<String> {
        self.install
            .as_ref()
            .map(|i| i.dll_paths.keys().cloned().collect())
            .unwrap_or_default()
    }

    /// Scan `CS2_PATTERNS` statically once and cache `(resolved_rva, match_count)` per index.
    pub fn get_static_pattern_hits(&mut self) -> Vec<Option<(u64, u32)>> {
        if let Some(ref cached) = self.static_pattern_hits {
            return cached.clone();
        }
        let mut results = Vec::with_capacity(crate::patterns::database::CS2_PATTERNS.len());
        for sig in crate::patterns::database::CS2_PATTERNS {
            let hit = self
                .load_pe(sig.module)
                .ok()
                .and_then(|pe| static_scan_pattern_detailed(&pe, sig));
            results.push(hit);
        }
        self.static_pattern_hits = Some(results.clone());
        results
    }

    /// Build a full [`PatternReport`] from statically scanned `CS2_PATTERNS` so
    /// `--mode static` can emit the real unified `patterns/patterns.h` and `sdk.h`.
    pub fn build_static_pattern_report(&mut self) -> PatternReport {
        use crate::patterns::{PatternHit, ResolveKind, database::CS2_PATTERNS, display_name};
        let cached = self.get_static_pattern_hits();
        let mut hits = Vec::with_capacity(CS2_PATTERNS.len());
        let mut modules = BTreeSet::new();
        let mut found_count = 0usize;
        let mut unique_addrs: BTreeSet<(String, u64)> = BTreeSet::new();

        for (sig, res) in CS2_PATTERNS.iter().zip(cached.iter()) {
            modules.insert(sig.module.to_string());
            let (found, rva, matches, error) = match *res {
                Some((r, m)) => {
                    found_count += 1;
                    unique_addrs.insert((sig.module.to_ascii_lowercase(), r));
                    (true, Some(r), m, None)
                }
                None => (false, None, 0, Some("pattern not found".to_string())),
            };
            let resolve_label = match sig.resolve {
                ResolveKind::None => "raw",
                ResolveKind::Rel32 { .. } => "rel32",
                ResolveKind::RipRel { .. } => "riprel",
            };
            hits.push(PatternHit {
                name: display_name(sig.name),
                raw_name: sig.name.to_string(),
                module: sig.module.to_string(),
                resolve: resolve_label,
                resolve_kind: sig.resolve,
                extra_off: sig.extra_off,
                pattern: sig.needle.to_string(),
                class: sig.class.map(str::to_string),
                method: sig.method.map(str::to_string),
                ret: sig.ret.map(str::to_string),
                args: sig.args.iter().map(|s| (*s).to_string()).collect(),
                is_vfunc: sig.is_vfunc,
                vfunc_interface: sig.vfunc_interface.map(str::to_string),
                prototype: if sig.prototype.is_empty() {
                    None
                } else {
                    Some(sig.prototype.to_string())
                },
                bytes: None,
                pattern_synth: None,
                healed_from: None,
                found,
                match_rva: rva,
                match_va: rva,
                rva,
                va: rva,
                matches,
                error,
                aliases: Vec::new(),
            });
        }

        PatternReport {
            total: CS2_PATTERNS.len(),
            found: found_count,
            unique_functions: unique_addrs.len(),
            modules: modules.into_iter().collect(),
            hits,
        }
    }
}

/// Independent, fault-isolated data collector.
pub trait Collector {
    fn id(&self) -> CollectorId;
    fn name(&self) -> &'static str;
    /// Collect & normalize data into `ctx`, returning primary item count.
    fn collect(&self, ctx: &mut CollectorContext) -> Result<usize>;
    /// Export collected artifacts under `research_dir`, returning relative file paths written.
    fn export(&self, ctx: &CollectorContext, research_dir: &Path) -> Result<Vec<String>>;
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CollectorStatus {
    pub id: CollectorId,
    pub name: String,
    pub status: String, // "ok" | "skipped" | "error"
    pub items: usize,
    pub elapsed_ms: u64,
    pub files: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CollectorRunSummary {
    pub mode: String,
    pub build_version: String,
    pub build_number: Option<u32>,
    pub overrides_loaded: Vec<String>,
    pub total_files_exported: usize,
    pub collectors: Vec<CollectorStatus>,
}

/// Orchestrates running enabled collectors in dependency order with fault isolation.
pub struct CollectorRunner {
    collectors: Vec<Box<dyn Collector>>,
}

impl Default for CollectorRunner {
    fn default() -> Self {
        Self::new()
    }
}

impl CollectorRunner {
    pub fn new() -> Self {
        Self {
            collectors: vec![
                Box::new(BuildMetadataCollector),
                Box::new(InterfaceCollector),
                Box::new(RTTICollector),
                Box::new(SchemaCollector),
                Box::new(VTableCollector),
                Box::new(ClassLayoutCollector),
                Box::new(GlobalObjectsCollector),
                Box::new(FunctionCollector),
                Box::new(ConVarCollector),
                Box::new(ResourceCollector),
                Box::new(NetworkCollector),
            ],
        }
    }

    pub fn with_collectors(collectors: Vec<Box<dyn Collector>>) -> Self {
        Self { collectors }
    }

    pub fn run(
        &self,
        ctx: &mut CollectorContext,
        selection: &CollectorSelection,
        research_dir: &Path,
        cancel: &CancelToken,
        emit: &mut dyn FnMut(DumpEvent),
    ) -> Result<CollectorRunSummary> {
        fs::create_dir_all(research_dir)
            .with_context(|| format!("failed to create {}", research_dir.display()))?;

        let mut statuses = Vec::with_capacity(self.collectors.len());
        let mut total_files = 0usize;

        for collector in &self.collectors {
            cancel.check()?;
            let id = collector.id();
            let name = collector.name().to_string();

            if !selection.is_enabled(id) {
                statuses.push(CollectorStatus {
                    id,
                    name,
                    status: "skipped".to_string(),
                    items: 0,
                    elapsed_ms: 0,
                    files: Vec::new(),
                    error: None,
                });
                continue;
            }

            let t0 = Instant::now();
            match collector.collect(ctx) {
                Ok(items) => match collector.export(ctx, research_dir) {
                    Ok(files) => {
                        let elapsed_ms = t0.elapsed().as_millis() as u64;
                        total_files += files.len();
                        emit(DumpEvent::Ok(format!(
                            "{}: {} items ({} file(s), {} ms)",
                            name,
                            items,
                            files.len(),
                            elapsed_ms
                        )));
                        statuses.push(CollectorStatus {
                            id,
                            name,
                            status: "ok".to_string(),
                            items,
                            elapsed_ms,
                            files,
                            error: None,
                        });
                    }
                    Err(err) => {
                        let elapsed_ms = t0.elapsed().as_millis() as u64;
                        emit(DumpEvent::Warn(format!("{name} export failed: {err}")));
                        statuses.push(CollectorStatus {
                            id,
                            name,
                            status: "error".to_string(),
                            items,
                            elapsed_ms,
                            files: Vec::new(),
                            error: Some(format!("export failed: {err}")),
                        });
                    }
                },
                Err(err) => {
                    let elapsed_ms = t0.elapsed().as_millis() as u64;
                    emit(DumpEvent::Warn(format!("{name} failed: {err}")));
                    statuses.push(CollectorStatus {
                        id,
                        name,
                        status: "error".to_string(),
                        items: 0,
                        elapsed_ms,
                        files: Vec::new(),
                        error: Some(err.to_string()),
                    });
                }
            }
        }

        let summary = CollectorRunSummary {
            mode: ctx.effective_mode.as_str().to_string(),
            build_version: ctx.version_tag(),
            build_number: ctx
                .build_metadata
                .as_ref()
                .and_then(|m| m.build_number)
                .or(ctx.live_build_number),
            overrides_loaded: ctx.overrides.loaded_files.clone(),
            total_files_exported: total_files,
            collectors: statuses,
        };

        if ctx.emit_json {
            let data_dir = research_dir.join("data");
            fs::create_dir_all(&data_dir)?;
            fs::write(
                data_dir.join("summary.json"),
                serde_json::to_string_pretty(&summary)?,
            )?;
        }

        Ok(summary)
    }
}

/// Parse an IDA-style space-separated hex pattern (`"48 8B ? ? ? ? E8"`).
pub fn parse_ida_pattern(pattern: &str) -> Option<(Vec<u8>, Vec<bool>)> {
    let mut bytes = Vec::with_capacity(pattern.len() / 3);
    let mut mask = Vec::with_capacity(pattern.len() / 3);
    for tok in pattern.split_ascii_whitespace() {
        if tok == "?" || tok == "??" {
            bytes.push(0);
            mask.push(false);
        } else if tok.len() == 2 {
            let b = u8::from_str_radix(tok, 16).ok()?;
            bytes.push(b);
            mask.push(true);
        } else {
            return None;
        }
    }
    if bytes.is_empty() {
        return None;
    }
    Some((bytes, mask))
}

fn find_all_in_slice(hay: &[u8], bytes: &[u8], mask: &[bool]) -> Vec<usize> {
    let mut out = Vec::new();
    let need = bytes.len();
    if hay.len() < need {
        return out;
    }
    let first = bytes[0];
    let first_wild = !mask[0];
    let end = hay.len() - need;
    for i in 0..=end {
        if !first_wild && hay[i] != first {
            continue;
        }
        let mut ok = true;
        for j in 1..need {
            if mask[j] && hay[i + j] != bytes[j] {
                ok = false;
                break;
            }
        }
        if ok {
            out.push(i);
        }
    }
    out
}

fn find_first_in_slice(hay: &[u8], bytes: &[u8], mask: &[bool]) -> Option<usize> {
    let need = bytes.len();
    if hay.len() < need {
        return None;
    }
    let first = bytes[0];
    let first_wild = !mask[0];
    let end = hay.len() - need;
    'outer: for i in 0..=end {
        if !first_wild && hay[i] != first {
            continue;
        }
        for j in 1..need {
            if mask[j] && hay[i + j] != bytes[j] {
                continue 'outer;
            }
        }
        return Some(i);
    }
    None
}

/// Scan a mapped [`PeImage`] for `sig`, returning `(resolved_rva, match_count)`.
/// Mirrors `src/patterns/mod.rs` (.text all-hits first, .rdata fallback, full-image last).
pub fn static_scan_pattern_detailed(
    pe: &PeImage,
    sig: &crate::patterns::Pattern,
) -> Option<(u64, u32)> {
    let (bytes, mask) = parse_ida_pattern(sig.needle)?;
    let (match_rva, matches) = if let Some((tva, text)) = pe.text_section() {
        let hits = find_all_in_slice(text, &bytes, &mask);
        if let Some(&first) = hits.first() {
            (tva as u64 + first as u64, hits.len() as u32)
        } else if let Some((rva, rd)) = pe.rdata_section()
            && let Some(o) = find_first_in_slice(rd, &bytes, &mask)
        {
            (rva as u64 + o as u64, 1)
        } else {
            let o = find_first_in_slice(&pe.image, &bytes, &mask)?;
            (o as u64, 1)
        }
    } else {
        let o = find_first_in_slice(&pe.image, &bytes, &mask)?;
        (o as u64, 1)
    };

    let resolved = match sig.resolve {
        crate::patterns::ResolveKind::None => (match_rva as i64 + sig.extra_off) as u64,
        crate::patterns::ResolveKind::Rel32 { rel_off }
        | crate::patterns::ResolveKind::RipRel { rel_off } => {
            let disp = pe.read_i32(match_rva + rel_off as u64)? as i64;
            (match_rva as i64 + rel_off as i64 + 4 + disp + sig.extra_off) as u64
        }
    };

    if (resolved as usize) >= pe.image.len() {
        return None;
    }
    Some((resolved, matches))
}

/// Scan a mapped [`PeImage`] for `sig`, returning only the resolved RVA.
pub fn static_scan_pattern(pe: &PeImage, sig: &crate::patterns::Pattern) -> Option<u64> {
    static_scan_pattern_detailed(pe, sig).map(|(rva, _)| rva)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FailCollector;
    impl Collector for FailCollector {
        fn id(&self) -> CollectorId {
            CollectorId::Interfaces
        }
        fn name(&self) -> &'static str {
            "FailCollector"
        }
        fn collect(&self, _ctx: &mut CollectorContext) -> Result<usize> {
            Err(anyhow!("simulated collector failure"))
        }
        fn export(&self, _ctx: &CollectorContext, _dir: &Path) -> Result<Vec<String>> {
            Ok(vec![])
        }
    }

    struct OkCollector;
    impl Collector for OkCollector {
        fn id(&self) -> CollectorId {
            CollectorId::Globals
        }
        fn name(&self) -> &'static str {
            "OkCollector"
        }
        fn collect(&self, _ctx: &mut CollectorContext) -> Result<usize> {
            Ok(42)
        }
        fn export(&self, _ctx: &CollectorContext, _dir: &Path) -> Result<Vec<String>> {
            Ok(vec!["globals/globals.json".into()])
        }
    }

    #[test]
    fn fault_isolation_continues_after_collector_error() {
        let tmp = std::env::temp_dir().join("cs2_dumper_test_fault_isolation");
        let _ = fs::remove_dir_all(&tmp);
        let runner = CollectorRunner::with_collectors(vec![
            Box::new(FailCollector),
            Box::new(OkCollector),
        ]);
        let mut ctx = CollectorContext::new(DumpMode::Static, None, VersionedOverrides::default());
        let sel = CollectorSelection::default();
        let cancel = CancelToken::new();
        let mut events = Vec::new();

        let summary = runner
            .run(&mut ctx, &sel, &tmp, &cancel, &mut |e| events.push(e))
            .expect("runner should not abort on single collector failure");

        assert_eq!(summary.collectors.len(), 2);
        assert_eq!(summary.collectors[0].status, "error");
        assert_eq!(summary.collectors[1].status, "ok");
        assert_eq!(summary.collectors[1].items, 42);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn collector_selection_only_and_skip() {
        let sel = CollectorSelection::from_lists(
            &["metadata,interfaces,rtti".into()],
            &["rtti".into()],
        )
        .expect("parse selection");
        assert!(sel.is_enabled(CollectorId::Metadata));
        assert!(sel.is_enabled(CollectorId::Interfaces));
        assert!(!sel.is_enabled(CollectorId::Rtti));
        assert!(!sel.is_enabled(CollectorId::Globals));
    }
}
