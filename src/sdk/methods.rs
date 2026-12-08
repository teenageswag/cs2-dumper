//! Method specification loading (`methods.toml`) and resolution against
//! `PatternReport` and `VTableMap`.
//!
//! Strict rules:
//! - Methods are ONLY emitted when explicit `ret` and `args` are provided
//!   (either in `methods.toml` or via explicit fields on `patterns::Pattern`).
//! - Raw Hex-Rays `prototype` strings are NEVER used to infer method types.
//! - Virtual method slot indices are resolved dynamically at dump time by
//!   matching the bound signature's RVA / recovered name against `VTableMap`,
//!   never stored as hardcoded integers.
//! - Any method whose pattern was not found or whose vtable slot could not be
//!   resolved is NOT emitted; it is logged and recorded in `SkippedMethod`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{Context, Result};
use log::warn;
use serde::Deserialize;

use crate::analysis::VTableMap;
use crate::patterns::{PatternHit, PatternReport, ResolveKind};

use super::model::{Method, MethodArg, MethodKind, SkippedMethod};
use super::naming::sanitize_accessor_ident;

/// Top-level `methods.toml` schema.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct MethodsConfig {
    #[serde(default)]
    pub method: Vec<MethodSpec>,
}

/// One explicit method binding in `methods.toml`.
#[derive(Clone, Debug, Deserialize)]
pub struct MethodSpec {
    /// Signature name from `src/patterns/database.rs` (matches `raw_name`, `name`, or `aliases`).
    pub signature: String,
    /// Owning schema class raw name (e.g. `"C_CSPlayerPawn"`).
    pub class: String,
    /// Optional target module (e.g. `"client"` or `"client.dll"`). Defaults to the signature's module.
    #[serde(default)]
    pub module: Option<String>,
    /// C++ method name on the generated class.
    pub method: String,
    /// Explicit C++ return type (e.g. `"bool"`, `"void"`, `"float"`).
    pub ret: String,
    /// Explicit C++ arguments formatted as `"<type> <name>"`.
    #[serde(default)]
    pub args: Vec<String>,
    /// When true, emit as `sdk::vfunc<Ret>(this, slot_idx, ...)` where `slot_idx`
    /// is resolved dynamically from `VTableMap` using the signature's RVA.
    #[serde(default)]
    pub is_vfunc: bool,
    /// Optional interface or RTTI class name to disambiguate vtable slot lookup.
    #[serde(default)]
    pub vfunc_interface: Option<String>,
    /// Emit as a `static` class method (no `this` pointer passed to the native function).
    #[serde(default)]
    pub is_static: bool,
    /// Emit as a `const` member function.
    #[serde(default)]
    pub is_const: bool,
}

impl MethodsConfig {
    pub fn empty() -> Self {
        Self::default()
    }

    pub fn load_toml_str(content: &str) -> Result<Self> {
        toml::from_str(content).context("failed to parse methods.toml")
    }

    pub fn load_file(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let content = std::fs::read_to_string(path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        Self::load_toml_str(&content)
    }
}

/// Parse an explicit `"<type> <name>"` argument entry (e.g. `"const char* label"`, `"int damage"`).
pub fn parse_method_arg(spec: &str) -> Option<MethodArg> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return None;
    }

    // Walk backward from the end to split off the trailing identifier (`name`).
    let bytes = trimmed.as_bytes();
    let mut name_start = bytes.len();
    while name_start > 0 {
        let b = bytes[name_start - 1];
        if b.is_ascii_alphanumeric() || b == b'_' {
            name_start -= 1;
        } else {
            break;
        }
    }

    let name = &trimmed[name_start..];
    let ty = trimmed[..name_start].trim();

    if name.is_empty() || ty.is_empty() || name.as_bytes()[0].is_ascii_digit() {
        return None;
    }

    Some(MethodArg {
        ty: ty.to_string(),
        name: sanitize_accessor_ident(name),
    })
}

/// Normalize a module specification (`"client.dll"` or `"client"`) to lowercase namespace form.
pub fn normalize_mod_key(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("!GlobalTypes") {
        return "global_types".to_string();
    }
    let stem = trimmed
        .strip_suffix(".dll")
        .or_else(|| trimmed.strip_suffix(".DLL"))
        .unwrap_or(trimmed);
    let mut out = String::with_capacity(stem.len());
    for c in stem.chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            out.push(c.to_ascii_lowercase());
        } else {
            out.push('_');
        }
    }
    out
}

