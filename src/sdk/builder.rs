//! Builds the unified in-memory [`SdkModel`] once from schema, pattern, and vtable data.

use std::collections::{BTreeMap, BTreeSet};

use heck::ToSnakeCase;
use log::warn;

use crate::analysis::manual_iface::IfaceClass;
use crate::analysis::{Class as RawClass, ClassMetadata, Enum as RawEnum, SchemaMap, VTableMap};
use crate::patterns::{PatternHit, PatternReport, ResolveKind};

use super::methods::{MethodsConfig, normalize_mod_key, resolve_methods};
use super::model::{
    BaseClassRef, BuildReport, Class, Enum, EnumMember, EnumUnderlying, Field, InterfaceHelper,
    InterfaceMethod, InterfaceResolution, MethodArg, Module, OutOfBoundsField, SdkInterface,
    SdkModel, ShadowedField, UnresolvedBase,
};
use super::naming::{NameOverrides, NamesLock, resolve_field_accessors, sanitize_accessor_ident};
use super::type_parser::{parse_type, sanitize_cpp_ident};

const GLOBAL_SCOPE_NS: &str = "global_types";

/// Build the deterministic in-memory [`SdkModel`] from raw dump structures.
///
/// Guarantees:
/// - Never calls `unwrap()` on game data.
/// - Preserves per-module classes (no cross-module deduplication between `client` and `server`).
/// - Emits empty classes (0 fields) so inheritance chains stay intact.
/// - Resolves base classes ONLY within the same module, an explicit `parent_module`,
///   or `global_scope` (`!GlobalTypes`) — never guesses cross-module priorities.
/// - Drops an inherited field from a derived class ONLY when both `raw_name` AND `offset` match.
/// - Validates `field.offset < class.size` for every field and records violations in `BuildReport`.
#[allow(clippy::too_many_arguments)]
pub fn build_model(
    schemas: &SchemaMap,
    patterns: Option<&PatternReport>,
    vtables: Option<&VTableMap>,
    iface_classes: &[IfaceClass],
    overrides: &NameOverrides,
    names_lock: &mut NamesLock,
    methods_cfg: &MethodsConfig,
    build_number: Option<u32>,
) -> SdkModel {
    let mut report = BuildReport::default();

    // 1. Index raw classes by (module_ns, raw_name) without cross-module dedup.
    //    Store module raw_name alongside classes/enums.
    let mut raw_modules: BTreeMap<String, (String, Vec<RawClass>, Vec<RawEnum>)> = BTreeMap::new();
    for (raw_mod_name, (classes, enums)) in schemas {
        let ns = normalize_mod_key(raw_mod_name);
        let entry = raw_modules
            .entry(ns)
            .or_insert_with(|| (raw_mod_name.clone(), Vec::new(), Vec::new()));
        entry.1.extend(classes.iter().cloned());
        entry.2.extend(enums.iter().cloned());
    }

    // Build quick lookup: (module_ns, raw_class_name) -> (module_raw, cpp_name, &RawClass)
    // Deduplicate identical raw_names within the SAME module deterministically (first by field count desc).
    let mut class_index: BTreeMap<(String, String), (String, String, RawClass)> = BTreeMap::new();
    for (mod_ns, (mod_raw, classes, _)) in &raw_modules {
        let mut sorted_cls = classes.clone();
        sorted_cls.sort_by(|a, b| {
            a.name
                .cmp(&b.name)
                .then_with(|| b.fields.len().cmp(&a.fields.len()))
                .then_with(|| b.size.cmp(&a.size))
        });
        for c in sorted_cls {
            let key = (mod_ns.clone(), c.name.clone());
            class_index
                .entry(key)
                .or_insert_with(|| (mod_raw.clone(), sanitize_cpp_ident(&c.name), c));
        }
    }

    // 2. Resolve explicit methods from methods.toml + annotated patterns.
    let (mut resolved_methods, skipped_methods) = resolve_methods(patterns, vtables, methods_cfg);
    report.skipped_methods = skipped_methods;

    // 3. Resolve bases strictly (same module -> explicit parent_module -> global_scope).
    let mut base_map: BTreeMap<(String, String), Option<BaseClassRef>> = BTreeMap::new();
    for ((mod_ns, raw_name), (mod_raw, _, raw_cls)) in &class_index {
        let resolved_base = match raw_cls.parent_name.as_deref() {
            Some(parent_raw) if !parent_raw.is_empty() => resolve_base_strict(
                mod_ns,
                mod_raw,
                raw_name,
                parent_raw,
                raw_cls.parent_module.as_deref(),
                &class_index,
                &mut report,
            ),
            _ => None,
        };
        base_map.insert((mod_ns.clone(), raw_name.clone()), resolved_base);
    }

    // 4. Assemble modules, classes, fields (with inheritance dedup + bounds check), and enums.
    let mut modules: BTreeMap<String, Module> = BTreeMap::new();

    for (mod_ns, (mod_raw, _, raw_enums)) in &raw_modules {
        // Collect all unique classes belonging to this module.
        let mod_class_keys: Vec<String> = class_index
            .keys()
            .filter(|(m, _)| m == mod_ns)
            .map(|(_, name)| name.clone())
            .collect();

        // Build enums deterministically, guarding against enum/class name collisions within the module.
        let class_cpp_names: BTreeSet<String> = mod_class_keys
            .iter()
            .filter_map(|k| {
                class_index
                    .get(&(mod_ns.clone(), k.clone()))
                    .map(|v| v.1.clone())
            })
            .collect();

        let enums = build_module_enums(mod_ns, raw_enums, &class_cpp_names, &mut report);

        let mut built_classes: Vec<Class> = Vec::with_capacity(mod_class_keys.len());
        for raw_name in &mod_class_keys {
            let Some((_, cpp_name, raw_cls)) = class_index.get(&(mod_ns.clone(), raw_name.clone()))
            else {
                continue;
            };
            let base = base_map
                .get(&(mod_ns.clone(), raw_name.clone()))
                .cloned()
                .flatten();

            // Gather ancestor fields (raw_name -> set of offsets) along the resolved base chain.
            let ancestor_fields = collect_ancestor_fields(base.as_ref(), &class_index, &base_map);

            // Filter own fields and validate offset < class.size.
            let mut own_raw_fields: Vec<(&crate::analysis::ClassField, u32)> = Vec::new();
            let mut seen_own_fields: BTreeSet<(String, u32)> = BTreeSet::new();

            for f in &raw_cls.fields {
                if f.offset < 0 {
                    let msg = format!(
                        "{}::{}::{} has negative offset {}; skipping field",
                        mod_raw, raw_name, f.name, f.offset
                    );
                    warn!("{}", msg);
                    report.warnings.push(msg);
                    continue;
                }
                let offset = f.offset as u32;

                // Deduplicate identical (raw_name, offset) within the same class.
                if !seen_own_fields.insert((f.name.clone(), offset)) {
                    continue;
                }

                // Rule 7: remove inherited field ONLY when both raw_name AND offset match.
                if let Some(parent_offsets) = ancestor_fields.get(&f.name) {
                    if parent_offsets.contains(&offset) {
                        continue;
                    }
                    if let Some(&parent_off) = parent_offsets.iter().next() {
                        warn!(
                            "{}::{}::{} shadows ancestor field with different offset (child 0x{:X} != parent 0x{:X}); keeping field",
                            mod_raw, raw_name, f.name, offset, parent_off
                        );
                        report.shadowed_fields_diff_offset.push(ShadowedField {
                            module: mod_raw.clone(),
                            class: raw_name.clone(),
                            field: f.name.clone(),
                            child_offset: offset,
                            parent_offset: parent_off,
                        });
                    }
                }

                // Rule 10: check offset < k_size for every field when class size is known.
                if raw_cls.size > 0 && offset >= raw_cls.size {
                    warn!(
                        "{}::{}::{} offset 0x{:X} is >= k_size 0x{:X}",
                        mod_raw, raw_name, f.name, offset, raw_cls.size
                    );
                    report.out_of_bounds_fields.push(OutOfBoundsField {
                        module: mod_raw.clone(),
                        class: raw_name.clone(),
                        field: f.name.clone(),
                        offset,
                        class_size: raw_cls.size,
                    });
                }

                own_raw_fields.push((f, offset));
            }

            // Sort fields deterministically by (offset, raw_name).
            own_raw_fields.sort_by(|(a, oa), (b, ob)| oa.cmp(ob).then_with(|| a.name.cmp(&b.name)));

            let mut methods = resolved_methods
                .remove(&(mod_ns.clone(), raw_name.clone()))
                .unwrap_or_default();

            // Reserve `k_size`, built-in helper names, and explicit method names so field accessors never collide.
            let mut reserved: BTreeSet<String> = BTreeSet::new();
            reserved.insert("k_size".to_string());
            let builtin_reserved: BTreeSet<&str> =
                super::classes_emit::builtin_reserved_method_names(mod_ns, raw_name)
                    .iter()
                    .copied()
                    .collect();
            for &bname in &builtin_reserved {
                reserved.insert(bname.to_string());
            }
            methods.retain(|m| !builtin_reserved.contains(m.name.as_str()));
            for m in &methods {
                reserved.insert(m.name.clone());
            }

            let field_pairs: Vec<(&str, u32)> = own_raw_fields
                .iter()
                .map(|(f, off)| (f.name.as_str(), *off))
                .collect();
            let accessor_names = resolve_field_accessors(
                mod_raw,
                mod_ns,
                raw_name,
                &field_pairs,
                &reserved,
                overrides,
                names_lock,
            );

            let fields: Vec<Field> = own_raw_fields
                .into_iter()
                .zip(accessor_names)
                .map(|((f, offset), accessor_name)| Field {
                    raw_name: f.name.clone(),
                    accessor_name,
                    ty: parse_type(&f.type_name),
                    raw_type: f.type_name.clone(),
                    offset,
                    metadata: f.metadata.clone(),
                })
                .collect();

            let metadata = raw_cls
                .metadata
                .iter()
                .map(|m| match m {
                    ClassMetadata::NetworkVarNames { name, type_name } => {
                        format!("MNetworkVarNames {} {}", type_name, name)
                    }
                    ClassMetadata::NetworkChangeCallback { name } => {
                        format!("MNetworkChangeCallback {}", name)
                    }
                    ClassMetadata::Unknown { name } => name.clone(),
                })
                .collect();

            built_classes.push(Class {
                raw_name: raw_name.clone(),
                cpp_name: cpp_name.clone(),
                module_raw: mod_raw.clone(),
                module_ns: mod_ns.clone(),
                size: raw_cls.size,
                alignment: raw_cls.alignment,
                base,
                fields,
                methods,
                metadata,
            });
        }

        // Topologically sort classes within this module (deterministic Kahn's algorithm).
        let sorted_classes = topo_sort_classes(built_classes, &mut report);

        if sorted_classes.is_empty() && enums.is_empty() {
            continue;
        }

        modules.insert(
            mod_ns.clone(),
            Module {
                raw_name: mod_raw.clone(),
                ns_name: mod_ns.clone(),
                classes: sorted_classes,
                enums,
            },
        );
    }

    // Any methods targeting a class not found in schemas are logged & reported.
    for ((mod_ns, class_name), leftover) in resolved_methods {
        for m in leftover {
            warn!(
                "skipping method '{}::{}::{}': target class not found in schema",
                mod_ns, class_name, m.name
            );
            report.skipped_methods.push(super::model::SkippedMethod {
                class: class_name.clone(),
                method: m.name,
                signature: m.source,
                reason: format!("target class not found in module '{}'", mod_ns),
            });
        }
    }

    let interfaces = build_interfaces(iface_classes, patterns);
    let pattern_hits = patterns.map(|p| p.hits.clone()).unwrap_or_default();

    SdkModel {
        build_number,
        modules,
        interfaces,
        patterns: pattern_hits,
        report,
    }
}

