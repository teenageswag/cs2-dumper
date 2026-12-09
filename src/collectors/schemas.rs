//! `SchemaCollector` — comprehensive Source 2 Schema System collector supporting
//! both live `ISchemaSystem` memory dumps and static PE `.data`/`.rdata`
//! `SchemaClassInfoData_t` / `SchemaEnumInfoData_t` extraction across all 52+
//! `InstallSchemaBindings`-exporting CS2 DLLs.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::analysis::{ClassMetadata, SchemaMap};
use crate::binary::PeImage;
use crate::provenance::{Confidence, DataSource};

use super::rtti::is_valid_cpp_ident;
use super::{Collector, CollectorContext, CollectorId};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SchemaBaseRecord {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub module: Option<String>,
    pub offset: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SchemaFieldRecord {
    pub name: String,
    pub type_name: String,
    pub offset: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub metadata: Vec<String>,
    pub is_networked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wrapper_kind: Option<String>,
    pub type_confidence: Confidence,
    pub confidence: Confidence,
    pub source: DataSource,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SchemaStaticFieldRecord {
    pub name: String,
    pub type_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_va: Option<String>,
    pub confidence: Confidence,
    pub source: DataSource,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SchemaClassMetadataRecord {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub var_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub var_type: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SchemaClassRecord {
    pub name: String,
    pub module: String,
    pub size: u32,
    pub alignment: u8,
    pub base_classes: Vec<SchemaBaseRecord>,
    pub metadata: Vec<SchemaClassMetadataRecord>,
    pub fields: Vec<SchemaFieldRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub static_fields: Vec<SchemaStaticFieldRecord>,
    pub confidence: Confidence,
    pub source: DataSource,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SchemaEnumMemberRecord {
    pub name: String,
    pub value: i64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub metadata: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SchemaEnumRecord {
    pub name: String,
    pub module: String,
    pub size: u8,
    pub alignment: u8,
    pub min_value: i64,
    pub max_value: i64,
    pub members: Vec<SchemaEnumMemberRecord>,
    pub confidence: Confidence,
    pub source: DataSource,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SchemaScopeRecord {
    pub module: String,
    pub class_count: usize,
    pub field_count: usize,
    pub enum_count: usize,
    pub classes: Vec<SchemaClassRecord>,
    pub enums: Vec<SchemaEnumRecord>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SchemasDump {
    pub build_version: String,
    pub mode: String,
    pub total_scopes: usize,
    pub total_classes: usize,
    pub total_fields: usize,
    pub total_enums: usize,
    pub total_static_fields: usize,
    pub networked_fields: usize,
    pub template_fields: usize,
    pub utl_vector_fields: usize,
    pub handle_fields: usize,
    pub metadata_tag_counts: BTreeMap<String, usize>,
    pub scope_counts: BTreeMap<String, (usize, usize, usize)>,
    #[serde(skip)]
    pub scopes: BTreeMap<String, SchemaScopeRecord>,
}

pub struct SchemaCollector;

impl Collector for SchemaCollector {
    fn id(&self) -> CollectorId {
        CollectorId::Schemas
    }

    fn name(&self) -> &'static str {
        "SchemaCollector"
    }

    fn collect(&self, ctx: &mut CollectorContext) -> Result<usize> {
        let mut dump = SchemasDump {
            build_version: ctx.version_tag(),
            mode: ctx.effective_mode.as_str().to_string(),
            ..Default::default()
        };

        // 1. Live SchemaSystem dump (complete runtime reflection including `!GlobalTypes`).
        if let Some(ref live) = ctx.live_analysis
            && !live.schemas.is_empty()
        {
            ingest_live_schemas(&mut dump, &live.schemas);
        }

        // 2. Static PE schema extraction across all `InstallSchemaBindings`-exporting DLLs.
        //    In live mode this fills in any DLL not loaded in the current process;
        //    in static mode this extracts all 52 Source 2 modules directly from disk!
        let baseline_types = ctx
            .baseline_dir
            .as_deref()
            .map(load_baseline_field_types)
            .unwrap_or_default();

        let dlls = ctx.all_dll_names();
        for dll in dlls {
            let Ok(pe) = ctx.load_pe(&dll) else {
                continue;
            };
            if !pe.exports.contains_key("InstallSchemaBindings") {
                continue;
            }
            if dump.scopes.contains_key(&pe.name) {
                continue;
            }
            let (classes, enums) = extract_static_pe_schemas(&pe, &baseline_types);
            if classes.is_empty() && enums.is_empty() {
                continue;
            }
            let field_count: usize = classes.iter().map(|c| c.fields.len()).sum();
            let scope = SchemaScopeRecord {
                module: pe.name.clone(),
                class_count: classes.len(),
                field_count,
                enum_count: enums.len(),
                classes,
                enums,
            };
            dump.scopes.insert(pe.name.clone(), scope);
        }

        // Normalize & compute aggregate metrics deterministically.
        for (mod_name, scope) in &mut dump.scopes {
            scope.classes.sort_by(|a, b| a.name.cmp(&b.name));
            for c in &mut scope.classes {
                c.fields
                    .sort_by(|a, b| a.offset.cmp(&b.offset).then_with(|| a.name.cmp(&b.name)));
            }
            scope.enums.sort_by(|a, b| a.name.cmp(&b.name));
            scope.class_count = scope.classes.len();
            scope.field_count = scope.classes.iter().map(|c| c.fields.len()).sum();
            scope.enum_count = scope.enums.len();

            dump.total_scopes += 1;
            dump.total_classes += scope.class_count;
            dump.total_fields += scope.field_count;
            dump.total_enums += scope.enum_count;
            dump.scope_counts.insert(
                mod_name.clone(),
                (scope.class_count, scope.field_count, scope.enum_count),
            );

            for c in &scope.classes {
                dump.total_static_fields += c.static_fields.len();
                for m in &c.metadata {
                    *dump.metadata_tag_counts.entry(m.name.clone()).or_default() += 1;
                }
                for f in &c.fields {
                    if f.is_networked {
                        dump.networked_fields += 1;
                    }
                    if f.type_name.contains('<') {
                        dump.template_fields += 1;
                    }
                    if f.type_name.contains("CUtlVector") || f.type_name.contains("UtlVector") {
                        dump.utl_vector_fields += 1;
                    }
                    if f.type_name.contains("CHandle<") {
                        dump.handle_fields += 1;
                    }
                    for tag in &f.metadata {
                        *dump.metadata_tag_counts.entry(tag.clone()).or_default() += 1;
                    }
                }
            }
        }

        for scope in dump.scopes.values() {
            for c in &scope.classes {
                ctx.known_schema_classes.insert(c.name.clone());
            }
        }
        let count = dump.total_classes;
        ctx.schemas_dump = Some(dump);
        Ok(count)
    }

    fn export(&self, ctx: &CollectorContext, out_dir: &Path) -> Result<Vec<String>> {
        let Some(ref dump) = ctx.schemas_dump else {
            return Ok(Vec::new());
        };
        let mut written = Vec::new();
        // C++23 schema headers are emitted directly into `classes/modules/*.h` by `sdk::write_sdk`
        // (both live and static modes) so there are zero duplicate schema headers.
        if ctx.emit_json {
            let dir = out_dir.join("data").join("schemas");
            let mod_dir = dir.join("modules");
            fs::create_dir_all(&mod_dir)?;

            fs::write(
                dir.join("schemas_summary.json"),
                serde_json::to_string_pretty(dump)?,
            )?;
            written.push("data/schemas/schemas_summary.json".to_string());

            for (mod_name, scope) in &dump.scopes {
                let safe = sanitize_scope_filename(mod_name);
                let json_rel = format!("data/schemas/modules/{safe}.json");
                fs::write(
                    out_dir.join(&json_rel),
                    serde_json::to_string_pretty(scope)?,
                )?;
                written.push(json_rel);
            }
        }

        Ok(written)
    }
}

fn ingest_live_schemas(dump: &mut SchemasDump, live: &SchemaMap) {
    for (mod_name, (raw_classes, raw_enums)) in live {
        let mut classes = Vec::with_capacity(raw_classes.len());
        for c in raw_classes {
            let base_classes = c
                .base_classes
                .iter()
                .map(|b| SchemaBaseRecord {
                    name: b.name.clone(),
                    module: b.module.clone(),
                    offset: b.offset,
                })
                .collect();
            let metadata = c
                .metadata
                .iter()
                .map(|m| match m {
                    ClassMetadata::Unknown { name } => SchemaClassMetadataRecord {
                        name: name.clone(),
                        var_name: None,
                        var_type: None,
                    },
                    ClassMetadata::NetworkChangeCallback { name } => SchemaClassMetadataRecord {
                        name: "MNetworkChangeCallback".to_string(),
                        var_name: Some(name.clone()),
                        var_type: None,
                    },
                    ClassMetadata::NetworkVarNames { name, type_name } => {
                        SchemaClassMetadataRecord {
                            name: "MNetworkVarNames".to_string(),
                            var_name: Some(name.clone()),
                            var_type: Some(type_name.clone()),
                        }
                    }
                })
                .collect();
            let fields = c
                .fields
                .iter()
                .filter(|f| f.offset >= 0)
                .map(|f| {
                    let is_net = f.metadata.iter().any(|m| m.starts_with("MNetwork"));
                    let wrapper = classify_wrapper(&f.type_name);
                    SchemaFieldRecord {
                        name: f.name.clone(),
                        type_name: f.type_name.clone(),
                        offset: f.offset as u32,
                        metadata: f.metadata.clone(),
                        is_networked: is_net,
                        wrapper_kind: wrapper,
                        type_confidence: Confidence::Confirmed,
                        confidence: Confidence::Confirmed,
                        source: DataSource::Schema,
                    }
                })
                .collect();
            classes.push(SchemaClassRecord {
                name: c.name.clone(),
                module: mod_name.clone(),
                size: c.size,
                alignment: c.alignment,
                base_classes,
                metadata,
                fields,
                static_fields: Vec::new(),
                confidence: Confidence::Confirmed,
                source: DataSource::Schema,
            });
        }

        let enums: Vec<SchemaEnumRecord> = raw_enums
            .iter()
            .map(|e| SchemaEnumRecord {
                name: e.name.clone(),
                module: mod_name.clone(),
                size: e.size,
                alignment: e.alignment,
                min_value: e.min_value,
                max_value: e.max_value,
                members: e
                    .members
                    .iter()
                    .map(|m| SchemaEnumMemberRecord {
                        name: m.name.clone(),
                        value: m.value,
                        metadata: m.metadata.clone(),
                    })
                    .collect(),
                confidence: Confidence::Confirmed,
                source: DataSource::Schema,
            })
            .collect();

        let field_count = classes.iter().map(|c| c.fields.len()).sum();
        dump.scopes.insert(
            mod_name.clone(),
            SchemaScopeRecord {
                module: mod_name.clone(),
                class_count: classes.len(),
                field_count,
                enum_count: enums.len(),
                classes,
                enums,
            },
        );
    }
}

/// Baseline field enrichment `(module_lower, class_name, field_name) -> (type_name, offset, metadata)`
/// loaded from `include/schemas/schemas.json` when available, strictly used to annotate
/// static-PE schema fields whose runtime `SchemaType*` pointer is populated by `InstallSchemaBindings`.
type BaselineTypeMap = HashMap<(String, String, String), (String, u32, Vec<String>)>;

fn load_baseline_field_types(baseline_dir: &Path) -> BaselineTypeMap {
    let mut map = BaselineTypeMap::new();
    let path = baseline_dir.join("schemas").join("schemas.json");
    let Ok(raw) = fs::read_to_string(&path) else {
        return map;
    };
    let text = raw.trim_start_matches('\u{feff}');
    let Ok(v) = serde_json::from_str::<serde_json::Value>(text) else {
        return map;
    };
    let Some(obj) = v.as_object() else {
        return map;
    };
    for (mod_name, mval) in obj {
        let mod_l = mod_name.to_ascii_lowercase();
        let Some(classes) = mval.get("classes").and_then(|c| c.as_array()) else {
            continue;
        };
        for cls in classes {
            let Some(cname) = cls.get("name").and_then(|n| n.as_str()) else {
                continue;
            };
            let Some(fields) = cls.get("fields").and_then(|f| f.as_array()) else {
                continue;
            };
            for fld in fields {
                let ftype = fld
                    .get("type")
                    .or_else(|| fld.get("type_name"))
                    .and_then(|x| x.as_str());
                if let (Some(fname), Some(ftype), Some(foff)) = (
                    fld.get("name").and_then(|x| x.as_str()),
                    ftype,
                    fld.get("offset").and_then(|x| x.as_u64()),
                ) {
                    let meta: Vec<String> = fld
                        .get("metadata")
                        .and_then(|m| m.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|x| {
                                    x.as_str().map(str::to_string).or_else(|| {
                                        x.get("name").and_then(|n| n.as_str()).map(str::to_string)
                                    })
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    map.insert(
                        (mod_l.clone(), cname.to_string(), fname.to_string()),
                        (ftype.to_string(), foff as u32, meta),
                    );
                }
            }
        }
    }
    map
}

/// Statically extract `SchemaClassInfoData_t` and `SchemaEnumInfoData_t` tables embedded
/// in `.data`/`.rdata` of a Source 2 DLL on disk (verified on CS2 build 2000952).
pub fn extract_static_pe_schemas(
    pe: &PeImage,
    baseline_types: &BaselineTypeMap,
) -> (Vec<SchemaClassRecord>, Vec<SchemaEnumRecord>) {
    let mut classes_by_name: BTreeMap<String, SchemaClassRecord> = BTreeMap::new();
    let mut enums_by_name: BTreeMap<String, SchemaEnumRecord> = BTreeMap::new();
    let mod_lower = pe.name.to_ascii_lowercase();

    for sec in &pe.sections {
        if sec.is_executable() || !matches!(sec.name.as_str(), ".data" | ".rdata") {
            continue;
        }
        let lo = sec.virtual_address as usize;
        let len = sec.virtual_size.max(sec.raw_size) as usize;
        let hi = lo.saturating_add(len).min(pe.image.len());
        if hi < lo + 0x50 {
            continue;
        }

        let mut rva = lo as u64;
        let end = (hi - 0x50) as u64;
        while rva <= end {
            // Candidate static `SchemaClassInfoData_t` check (verified on CS2 build 2000952):
            // +0x00: 0 (runtime next/base ptr)
            // +0x08: name_va (valid identifier string in image)
            // +0x10: 0 or binary_name_va
            // +0x18: 0 or module_name_va
            // +0x20: size: u32 (1..=0x40000)
            // +0x24: field_count: u16 (0..=2000)
            // +0x26: static_metadata_count: u16 (0..=256)
            // +0x28: alignment: u8 (power of two <= 64 or 0)
            // +0x29: has_base_class: u8 (0..=16)
            // +0x30: fields_va (if field_count > 0, must point inside data section & validate fields)
            // +0x38: base_classes_va (if has_base_class > 0)
            let q0 = pe.read_u64(rva).unwrap_or(1);
            if q0 == 0
                && let Some(name_va) = pe.read_u64(rva + 0x08)
                && let Some(cname) = pe.read_ascii_at_va(name_va, 160)
                && looks_like_schema_type_name(&cname)
            {
                let size = pe.read_u32(rva + 0x20).unwrap_or(0);
                let field_count = pe.read_u16(rva + 0x24).unwrap_or(0) as usize;
                let meta_count = pe.read_u16(rva + 0x26).unwrap_or(0) as usize;
                let align = pe.read_u8(rva + 0x28).unwrap_or(0xFF);
                let has_base = pe.read_u8(rva + 0x29).unwrap_or(0xFF);
                let fields_va = pe.read_u64(rva + 0x30).unwrap_or(0);
                let base_va = pe.read_u64(rva + 0x38).unwrap_or(0);

                let align_ok = matches!(align, 0 | 1 | 2 | 4 | 8 | 16 | 32 | 64 | 255);
                let size_ok = (1..=0x80000).contains(&size);
                let counts_ok = field_count <= 2048 && meta_count <= 256 && has_base <= 16;

                if size_ok
                    && align_ok
                    && counts_ok
                    && (field_count > 0 || has_base > 0)
                    && let Some(fields) = parse_static_fields(
                        pe,
                        &mod_lower,
                        &cname,
                        fields_va,
                        field_count,
                        size,
                        baseline_types,
                    )
                {
                    let base_classes =
                        parse_static_bases(pe, base_va, has_base as usize);
                    // Require either valid fields or valid resolved base class to avoid false positives
                    if !fields.is_empty() || !base_classes.is_empty() {
                        let meta_va = pe.read_u64(rva + 0x40).unwrap_or(0);
                        let metadata = parse_static_class_metadata(pe, meta_va, meta_count);

                        let rec = SchemaClassRecord {
                            name: cname.clone(),
                            module: pe.name.clone(),
                            size,
                            alignment: if align == 255 { 0 } else { align },
                            base_classes,
                            metadata,
                            fields,
                            static_fields: Vec::new(),
                            confidence: Confidence::Confirmed,
                            source: DataSource::Schema,
                        };
                        classes_by_name
                            .entry(cname)
                            .and_modify(|e| {
                                if rec.fields.len() > e.fields.len() {
                                    *e = rec.clone();
                                }
                            })
                            .or_insert(rec);
                        rva += 0x50;
                        continue;
                    }
                }

                // Also check candidate static `SchemaEnumInfoData_t`:
                // +0x00: 0, +0x08: name_va, +0x18: size(u8 in {1,2,4,8}), +0x19: align, +0x1C: enum_cnt(u16), +0x20: enumerators_va
                if let Some(enum_rec) = try_parse_static_enum(pe, rva, &cname) {
                    enums_by_name.entry(enum_rec.name.clone()).or_insert(enum_rec);
                    rva += 0x38;
                    continue;
                }
            }
            rva += 8;
        }
    }

    (
        classes_by_name.into_values().collect(),
        enums_by_name.into_values().collect(),
    )
}

fn parse_static_fields(
    pe: &PeImage,
    mod_lower: &str,
    class_name: &str,
    fields_va: u64,
    field_count: usize,
    class_size: u32,
    baseline_types: &BaselineTypeMap,
) -> Option<Vec<SchemaFieldRecord>> {
    if field_count == 0 {
        return if fields_va == 0 {
            Some(Vec::new())
        } else {
            None
        };
    }
    let fields_rva = pe.va_to_rva(fields_va)?;
    if !pe.is_data_rva(fields_rva) {
        return None;
    }

    let mut out = Vec::with_capacity(field_count);
    let mut seen = BTreeSet::new();
    for i in 0..field_count {
        let frva = fields_rva + (i as u64) * 0x20;
        let fname_va = pe.read_u64(frva)?;
        let ftype_va = pe.read_u64(frva + 0x08)?;
        let offset = pe.read_i32(frva + 0x10)?;
        let meta_cnt = pe.read_i32(frva + 0x14)?;
        let meta_va = pe.read_u64(frva + 0x18)?;

        if offset < 0 || (offset as u32) >= class_size || !(0..=64).contains(&meta_cnt) {
            return None;
        }
        let fname = pe.read_ascii_at_va(fname_va, 160)?;
        if !looks_like_field_name(&fname) {
            return None;
        }

        // Resolve field type: live/static pointer if populated, else baseline lookup (marked Inferred), else "unknown"
        let mut baseline_meta: Vec<String> = Vec::new();
        let (type_name, type_confidence) = if ftype_va != 0
            && let Some(trva) = pe.va_to_rva(ftype_va)
            && let Some(tn_va) = pe.read_u64(trva + 8)
            && let Some(tn) = pe.read_ascii_at_va(tn_va, 256)
        {
            (tn, Confidence::Confirmed)
        } else if let Some((btype, _boff, bmeta)) =
            baseline_types.get(&(mod_lower.to_string(), class_name.to_string(), fname.clone()))
        {
            baseline_meta = bmeta.clone();
            (btype.clone(), Confidence::Inferred)
        } else {
            ("unknown".to_string(), Confidence::Unknown)
        };

        let mut metadata = parse_static_metadata_names(pe, meta_va, meta_cnt as usize);
        if metadata.is_empty() && !baseline_meta.is_empty() {
            metadata = baseline_meta;
        }
        let is_networked = metadata.iter().any(|m| m.starts_with("MNetwork"));
        let wrapper_kind = classify_wrapper(&type_name);

        if seen.insert((fname.clone(), offset as u32)) {
            out.push(SchemaFieldRecord {
                name: fname,
                type_name,
                offset: offset as u32,
                metadata,
                is_networked,
                wrapper_kind,
                type_confidence,
                confidence: Confidence::Confirmed,
                source: DataSource::Schema,
            });
        }
    }

    Some(out)
}

fn parse_static_bases(pe: &PeImage, base_va: u64, count: usize) -> Vec<SchemaBaseRecord> {
    if base_va == 0 || count == 0 {
        return Vec::new();
    }
    let Some(base_rva) = pe.va_to_rva(base_va) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for i in 0..count {
        let entry = base_rva + (i as u64) * 16;
        let Some(offset) = pe.read_u32(entry) else {
            break;
        };
        let Some(cls_va) = pe.read_u64(entry + 8) else {
            break;
        };
        if let Some(cls_rva) = pe.va_to_rva(cls_va)
            && let Some(name_va) = pe.read_u64(cls_rva + 8)
            && let Some(name) = pe.read_ascii_at_va(name_va, 160)
            && looks_like_schema_type_name(&name)
        {
            out.push(SchemaBaseRecord {
                name,
                module: None,
                offset,
            });
        }
    }
    out
}

fn parse_static_metadata_names(pe: &PeImage, meta_va: u64, count: usize) -> Vec<String> {
    if meta_va == 0 || count == 0 || count > 64 {
        return Vec::new();
    }
    let Some(mrva) = pe.va_to_rva(meta_va) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for i in 0..count {
        let Some(nva) = pe.read_u64(mrva + (i as u64) * 16) else {
            break;
        };
        if let Some(s) = pe.read_ascii_at_va(nva, 128) {
            out.push(s);
        }
    }
    out
}

fn parse_static_class_metadata(
    pe: &PeImage,
    meta_va: u64,
    count: usize,
) -> Vec<SchemaClassMetadataRecord> {
    if meta_va == 0 || count == 0 || count > 128 {
        return Vec::new();
    }
    let Some(mrva) = pe.va_to_rva(meta_va) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for i in 0..count {
        let entry = mrva + (i as u64) * 16;
        let Some(nva) = pe.read_u64(entry) else {
            break;
        };
        let Some(name) = pe.read_ascii_at_va(nva, 128) else {
            continue;
        };
        let val_va = pe.read_u64(entry + 8).unwrap_or(0);
        let mut var_name = None;
        let mut var_type = None;
        if val_va != 0
            && let Some(vrva) = pe.va_to_rva(val_va)
        {
            if name == "MNetworkChangeCallback"
                && let Some(p) = pe.read_u64(vrva)
            {
                var_name = pe.read_ascii_at_va(p, 128);
            } else if name == "MNetworkVarNames" {
                if let Some(p0) = pe.read_u64(vrva) {
                    var_name = pe.read_ascii_at_va(p0, 128);
                }
                if let Some(p1) = pe.read_u64(vrva + 8) {
                    var_type = pe.read_ascii_at_va(p1, 256);
                }
            }
        }
        out.push(SchemaClassMetadataRecord {
            name,
            var_name,
            var_type,
        });
    }
    out
}

fn try_parse_static_enum(pe: &PeImage, rva: u64, name: &str) -> Option<SchemaEnumRecord> {
    // Static SchemaEnumInfoData_t:
    // +0x18: size (u8: 1|2|4|8), +0x19: alignment, +0x1A: pad, +0x1C: enumerator_count (u16),
    // +0x20: enumerators_va (array of 32-byte SchemaEnumeratorInfoData_t { name_va, value: i64, meta_cnt, meta_va })
    let size = pe.read_u8(rva + 0x18)?;
    if !matches!(size, 1 | 2 | 4 | 8) {
        return None;
    }
    let align = pe.read_u8(rva + 0x19)?;
    if !matches!(align, 0 | 1 | 2 | 4 | 8) {
        return None;
    }
    let cnt = pe.read_u16(rva + 0x1C)? as usize;
    if !(2..=512).contains(&cnt) {
        return None;
    }
    let enums_va = pe.read_u64(rva + 0x20)?;
    let enums_rva = pe.va_to_rva(enums_va)?;
    if !pe.is_data_rva(enums_rva) {
        return None;
    }

    let mut members = Vec::with_capacity(cnt);
    let mut min_v = i64::MAX;
    let mut max_v = i64::MIN;
    for i in 0..cnt {
        let erva = enums_rva + (i as u64) * 0x20;
        let nva = pe.read_u64(erva)?;
        let mname = pe.read_ascii_at_va(nva, 160)?;
        if !looks_like_field_name(&mname) {
            return None;
        }
        let raw_val = pe.read_u64(erva + 0x08)?;
        let val = match size {
            1 => (raw_val as u8 as i8) as i64,
            2 => (raw_val as u16 as i16) as i64,
            4 => (raw_val as u32 as i32) as i64,
            _ => raw_val as i64,
        };
        let meta_cnt = pe.read_i32(erva + 0x10)?;
        let meta_va = pe.read_u64(erva + 0x18)?;
        if !(0..=32).contains(&meta_cnt) {
            return None;
        }
        let metadata = parse_static_metadata_names(pe, meta_va, meta_cnt as usize);
        min_v = min_v.min(val);
        max_v = max_v.max(val);
        members.push(SchemaEnumMemberRecord {
            name: mname,
            value: val,
            metadata,
        });
    }

    Some(SchemaEnumRecord {
        name: name.to_string(),
        module: pe.name.clone(),
        size,
        alignment: align,
        min_value: min_v,
        max_value: max_v,
        members,
        confidence: Confidence::Confirmed,
        source: DataSource::Schema,
    })
}

fn looks_like_schema_type_name(s: &str) -> bool {
    if !(2..=128).contains(&s.len()) {
        return false;
    }
    let first = s.as_bytes()[0];
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return false;
    }
    s.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b':' | b'<' | b'>' | b' ' | b','))
}

fn looks_like_field_name(s: &str) -> bool {
    if !(2..=128).contains(&s.len()) {
        return false;
    }
    let first = s.as_bytes()[0];
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return false;
    }
    s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn classify_wrapper(ty: &str) -> Option<String> {
    if ty.contains("CNetworkUtlVectorBase") || ty.contains("C_NetworkUtlVectorBase") {
        Some("network_utl_vector".to_string())
    } else if ty.contains("CUtlVector") {
        Some("utl_vector".to_string())
    } else if ty.contains("CHandle<") {
        Some("handle".to_string())
    } else if ty.contains("CStrongHandle") {
        Some("strong_handle".to_string())
    } else if ty.contains("CNetworkedQuantizedFloat") || ty.contains("CNetworkVar") {
        Some("network_wrapper".to_string())
    } else if ty.contains('<') {
        Some("template".to_string())
    } else {
        None
    }
}

fn sanitize_scope_filename(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect::<String>()
        .trim_matches('_')
        .to_string()
}

pub fn render_scope_hpp(build_version: &str, scope: &SchemaScopeRecord) -> String {
    let mut out = String::new();
    let ns = sanitize_scope_filename(&scope.module);
    let _ = writeln!(
        out,
        "// Generated by cs2-sdk SchemaCollector (build {}, scope: {})",
        build_version, scope.module
    );
    let _ = writeln!(
        out,
        "// {} classes, {} fields, {} enums",
        scope.class_count, scope.field_count, scope.enum_count
    );
    let _ = writeln!(out, "#pragma once\n");
    let _ = writeln!(out, "#include <cstddef>");
    let _ = writeln!(out, "#include <cstdint>\n");
    let _ = writeln!(out, "namespace cs2_research::schemas::{ns} {{\n");

    for e in &scope.enums {
        let ident = sanitize_cpp_ident_simple(&e.name);
        if !is_valid_cpp_ident(&ident) {
            continue;
        }
        let under = match e.size {
            1 => "std::int8_t",
            2 => "std::int16_t",
            4 => "std::int32_t",
            _ => "std::int64_t",
        };
        let _ = writeln!(out, "enum class {ident} : {under} {{");
        for m in &e.members {
            let mname = sanitize_cpp_ident_simple(&m.name);
            if is_valid_cpp_ident(&mname) {
                let _ = writeln!(out, "    {mname} = {},", m.value);
            }
        }
        let _ = writeln!(out, "}};\n");
    }

    for c in &scope.classes {
        let ident = sanitize_cpp_ident_simple(&c.name);
        if !is_valid_cpp_ident(&ident) {
            continue;
        }
        let bases = if c.base_classes.is_empty() {
            "none".to_string()
        } else {
            c.base_classes
                .iter()
                .map(|b| format!("{}@0x{:X}", b.name, b.offset))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let _ = writeln!(
            out,
            "// {} | size=0x{:X} | align={} | bases: {}",
            c.name, c.size, c.alignment, bases
        );
        let _ = writeln!(out, "namespace {ident} {{");
        let _ = writeln!(out, "    inline constexpr std::uint32_t kSize = 0x{:X};", c.size);
        let _ = writeln!(out, "    inline constexpr std::uint8_t kAlignment = {};", c.alignment);
        let mut used = BTreeSet::new();
        for f in &c.fields {
            let mut fname = sanitize_cpp_ident_simple(&f.name);
            if !is_valid_cpp_ident(&fname) {
                continue;
            }
            if !used.insert(fname.clone()) {
                fname = format!("{fname}_0x{:X}", f.offset);
                used.insert(fname.clone());
            }
            let meta = if f.metadata.is_empty() {
                String::new()
            } else {
                format!(" | meta=[{}]", f.metadata.join(", "))
            };
            let _ = writeln!(
                out,
                "    inline constexpr std::ptrdiff_t {fname} = 0x{:X}; // {} [type={} / offset={}] {}",
                f.offset,
                f.type_name,
                f.type_confidence.as_str(),
                f.confidence.as_str(),
                meta
            );
        }
        let _ = writeln!(out, "}} // namespace {ident}\n");
    }

    let _ = writeln!(out, "}} // namespace cs2_research::schemas::{ns}");
    out
}

fn sanitize_cpp_ident_simple(raw: &str) -> String {
    let s: String = raw
        .replace("::", "_")
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' })
        .collect();
    if s.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        format!("_{s}")
    } else {
        s
    }
}

impl SchemasDump {
    /// Convert collected schemas (live or static) into the canonical [`SchemaMap`]
    /// consumed by [`crate::sdk::build_model`] to emit unified `classes/modules/*.h`.
    pub fn to_schema_map(&self) -> SchemaMap {
        let mut out: SchemaMap = BTreeMap::new();
        for (mod_name, scope) in &self.scopes {
            let classes: Vec<crate::analysis::Class> = scope
                .classes
                .iter()
                .map(|c| {
                    let primary_base = c.base_classes.first();
                    crate::analysis::Class {
                        name: c.name.clone(),
                        module_name: c.module.clone(),
                        parent_name: primary_base.map(|b| b.name.clone()),
                        parent_module: primary_base.and_then(|b| b.module.clone()),
                        base_classes: c
                            .base_classes
                            .iter()
                            .map(|b| crate::analysis::BaseClassInfo {
                                name: b.name.clone(),
                                module: b.module.clone(),
                                offset: b.offset,
                            })
                            .collect(),
                        size: c.size,
                        alignment: c.alignment,
                        metadata: c
                            .metadata
                            .iter()
                            .map(|m| {
                                if let (Some(vn), Some(vt)) = (&m.var_name, &m.var_type) {
                                    ClassMetadata::NetworkVarNames {
                                        name: vn.clone(),
                                        type_name: vt.clone(),
                                    }
                                } else {
                                    ClassMetadata::Unknown {
                                        name: m.name.clone(),
                                    }
                                }
                            })
                            .collect(),
                        fields: c
                            .fields
                            .iter()
                            .map(|f| crate::analysis::ClassField {
                                name: f.name.clone(),
                                type_name: f.type_name.clone(),
                                offset: f.offset as i32,
                                metadata: f.metadata.clone(),
                            })
                            .collect(),
                    }
                })
                .collect();

            let enums: Vec<crate::analysis::Enum> = scope
                .enums
                .iter()
                .map(|e| crate::analysis::Enum {
                    name: e.name.clone(),
                    alignment: e.alignment,
                    size: e.size,
                    enumerator_count: e.members.len() as u16,
                    min_value: e.min_value,
                    max_value: e.max_value,
                    members: e
                        .members
                        .iter()
                        .map(|m| crate::analysis::EnumMember {
                            name: m.name.clone(),
                            value: m.value,
                            metadata: m.metadata.clone(),
                        })
                        .collect(),
                })
                .collect();

            out.insert(mod_name.clone(), (classes, enums));
        }
        out
    }
}