/// Resolved methods grouped by `(module_ns, class_raw)`.
pub type ResolvedMethodMap = BTreeMap<(String, String), Vec<Method>>;

/// Resolve all explicit methods from `methods.toml` and annotated `PatternHit` entries.
///
/// Returns:
/// - map keyed by `(module_ns, class_raw)` -> deterministic list of resolved [`Method`]s
/// - list of [`SkippedMethod`] entries for reporting.
pub fn resolve_methods(
    patterns: Option<&PatternReport>,
    vtables: Option<&VTableMap>,
    config: &MethodsConfig,
) -> (ResolvedMethodMap, Vec<SkippedMethod>) {
    let mut by_class: BTreeMap<(String, String), Vec<Method>> = BTreeMap::new();
    let mut skipped: Vec<SkippedMethod> = Vec::new();
    let mut configured_sigs: BTreeSet<String> = BTreeSet::new();

    // Collect combined specs: `methods.toml` entries first (higher priority), then
    // explicit annotations from `PatternHit` (only when class + method + ret are explicitly set).
    let mut specs: Vec<MethodSpec> = Vec::new();
    for spec in &config.method {
        configured_sigs.insert(spec.signature.clone());
        specs.push(spec.clone());
    }

    if let Some(report) = patterns {
        for hit in &report.hits {
            if configured_sigs.contains(&hit.raw_name) || configured_sigs.contains(&hit.name) {
                continue;
            }
            if let (Some(class), Some(method), Some(ret)) = (&hit.class, &hit.method, &hit.ret) {
                specs.push(MethodSpec {
                    signature: if hit.raw_name.is_empty() {
                        hit.name.clone()
                    } else {
                        hit.raw_name.clone()
                    },
                    class: class.clone(),
                    module: Some(hit.module.clone()),
                    method: method.clone(),
                    ret: ret.clone(),
                    args: hit.args.clone(),
                    is_vfunc: hit.is_vfunc,
                    vfunc_interface: hit.vfunc_interface.clone(),
                    is_static: false,
                    is_const: false,
                });
            }
        }
    }

    for spec in specs {
        let ret = spec.ret.trim();
        if ret.is_empty() || spec.method.trim().is_empty() || spec.class.trim().is_empty() {
            warn!(
                "skipping method '{}::{}': explicit class, method, and ret are required",
                spec.class, spec.method
            );
            skipped.push(SkippedMethod {
                class: spec.class,
                method: spec.method,
                signature: spec.signature,
                reason: "missing explicit class, method, or return type".into(),
            });
            continue;
        }

        // Parse explicit argument list; reject malformed args rather than guessing.
        let mut parsed_args = Vec::with_capacity(spec.args.len());
        let mut arg_err = None;
        for raw_arg in &spec.args {
            match parse_method_arg(raw_arg) {
                Some(a) => parsed_args.push(a),
                None => {
                    arg_err = Some(raw_arg.clone());
                    break;
                }
            }
        }
        if let Some(bad) = arg_err {
            warn!(
                "skipping method '{}::{}': invalid argument spec '{}'",
                spec.class, spec.method, bad
            );
            skipped.push(SkippedMethod {
                class: spec.class,
                method: spec.method,
                signature: spec.signature,
                reason: format!("invalid argument spec '{}'", bad),
            });
            continue;
        }

        let Some(report) = patterns else {
            warn!(
                "skipping method '{}::{}' (sig '{}'): pattern pass was not run",
                spec.class, spec.method, spec.signature
            );
            skipped.push(SkippedMethod {
                class: spec.class,
                method: spec.method,
                signature: spec.signature,
                reason: "pattern pass unavailable".into(),
            });
            continue;
        };

        let hit = find_hit(report, &spec.signature, spec.module.as_deref());
        let Some(hit) = hit else {
            warn!(
                "skipping method '{}::{}': signature '{}' not present in pattern report",
                spec.class, spec.method, spec.signature
            );
            skipped.push(SkippedMethod {
                class: spec.class,
                method: spec.method,
                signature: spec.signature,
                reason: "signature not present in pattern report".into(),
            });
            continue;
        };

        if !hit.found {
            warn!(
                "skipping method '{}::{}': pattern '{}' was not found during dump",
                spec.class, spec.method, spec.signature
            );
            skipped.push(SkippedMethod {
                class: spec.class,
                method: spec.method,
                signature: spec.signature,
                reason: "pattern not found during dump".into(),
            });
            continue;
        }

        let target_mod_ns = spec
            .module
            .as_deref()
            .map(normalize_mod_key)
            .unwrap_or_else(|| normalize_mod_key(&hit.module));

        let kind = if spec.is_vfunc {
            match resolve_vfunc_index(hit, vtables, spec.vfunc_interface.as_deref()) {
                Some(index) => MethodKind::Virtual { index },
                None => {
                    warn!(
                        "skipping virtual method '{}::{}': could not resolve vtable slot for signature '{}' (rva {:?})",
                        spec.class, spec.method, spec.signature, hit.rva
                    );
                    skipped.push(SkippedMethod {
                        class: spec.class,
                        method: spec.method,
                        signature: spec.signature,
                        reason: "vtable slot not found for resolved signature".into(),
                    });
                    continue;
                }
            }
        } else if let Some(best) = hit.best_runtime_pattern() {
            let uses_rel32 = hit.pattern_synth.is_none()
                && matches!(
                    hit.resolve_kind,
                    ResolveKind::Rel32 { .. } | ResolveKind::RipRel { .. }
                );
            let rel32 = if uses_rel32 {
                match hit.resolve_kind {
                    ResolveKind::Rel32 { rel_off } | ResolveKind::RipRel { rel_off } => {
                        Some((rel_off, hit.extra_off))
                    }
                    ResolveKind::None => None,
                }
            } else {
                None
            };
            MethodKind::Pattern {
                module: hit.module.clone(),
                pattern: best.to_string(),
                rel32,
                extra_off: if rel32.is_some() || hit.pattern_synth.is_some() {
                    0
                } else {
                    hit.extra_off
                },
            }
        } else {
            let rel32 = match hit.resolve_kind {
                ResolveKind::Rel32 { rel_off } | ResolveKind::RipRel { rel_off } => {
                    Some((rel_off, hit.extra_off))
                }
                ResolveKind::None => None,
            };
            MethodKind::Pattern {
                module: hit.module.clone(),
                pattern: hit.pattern.clone(),
                rel32,
                extra_off: if rel32.is_some() { 0 } else { hit.extra_off },
            }
        };

        let method = Method {
            name: sanitize_accessor_ident(&spec.method),
            ret: ret.to_string(),
            args: parsed_args,
            kind,
            is_static: spec.is_static,
            is_const: spec.is_const,
            source: spec.signature,
        };

        by_class
            .entry((target_mod_ns, spec.class))
            .or_default()
            .push(method);
    }

    for methods in by_class.values_mut() {
        methods.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.source.cmp(&b.source)));
        methods.dedup_by(|a, b| a.name == b.name);
    }

    skipped.sort_by(|a, b| {
        a.class
            .cmp(&b.class)
            .then_with(|| a.method.cmp(&b.method))
            .then_with(|| a.signature.cmp(&b.signature))
    });

    (by_class, skipped)
}