/// Strictly resolve a base class:
/// 1. Same module (`mod_ns`)
/// 2. Explicit `parent_module` (if read from schema memory)
/// 3. Global scope (`!GlobalTypes` -> `global_types`)
///
/// Never guesses across unrelated modules; unresolved bases become `None` + warning.
fn resolve_base_strict(
    mod_ns: &str,
    mod_raw: &str,
    class_raw: &str,
    parent_raw: &str,
    explicit_parent_mod: Option<&str>,
    class_index: &BTreeMap<(String, String), (String, String, RawClass)>,
    report: &mut BuildReport,
) -> Option<BaseClassRef> {
    if parent_raw == class_raw {
        let msg = format!(
            "{}::{} lists itself as base class; ignoring",
            mod_raw, class_raw
        );
        warn!("{}", msg);
        report.warnings.push(msg);
        return None;
    }

    // 1. Same module.
    if let Some((b_mod_raw, b_cpp, _)) =
        class_index.get(&(mod_ns.to_string(), parent_raw.to_string()))
    {
        return Some(BaseClassRef {
            module_raw: b_mod_raw.clone(),
            module_ns: mod_ns.to_string(),
            raw_name: parent_raw.to_string(),
            cpp_name: b_cpp.clone(),
        });
    }

    // 2. Explicit parent module (from SchemaBaseClass::module_name or fixture).
    if let Some(p_mod_raw) = explicit_parent_mod {
        let p_mod_ns = normalize_mod_key(p_mod_raw);
        if let Some((b_mod_raw, b_cpp, _)) =
            class_index.get(&(p_mod_ns.clone(), parent_raw.to_string()))
        {
            return Some(BaseClassRef {
                module_raw: b_mod_raw.clone(),
                module_ns: p_mod_ns,
                raw_name: parent_raw.to_string(),
                cpp_name: b_cpp.clone(),
            });
        }
    }

    // 3. Global scope (`!GlobalTypes`).
    if mod_ns != GLOBAL_SCOPE_NS
        && let Some((b_mod_raw, b_cpp, _)) =
            class_index.get(&(GLOBAL_SCOPE_NS.to_string(), parent_raw.to_string()))
    {
        return Some(BaseClassRef {
            module_raw: b_mod_raw.clone(),
            module_ns: GLOBAL_SCOPE_NS.to_string(),
            raw_name: parent_raw.to_string(),
            cpp_name: b_cpp.clone(),
        });
    }

    warn!(
        "{}::{}: base class '{}' (parent_module={:?}) not found in same module or global scope; setting base=None",
        mod_raw, class_raw, parent_raw, explicit_parent_mod
    );
    report.unresolved_bases.push(UnresolvedBase {
        module: mod_raw.to_string(),
        class: class_raw.to_string(),
        parent_name: parent_raw.to_string(),
        parent_module: explicit_parent_mod.map(str::to_string),
    });
    None
}

fn collect_ancestor_fields(
    direct_base: Option<&BaseClassRef>,
    class_index: &BTreeMap<(String, String), (String, String, RawClass)>,
    base_map: &BTreeMap<(String, String), Option<BaseClassRef>>,
) -> BTreeMap<String, BTreeSet<u32>> {
    let mut fields: BTreeMap<String, BTreeSet<u32>> = BTreeMap::new();
    let mut visited: BTreeSet<(String, String)> = BTreeSet::new();
    let mut current = direct_base.cloned();

    while let Some(bref) = current {
        let key = (bref.module_ns.clone(), bref.raw_name.clone());
        if !visited.insert(key.clone()) {
            break;
        }
        if let Some((_, _, raw_cls)) = class_index.get(&key) {
            for f in &raw_cls.fields {
                if f.offset >= 0 {
                    fields
                        .entry(f.name.clone())
                        .or_default()
                        .insert(f.offset as u32);
                }
            }
        }
        current = base_map.get(&key).cloned().flatten();
    }

    fields
}

fn build_module_enums(
    mod_ns: &str,
    raw_enums: &[RawEnum],
    class_cpp_names: &BTreeSet<String>,
    report: &mut BuildReport,
) -> Vec<Enum> {
    let mut sorted_raw: Vec<&RawEnum> = raw_enums.iter().collect();
    sorted_raw.sort_by(|a, b| a.name.cmp(&b.name));

    let mut used_names: BTreeSet<String> = BTreeSet::new();
    let mut out = Vec::with_capacity(sorted_raw.len());

    for e in sorted_raw {
        let base_cpp = sanitize_cpp_ident(&e.name);
        let mut cpp_name = if class_cpp_names.contains(&base_cpp) {
            format!("{}_e", base_cpp)
        } else {
            base_cpp.clone()
        };
        let mut counter = 2usize;
        while !used_names.insert(cpp_name.clone()) {
            cpp_name = format!("{}_{}", base_cpp, counter);
            counter += 1;
        }

        let has_negative = e.members.iter().any(|m| m.value < 0) || e.min_value < 0;
        let width = if e.size > 0 { e.size } else { e.alignment };
        let underlying = match width {
            1 => {
                if has_negative {
                    EnumUnderlying::Int8
                } else {
                    EnumUnderlying::UInt8
                }
            }
            2 => {
                if has_negative {
                    EnumUnderlying::Int16
                } else {
                    EnumUnderlying::UInt16
                }
            }
            4 => {
                if has_negative {
                    EnumUnderlying::Int32
                } else {
                    EnumUnderlying::UInt32
                }
            }
            8 => {
                if has_negative {
                    EnumUnderlying::Int64
                } else {
                    EnumUnderlying::UInt64
                }
            }
            other => {
                let msg = format!(
                    "enum {}::{} has non-standard byte width {} (alignment {}); falling back to 32-bit underlying type",
                    mod_ns, e.name, other, e.alignment
                );
                warn!("{}", msg);
                report.warnings.push(msg);
                if has_negative {
                    EnumUnderlying::Int32
                } else {
                    EnumUnderlying::UInt32
                }
            }
        };

        let mut members: Vec<EnumMember> = Vec::with_capacity(e.members.len());
        let mut seen_member_names: BTreeSet<String> = BTreeSet::new();
        for m in &e.members {
            let mut mname = sanitize_cpp_ident(&m.name);
            if !seen_member_names.insert(mname.clone()) {
                let mut idx = 2usize;
                while !seen_member_names.insert(format!("{}_{}", mname, idx)) {
                    idx += 1;
                }
                mname = format!("{}_{}", mname, idx);
            }
            members.push(EnumMember {
                name: mname,
                value: m.value,
                metadata: m.metadata.clone(),
            });
        }
        members.sort_by(|a, b| a.value.cmp(&b.value).then_with(|| a.name.cmp(&b.name)));

        out.push(Enum {
            raw_name: e.name.clone(),
            cpp_name,
            module_ns: mod_ns.to_string(),
            underlying,
            members,
        });
    }

    out.sort_by(|a, b| a.cpp_name.cmp(&b.cpp_name));
    out
}