fn find_hit<'a>(
    report: &'a PatternReport,
    signature: &str,
    module_filter: Option<&str>,
) -> Option<&'a PatternHit> {
    let want_mod = module_filter.map(normalize_mod_key);
    report.hits.iter().find(|h| {
        let name_matches = h.raw_name == signature
            || h.name == signature
            || h.aliases.iter().any(|a| a == signature);
        if !name_matches {
            return false;
        }
        match &want_mod {
            Some(m) => normalize_mod_key(&h.module) == *m,
            None => true,
        }
    })
}

/// Resolve the vtable slot index of `hit` from `VTableMap` by matching RVA (or recovered name).
fn resolve_vfunc_index(
    hit: &PatternHit,
    vtables: Option<&VTableMap>,
    iface_filter: Option<&str>,
) -> Option<usize> {
    let vtables = vtables?;

    // Check matching interfaces deterministically (BTreeMap iteration order).
    for ifaces in vtables.values() {
        for (iface_name, info) in ifaces {
            if let Some(filter) = iface_filter {
                let matches_iface =
                    iface_name == filter || info.rtti_class.as_deref() == Some(filter);
                if !matches_iface {
                    continue;
                }
            }
            for (idx, slot) in info.methods.iter().enumerate() {
                let rva_match = hit.rva.is_some_and(|rva| {
                    slot.rva == rva && slot.module.eq_ignore_ascii_case(&hit.module)
                });
                let name_match = slot.name.as_deref().is_some_and(|n| {
                    n == hit.name || n == hit.raw_name || hit.aliases.iter().any(|a| a == n)
                });
                if rva_match || name_match {
                    return Some(idx);
                }
            }
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::{VTableInfo, VTableMethod};

    fn make_hit(raw_name: &str, module: &str, found: bool, rva: Option<u64>) -> PatternHit {
        PatternHit {
            name: raw_name.to_string(),
            raw_name: raw_name.to_string(),
            module: module.to_string(),
            resolve: "raw",
            resolve_kind: ResolveKind::None,
            extra_off: 0,
            pattern: "48 89 5C 24 ?".to_string(),
            class: None,
            method: None,
            ret: None,
            args: Vec::new(),
            is_vfunc: false,
            vfunc_interface: None,
            prototype: Some("char __fastcall sub_1234(__int64 a1, int a2)".into()),
            bytes: None,
            pattern_synth: Some("48 89 5C 24 08 57".into()),
            healed_from: None,
            found,
            match_rva: rva,
            match_va: rva,
            rva,
            va: rva,
            matches: if found { 1 } else { 0 },
            error: None,
            aliases: Vec::new(),
        }
    }

    #[test]
    fn parses_method_args() {
        assert_eq!(
            parse_method_arg("int damage"),
            Some(MethodArg {
                ty: "int".into(),
                name: "damage".into()
            })
        );
        assert_eq!(
            parse_method_arg("const char* label"),
            Some(MethodArg {
                ty: "const char*".into(),
                name: "label".into()
            })
        );
        assert_eq!(parse_method_arg("int"), None);
        assert_eq!(parse_method_arg(""), None);
    }

    #[test]
    fn hex_rays_prototype_alone_does_not_emit_method() {
        let report = PatternReport {
            total: 1,
            found: 1,
            unique_functions: 1,
            modules: vec!["client.dll".into()],
            hits: vec![make_hit(
                "C_CSPlayerPawn_IsAlive",
                "client.dll",
                true,
                Some(0x1000),
            )],
        };
        let (methods, skipped) = resolve_methods(Some(&report), None, &MethodsConfig::empty());
        assert!(methods.is_empty());
        assert!(skipped.is_empty());
    }

    #[test]
    fn resolves_vfunc_index_dynamically_from_vtable_rva() {
        let report = PatternReport {
            total: 2,
            found: 1,
            unique_functions: 1,
            modules: vec!["client.dll".into()],
            hits: vec![
                make_hit("C_CSPlayerPawn_IsAlive", "client.dll", true, Some(0x2200)),
                make_hit("C_CSPlayerPawn_Missing", "client.dll", false, None),
            ],
        };

        let mut vtables: VTableMap = BTreeMap::new();
        let mut client_vts = BTreeMap::new();
        client_vts.insert(
            "PawnIface".into(),
            VTableInfo {
                vtable_rva: 0x5000,
                vtable_module: "client.dll".into(),
                rtti_class: Some("C_CSPlayerPawn".into()),
                methods: vec![
                    VTableMethod {
                        module: "client.dll".into(),
                        rva: 0x1000,
                        name: None,
                    },
                    VTableMethod {
                        module: "client.dll".into(),
                        rva: 0x2200,
                        name: Some("C_CSPlayerPawn_IsAlive".into()),
                    },
                ],
            },
        );
        vtables.insert("client.dll".into(), client_vts);

        let cfg = MethodsConfig::load_toml_str(
            r#"
            [[method]]
            signature = "C_CSPlayerPawn_IsAlive"
            class = "C_CSPlayerPawn"
            module = "client"
            method = "is_alive"
            ret = "bool"
            args = []
            is_vfunc = true

            [[method]]
            signature = "C_CSPlayerPawn_Missing"
            class = "C_CSPlayerPawn"
            module = "client"
            method = "missing_fn"
            ret = "void"
            args = []
            "#,
        )
        .unwrap();

        let (methods, skipped) = resolve_methods(Some(&report), Some(&vtables), &cfg);
        let pawn_methods = methods
            .get(&("client".into(), "C_CSPlayerPawn".into()))
            .unwrap();
        assert_eq!(pawn_methods.len(), 1);
        assert_eq!(pawn_methods[0].name, "is_alive");
        assert_eq!(pawn_methods[0].kind, MethodKind::Virtual { index: 1 });

        assert_eq!(skipped.len(), 1);
        assert_eq!(skipped[0].method, "missing_fn");
    }
}