/// Deterministic Kahn's topological sort using `BTreeSet` as the ready queue.
fn topo_sort_classes(classes: Vec<Class>, report: &mut BuildReport) -> Vec<Class> {
    let mut by_name: BTreeMap<String, Class> = BTreeMap::new();
    for c in classes {
        by_name.insert(c.cpp_name.clone(), c);
    }

    let mut in_degree: BTreeMap<String, usize> = BTreeMap::new();
    let mut children: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

    for (name, c) in &by_name {
        in_degree.entry(name.clone()).or_insert(0);
        if let Some(base) = &c.base
            && base.module_ns == c.module_ns
            && by_name.contains_key(&base.cpp_name)
            && base.cpp_name != *name
        {
            children
                .entry(base.cpp_name.clone())
                .or_default()
                .insert(name.clone());
            *in_degree.entry(name.clone()).or_insert(0) += 1;
        }
    }

    let mut ready: BTreeSet<String> = in_degree
        .iter()
        .filter(|&(_, &deg)| deg == 0)
        .map(|(name, _)| name.clone())
        .collect();

    let mut order: Vec<String> = Vec::with_capacity(by_name.len());
    while let Some(name) = ready.pop_first() {
        order.push(name.clone());
        if let Some(kids) = children.get(&name) {
            for kid in kids {
                if let Some(deg) = in_degree.get_mut(kid) {
                    *deg = deg.saturating_sub(1);
                    if *deg == 0 {
                        ready.insert(kid.clone());
                    }
                }
            }
        }
    }

    if order.len() < by_name.len() {
        let placed: BTreeSet<String> = order.iter().cloned().collect();
        for name in by_name.keys() {
            if !placed.contains(name) {
                let msg = format!("inheritance cycle detected involving class '{}'", name);
                warn!("{}", msg);
                report.warnings.push(msg);
                order.push(name.clone());
            }
        }
    }

    order
        .into_iter()
        .filter_map(|name| by_name.remove(&name))
        .collect()
}

fn build_interfaces(
    iface_classes: &[IfaceClass],
    patterns: Option<&PatternReport>,
) -> Vec<SdkInterface> {
    struct GroupedIface {
        iface: SdkInterface,
        manual_patterns: Vec<String>,
    }

    let mut grouped: BTreeMap<(String, String), GroupedIface> = BTreeMap::new();

    for ic in iface_classes {
        let mod_ns = normalize_mod_key(&ic.module);
        let cpp_name = ic
            .rtti_class
            .as_deref()
            .map(sanitize_cpp_ident)
            .unwrap_or_else(|| sanitize_cpp_ident(&ic.iface_name));

        let entry = grouped
            .entry((mod_ns.clone(), cpp_name.clone()))
            .or_insert_with(|| {
                let mut used_mnames: BTreeSet<String> = BTreeSet::new();
                let methods: Vec<InterfaceMethod> =
                    ic.methods
                        .iter()
                        .map(|m| {
                            let (name, ret, args, curated) =
                                curated_iface_method(&ic.module, &cpp_name, m.index)
                                    .unwrap_or_else(|| {
                                        let base = m
                                            .name
                                            .as_deref()
                                            .map(sanitize_accessor_ident)
                                            .unwrap_or_else(|| format!("method_{}", m.index));
                                        (base, "void".to_string(), Vec::new(), false)
                                    });
                            let final_name = if used_mnames.insert(name.clone()) {
                                name
                            } else {
                                let d = format!("{}_{}", name, m.index);
                                used_mnames.insert(d.clone());
                                d
                            };
                            InterfaceMethod {
                                index: m.index,
                                name: final_name,
                                ret,
                                args,
                                curated,
                            }
                        })
                        .collect();

                let helpers = curated_iface_helpers(&ic.module, &cpp_name, &methods, patterns);
                let (default_field, required) = canonical_interface_field(&ic.module, &cpp_name)
                    .map(|(f, req)| (f.to_string(), req))
                    .unwrap_or_else(|| (derive_interface_field_name(&cpp_name), false));

                GroupedIface {
                    iface: SdkInterface {
                        module_raw: ic.module.clone(),
                        module_ns: mod_ns.clone(),
                        iface_names: Vec::new(),
                        cpp_name: cpp_name.clone(),
                        field_name: default_field,
                        resolution: InterfaceResolution::None,
                        required,
                        methods,
                        helpers,
                    },
                    manual_patterns: Vec::new(),
                }
            });

        if !ic.manual {
            if !entry.iface.iface_names.contains(&ic.iface_name) {
                entry.iface.iface_names.push(ic.iface_name.clone());
                entry.iface.iface_names.sort();
            }
        } else if !entry.manual_patterns.contains(&ic.iface_name) {
            entry.manual_patterns.push(ic.iface_name.clone());
            entry.manual_patterns.sort();
        }
    }

    // Resolve factory method (CreateInterface first, then pattern-backed singleton).
    let mut out: Vec<SdkInterface> = grouped
        .into_values()
        .map(|mut g| {
            if let Some(primary) = g.iface.iface_names.first() {
                g.iface.resolution = InterfaceResolution::CreateInterface {
                    module: g.iface.module_raw.clone(),
                    interface_name: primary.clone(),
                };
            } else if let Some(report) = patterns {
                for pat_name in &g.manual_patterns {
                    if let Some(hit) = find_pattern_hit(report, pat_name, Some(&g.iface.module_raw))
                    {
                        let rel32 = match hit.resolve_kind {
                            ResolveKind::Rel32 { rel_off } | ResolveKind::RipRel { rel_off } => {
                                Some((rel_off, hit.extra_off))
                            }
                            ResolveKind::None => None,
                        };
                        let pat_str = if rel32.is_some() {
                            hit.pattern.clone()
                        } else {
                            hit.pattern_synth
                                .clone()
                                .unwrap_or_else(|| hit.pattern.clone())
                        };
                        g.iface.resolution = InterfaceResolution::Pattern {
                            module: hit.module.clone(),
                            pattern: pat_str,
                            rel32,
                            deref: false,
                        };
                        break;
                    }
                }
            }
            g.iface
        })
        .collect();

    // Disambiguate colliding field_names deterministically across modules.
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for iface in &out {
        *counts.entry(iface.field_name.clone()).or_insert(0) += 1;
    }

    let mut used_fields: BTreeSet<String> = ["setup", "is_ready", "reset"]
        .into_iter()
        .map(str::to_string)
        .collect();

    for iface in &mut out {
        let base = if counts.get(&iface.field_name).copied().unwrap_or(0) > 1
            || used_fields.contains(&iface.field_name)
        {
            format!("{}_{}", iface.field_name, iface.module_ns)
        } else {
            iface.field_name.clone()
        };

        let mut final_name = base.clone();
        let mut idx = 2usize;
        while !used_fields.insert(final_name.clone()) {
            final_name = format!("{}_{}", base, idx);
            idx += 1;
        }
        iface.field_name = final_name;
    }

    out
}

fn find_pattern_hit<'a>(
    report: &'a PatternReport,
    name: &str,
    module_filter: Option<&str>,
) -> Option<&'a PatternHit> {
    let want_mod = module_filter.map(normalize_mod_key);
    report.hits.iter().find(|h| {
        if !h.found {
            return false;
        }
        let name_matches =
            h.raw_name == name || h.name == name || h.aliases.iter().any(|a| a == name);
        if !name_matches {
            return false;
        }
        match &want_mod {
            Some(m) => normalize_mod_key(&h.module) == *m,
            None => true,
        }
    })
}

fn escape_cpp_literal(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            _ => out.push(c),
        }
    }
    out
}

/// Canonical short field names on `sdk::Interfaces` for key Source 2 interfaces,
/// paired with `required` (checked by `sdk::Interfaces::is_ready()`).
fn canonical_interface_field(module: &str, class: &str) -> Option<(&'static str, bool)> {
    match (module, class) {
        ("schemasystem.dll", "CSchemaSystem") => Some(("schema_system", true)),
        ("inputsystem.dll", "CInputSystem") => Some(("input_system", true)),
        ("engine2.dll", "CEngineClient") => Some(("engine_client", true)),
        ("tier0.dll", "CCvar") => Some(("convar", true)),
        ("client.dll", "CCSGOInput") => Some(("csgo_input", false)),
        ("engine2.dll", "CEnginePVSManager") => Some(("pvs_manager", false)),
        ("panorama.dll", "CPanoramaUIEngine") => Some(("panorama_ui_engine", false)),
        ("client.dll", "CSource2Client") => Some(("source2_client", false)),
        ("client.dll", "CPrediction") => Some(("prediction", false)),
        ("client.dll", "CCSInventoryManager") => Some(("inventory_manager", false)),
        ("client.dll", "ClientModeCSNormal") => Some(("client_mode", false)),
        ("engine2.dll", "CGameResourceService") => Some(("game_resource_service", false)),
        ("engine2.dll", "CGameEventSystem") => Some(("game_event_system", false)),
        ("materialsystem2.dll", "CMaterialSystem2") => Some(("material_system", false)),
        ("scenesystem.dll", "CSceneSystem") => Some(("scene_system", false)),
        ("resourcesystem.dll", "CResourceSystem") => Some(("resource_system", false)),
        ("networksystem.dll", "CNetworkSystem") => Some(("network_system", false)),
        ("localize.dll", "CLocalize") => Some(("localize", false)),
        ("soundsystem.dll", "CSoundSystem") => Some(("sound_system", false)),
        ("particles.dll", "CParticleSystemMgr") => Some(("particle_system_mgr", false)),
        ("rendersystemdx11.dll", "CRenderDeviceMgrDx11") => Some(("render_device_mgr", false)),
        ("animationsystem.dll", "CAnimationSystem") => Some(("animation_system", false)),
        _ => None,
    }
}

fn derive_interface_field_name(cpp_name: &str) -> String {
    let trimmed = if cpp_name.len() >= 2
        && cpp_name.starts_with('C')
        && cpp_name.as_bytes()[1].is_ascii_uppercase()
    {
        &cpp_name[1..]
    } else {
        cpp_name
    };
    let snake = trimmed.to_snake_case();
    sanitize_accessor_ident(&snake)
}

fn curated_iface_method(
    module: &str,
    class: &str,
    index: usize,
) -> Option<(String, String, Vec<MethodArg>, bool)> {
    match (module, class, index) {
        ("inputsystem.dll", "CInputSystem", 76) => Some((
            "SetRelativeMouseMode".into(),
            "void".into(),
            vec![MethodArg {
                ty: "bool".into(),
                name: "enabled".into(),
            }],
            true,
        )),
        ("panorama.dll", "CPanoramaUIEngine", 13) => {
            Some(("GetUIEngine".into(), "void*".into(), Vec::new(), true))
        }
        ("engine2.dll", "CEnginePVSManager", 6) => Some((
            "SetPvsEnabled".into(),
            "void".into(),
            vec![MethodArg {
                ty: "bool".into(),
                name: "enabled".into(),
            }],
            true,
        )),
        _ => None,
    }
}

/// Non-virtual inline helper methods attached to key interface structs.
/// Because they are non-virtual, they add zero bytes to the object/vtable layout.
fn curated_iface_helpers(
    module: &str,
    class: &str,
    methods: &[InterfaceMethod],
    patterns: Option<&PatternReport>,
) -> Vec<InterfaceHelper> {
    let mut out = Vec::new();
    let has_method = |name: &str| methods.iter().any(|m| m.name == name);

    match (module, class) {
        ("inputsystem.dll", "CInputSystem") => {
            if has_method("SetRelativeMouseMode") {
                out.push(InterfaceHelper {
                    name: "set_relative_mouse_mode".into(),
                    ret: "void".into(),
                    args: vec![MethodArg {
                        ty: "bool".into(),
                        name: "enabled".into(),
                    }],
                    is_const: false,
                    body: "SetRelativeMouseMode(enabled);".into(),
                });
            }
        }
        ("panorama.dll", "CPanoramaUIEngine") => {
            if has_method("GetUIEngine") {
                out.push(InterfaceHelper {
                    name: "get_ui_engine".into(),
                    ret: "void*".into(),
                    args: Vec::new(),
                    is_const: false,
                    body: "return GetUIEngine();".into(),
                });
            }
        }
        ("engine2.dll", "CEnginePVSManager") => {
            if has_method("SetPvsEnabled") {
                out.push(InterfaceHelper {
                    name: "set_pvs_enabled".into(),
                    ret: "void".into(),
                    args: vec![MethodArg {
                        ty: "bool".into(),
                        name: "enabled".into(),
                    }],
                    is_const: false,
                    body: "SetPvsEnabled(enabled);".into(),
                });
            }
        }
        ("engine2.dll", "CEngineClient") => {
            if let Some(report) = patterns {
                if let Some(hit) = find_pattern_hit(report, "IsInGame", Some("engine2.dll")) {
                    let pat =
                        escape_cpp_literal(hit.pattern_synth.as_deref().unwrap_or(&hit.pattern));
                    out.push(InterfaceHelper {
                        name: "is_in_game".into(),
                        ret: "bool".into(),
                        args: Vec::new(),
                        is_const: true,
                        body: format!(
                            "using fn_t = bool(__fastcall*)(const void*);\n        static const auto fn = reinterpret_cast<fn_t>(::sdk::find(\"engine2.dll\", \"{}\"));\n        return fn ? fn(this) : false;",
                            pat
                        ),
                    });
                }
                if let Some(hit) =
                    find_pattern_hit(report, "Engine_IsConnected", Some("engine2.dll"))
                {
                    let pat =
                        escape_cpp_literal(hit.pattern_synth.as_deref().unwrap_or(&hit.pattern));
                    out.push(InterfaceHelper {
                        name: "is_connected".into(),
                        ret: "bool".into(),
                        args: Vec::new(),
                        is_const: true,
                        body: format!(
                            "using fn_t = bool(__fastcall*)(const void*);\n        static const auto fn = reinterpret_cast<fn_t>(::sdk::find(\"engine2.dll\", \"{}\"));\n        return fn ? fn(this) : false;",
                            pat
                        ),
                    });
                }
            }
        }
        ("client.dll", "CCSGOInput") => {
            if let Some(report) = patterns {
                if let Some(hit) = find_pattern_hit(report, "GetViewAngles", Some("client.dll")) {
                    let pat =
                        escape_cpp_literal(hit.pattern_synth.as_deref().unwrap_or(&hit.pattern));
                    out.push(InterfaceHelper {
                        name: "get_view_angles".into(),
                        ret: "::sdk::QAngle".into(),
                        args: vec![MethodArg { ty: "int".into(), name: "split_screen_slot = 0".into() }],
                        is_const: false,
                        body: format!(
                            "using fn_t = ::sdk::QAngle*(__fastcall*)(void*, int);\n        static const auto fn = reinterpret_cast<fn_t>(::sdk::find(\"client.dll\", \"{}\"));\n        if (!fn) return {{}};\n        auto* ang = fn(this, split_screen_slot);\n        return ang ? *ang : ::sdk::QAngle{{}};",
                            pat
                        ),
                    });
                }
                if let Some(hit) = find_pattern_hit(report, "SetViewAngles", Some("client.dll")) {
                    let pat =
                        escape_cpp_literal(hit.pattern_synth.as_deref().unwrap_or(&hit.pattern));
                    out.push(InterfaceHelper {
                        name: "set_view_angles".into(),
                        ret: "void".into(),
                        args: vec![
                            MethodArg { ty: "const ::sdk::QAngle&".into(), name: "angles".into() },
                            MethodArg { ty: "int".into(), name: "split_screen_slot = 0".into() },
                        ],
                        is_const: false,
                        body: format!(
                            "using fn_t = void(__fastcall*)(void*, int, const ::sdk::QAngle*);\n        static const auto fn = reinterpret_cast<fn_t>(::sdk::find(\"client.dll\", \"{}\"));\n        if (fn) fn(this, split_screen_slot, &angles);",
                            pat
                        ),
                    });
                }
            }
        }
        ("tier0.dll", "CCvar") => {
            out.push(InterfaceHelper {
                name: "setup".into(),
                ret: "bool".into(),
                args: Vec::new(),
                is_const: false,
                body: "return ::sdk::detail::ConVarCache::populate_from_cvar(this);".into(),
            });
            out.push(InterfaceHelper {
                name: "get_convar".into(),
                ret: "::sdk::CConVar*".into(),
                args: vec![MethodArg {
                    ty: "const char*".into(),
                    name: "name".into(),
                }],
                is_const: false,
                body: "return ::sdk::detail::ConVarCache::find(this, name);".into(),
            });
            out.push(InterfaceHelper {
                name: "find_var".into(),
                ret: "::sdk::CConVar*".into(),
                args: vec![MethodArg {
                    ty: "const char*".into(),
                    name: "name".into(),
                }],
                is_const: false,
                body: "return get_convar(name);".into(),
            });
            out.push(InterfaceHelper {
                name: "convar_count".into(),
                ret: "std::size_t".into(),
                args: Vec::new(),
                is_const: true,
                body: "return ::sdk::detail::ConVarCache::count();".into(),
            });
        }
        ("schemasystem.dll", "CSchemaSystem") => {
            out.push(InterfaceHelper {
                name: "global_type_scope".into(),
                ret: "::sdk::CSchemaSystemTypeScope*".into(),
                args: Vec::new(),
                is_const: false,
                body: "return ::sdk::vfunc<::sdk::CSchemaSystemTypeScope*>(this, 11);".into(),
            });
            out.push(InterfaceHelper {
                name: "find_type_scope_for_module".into(),
                ret: "::sdk::CSchemaSystemTypeScope*".into(),
                args: vec![MethodArg { ty: "const char*".into(), name: "module_name".into() }],
                is_const: false,
                body: "return ::sdk::vfunc<::sdk::CSchemaSystemTypeScope*>(this, 13, module_name, nullptr);".into(),
            });
        }
        _ => {}
    }

    out
}
