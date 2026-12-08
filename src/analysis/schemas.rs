use std::collections::{BTreeMap, HashSet};
use std::ffi::CStr;

use anyhow::{Result, bail};

use log::{debug, warn};

use memflow::prelude::v1::*;

use pelite::pattern;
use pelite::pe64::{Pe, PeView};

use serde::{Deserialize, Serialize};

use crate::source2::*;

pub type SchemaMap = BTreeMap<String, (Vec<Class>, Vec<Enum>)>;

/// Maximum length read for schema identifiers (class/field/enum/module names).
const MAX_IDENT_LEN: usize = 256;
/// Maximum length read for schema type strings (deeply nested templates can exceed 128 bytes).
const MAX_TYPE_LEN: usize = 512;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub enum ClassMetadata {
    Unknown { name: String },
    NetworkChangeCallback { name: String },
    NetworkVarNames { name: String, type_name: String },
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct BaseClassInfo {
    pub name: String,
    #[serde(default)]
    pub module: Option<String>,
    #[serde(default)]
    pub offset: u32,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Class {
    pub name: String,
    pub module_name: String,
    pub parent_name: Option<String>,
    /// Owning module of the primary base class, if resolved from memory.
    #[serde(default)]
    pub parent_module: Option<String>,
    /// All declared base classes (including multiple inheritance entries).
    #[serde(default)]
    pub base_classes: Vec<BaseClassInfo>,
    /// Total class size in bytes (from the schema binding).
    #[serde(default)]
    pub size: u32,
    /// Declared alignment in bytes.
    #[serde(default)]
    pub alignment: u8,
    pub metadata: Vec<ClassMetadata>,
    pub fields: Vec<ClassField>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ClassField {
    pub name: String,
    pub type_name: String,
    pub offset: i32,
    /// Schema annotation names on this field (e.g. `MNetworkEnable`,
    /// `MPropertyFriendlyName`). Empty when the field carries no metadata.
    #[serde(default)]
    pub metadata: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Enum {
    pub name: String,
    pub alignment: u8,
    /// Byte size of the enum's underlying integer type (1, 2, 4, or 8).
    #[serde(default)]
    pub size: u8,
    /// Number of enumerators declared in the schema binding.
    #[serde(default)]
    pub enumerator_count: u16,
    #[serde(default)]
    pub min_value: i64,
    #[serde(default)]
    pub max_value: i64,
    pub members: Vec<EnumMember>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct EnumMember {
    pub name: String,
    pub value: i64,
    /// Schema annotation names on this enumerator (e.g.
    /// `MPropertySuppressEnumerator`, `MEnumeratorIsNotAFlag`).
    #[serde(default)]
    pub metadata: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct TypeScope {
    pub module_name: String,
    pub classes: Vec<Class>,
    pub enums: Vec<Enum>,
}

/// Diagnostic snapshot of `SchemaSystem::type_scopes` and `global_scope`.
#[derive(Clone, Debug, Serialize)]
pub struct SchemaDiagnostics {
    pub registration_count: i32,
    pub type_scopes: Vec<TypeScopeDiag>,
    pub global_scopes: Vec<GlobalScopeDiag>,
    pub cross_module_or_multi_bases: Vec<BaseDiag>,
}

#[derive(Clone, Debug, Serialize)]
pub struct TypeScopeDiag {
    pub index: usize,
    pub addr: String,
    pub name: String,
    pub global_scope_addr: String,
    pub class_count: usize,
    pub enum_count: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct GlobalScopeDiag {
    pub addr: String,
    pub name: String,
    pub class_count: usize,
    pub enum_count: usize,
    pub sample_classes: Vec<String>,
    pub sample_enums: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct BaseDiag {
    pub module: String,
    pub class: String,
    pub base_count: usize,
    pub bases: Vec<BaseClassInfo>,
    pub primary_in_same_module: bool,
}

pub fn schemas<P: Process + MemoryView>(process: &mut P) -> Result<SchemaMap> {
    let schema_system = read_schema_system(process)?;
    let type_scopes = read_type_scopes(process, &schema_system)?;

    let mut map: SchemaMap = BTreeMap::new();
    for type_scope in type_scopes {
        let entry = map
            .entry(type_scope.module_name)
            .or_insert_with(|| (Vec::new(), Vec::new()));
        entry.0.extend(type_scope.classes);
        entry.1.extend(type_scope.enums);
    }
    Ok(map)
}

/// Diagnostic stage: inspect every `SchemaSystemTypeScope`, its `global_scope`
/// (`!GlobalTypes`), and classes whose base classes are missing in the same module
/// or use multiple inheritance.
pub fn diagnose_schemas<P: Process + MemoryView>(process: &mut P) -> Result<SchemaDiagnostics> {
    let schema_system = read_schema_system(process)?;
    let type_scopes = &schema_system.type_scopes;

    let mut scope_diags = Vec::new();
    let mut global_diags = Vec::new();
    let mut seen_globals: HashSet<umem> = HashSet::new();
    let mut all_scopes: Vec<TypeScope> = Vec::new();

    for i in 0..type_scopes.count {
        let Ok(type_scope_ptr) = type_scopes.element(process, i as _) else {
            continue;
        };
        let Ok(type_scope) = process.read_ptr(type_scope_ptr).data_part() else {
            continue;
        };

        let name = read_scope_name(&type_scope);
        let parsed = read_single_type_scope(process, &type_scope, &name);
        scope_diags.push(TypeScopeDiag {
            index: i as usize,
            addr: format!("0x{:X}", type_scope_ptr.address().to_umem()),
            name: parsed.module_name.clone(),
            global_scope_addr: format!("0x{:X}", type_scope.global_scope.address().to_umem()),
            class_count: parsed.classes.len(),
            enum_count: parsed.enums.len(),
        });

        let gs_ptr = type_scope.global_scope;
        if !gs_ptr.is_null()
            && seen_globals.insert(gs_ptr.address().to_umem())
            && let Ok(gs) = process.read_ptr(gs_ptr).data_part()
        {
            let gs_name = read_scope_name(&gs);
            let gs_label = if gs_name.is_empty() {
                "!GlobalTypes".to_string()
            } else {
                gs_name
            };
            let gs_parsed = read_single_type_scope(process, &gs, &gs_label);
            let sample_classes: Vec<String> = gs_parsed
                .classes
                .iter()
                .take(30)
                .map(|c| c.name.clone())
                .collect();
            let sample_enums: Vec<String> = gs_parsed
                .enums
                .iter()
                .take(30)
                .map(|e| e.name.clone())
                .collect();
            global_diags.push(GlobalScopeDiag {
                addr: format!("0x{:X}", gs_ptr.address().to_umem()),
                name: gs_parsed.module_name.clone(),
                class_count: gs_parsed.classes.len(),
                enum_count: gs_parsed.enums.len(),
                sample_classes,
                sample_enums,
            });
            all_scopes.push(gs_parsed);
        }

        all_scopes.push(parsed);
    }

    let mut cross_or_multi = Vec::new();
    for scope in &all_scopes {
        let local_names: HashSet<&str> = scope.classes.iter().map(|c| c.name.as_str()).collect();
        for c in &scope.classes {
            let primary_in_same = c
                .parent_name
                .as_deref()
                .map(|p| local_names.contains(p))
                .unwrap_or(true);
            if c.base_classes.len() > 1 || !primary_in_same {
                cross_or_multi.push(BaseDiag {
                    module: scope.module_name.clone(),
                    class: c.name.clone(),
                    base_count: c.base_classes.len(),
                    bases: c.base_classes.clone(),
                    primary_in_same_module: primary_in_same,
                });
            }
        }
    }

    Ok(SchemaDiagnostics {
        registration_count: schema_system.registration_count,
        type_scopes: scope_diags,
        global_scopes: global_diags,
        cross_module_or_multi_bases: cross_or_multi,
    })
}

fn read_scope_name(type_scope: &SchemaSystemTypeScope) -> String {
    unsafe { CStr::from_ptr(type_scope.name.as_ptr()) }
        .to_string_lossy()
        .to_string()
}

fn read_single_type_scope(
    mem: &mut impl MemoryView,
    type_scope: &SchemaSystemTypeScope,
    module_name: &str,
) -> TypeScope {
    let classes: Vec<_> = type_scope
        .class_bindings
        .elements(mem)
        .iter()
        .filter_map(|ptr| match read_class_binding(mem, *ptr) {
            Ok(c) => Some(c),
            Err(e) => {
                warn!("failed to read class binding in {}: {}", module_name, e);
                None
            }
        })
        .collect();

    let enums: Vec<_> = type_scope
        .enum_bindings
        .elements(mem)
        .iter()
        .filter_map(|ptr| match read_enum_binding(mem, *ptr) {
            Ok(e) => Some(e),
            Err(e) => {
                warn!("failed to read enum binding in {}: {}", module_name, e);
                None
            }
        })
        .collect();

    TypeScope {
        module_name: module_name.to_string(),
        classes,
        enums,
    }
}

fn normalize_module_str(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Sanity check: a module name must be printable ASCII without control chars.
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_graphic() && !matches!(b, b'<' | b'>' | b'"'))
    {
        return None;
    }
    if trimmed.eq_ignore_ascii_case("!GlobalTypes") || trimmed.ends_with(".dll") {
        Some(trimmed.to_string())
    } else {
        Some(format!("{}.dll", trimmed))
    }
}

fn read_class_binding(
    mem: &mut impl MemoryView,
    binding_ptr: Pointer64<SchemaClassBinding>,
) -> Result<Class> {
    let binding = mem.read_ptr(binding_ptr).data_part()?;

    let module_name = mem
        .read_utf8_lossy(binding.module_name.address(), MAX_IDENT_LEN)
        .data_part()
        .map(|m| normalize_module_str(&m).unwrap_or_else(|| format!("{}.dll", m)))?;

    let name = mem
        .read_utf8_lossy(binding.name.address(), MAX_IDENT_LEN)
        .data_part()?;

    if name.is_empty() {
        bail!("invalid class name");
    }

    let base_classes = read_class_base_classes(mem, &binding, &name);
    let parent_name = base_classes.first().map(|b| b.name.clone());
    let parent_module = base_classes.first().and_then(|b| b.module.clone());

    let fields = read_class_binding_fields(mem, &binding, &name);
    let metadata = read_class_binding_metadata(mem, &binding);

    Ok(Class {
        name,
        module_name,
        parent_name,
        parent_module,
        base_classes,
        size: binding.size.max(0) as u32,
        alignment: binding.alignment,
        metadata,
        fields,
    })
}

fn read_class_base_classes(
    mem: &mut impl MemoryView,
    binding: &SchemaClassBinding,
    class_name: &str,
) -> Vec<BaseClassInfo> {
    let Some(base_ptr) = binding.base_classes.non_null() else {
        return Vec::new();
    };

    // `has_base_class` carries the base class count (typically 0 or 1, >1 for multiple inheritance).
    // Cap defensively so corrupt memory cannot trigger unbounded reads.
    let count = if binding.has_base_class > 0 {
        (binding.has_base_class as usize).min(16)
    } else {
        1
    };

    let base_addr = base_ptr.address().to_umem();
    let stride = core::mem::size_of::<SchemaBaseClassInfoData>() as umem;
    let mut out = Vec::with_capacity(count);

    for i in 0..count {
        let addr = Address::from(base_addr + i as umem * stride);
        let Ok(base_entry) = mem.read::<SchemaBaseClassInfoData>(addr).data_part() else {
            warn!("failed to read base_classes[{}] for {}", i, class_name);
            break;
        };
        if base_entry.class.is_null() {
            continue;
        }
        let Ok(parent_class) = mem.read_ptr(base_entry.class).data_part() else {
            warn!("failed to read base class target[{}] for {}", i, class_name);
            continue;
        };
        let Ok(parent_name) = mem
            .read_utf8_lossy(parent_class.name.address(), MAX_IDENT_LEN)
            .data_part()
        else {
            continue;
        };
        if parent_name.is_empty() {
            continue;
        }

        let parent_module = (!parent_class.module_name.is_null())
            .then(|| {
                mem.read_utf8_lossy(parent_class.module_name.address(), MAX_IDENT_LEN)
                    .data_part()
                    .ok()
                    .and_then(|s| normalize_module_str(&s))
            })
            .flatten();

        out.push(BaseClassInfo {
            name: parent_name,
            module: parent_module,
            offset: base_entry.offset,
        });
    }

    out
}

/// Read the annotation names (e.g. `MNetworkEnable`) from a
/// `SchemaMetadataEntryData` array. Best-effort: unreadable entries are
/// skipped rather than aborting the whole class/field.
fn read_metadata_names(
    mem: &mut impl MemoryView,
    ptr: Pointer64<SchemaMetadataEntryData>,
    count: i32,
) -> Vec<String> {
    if ptr.is_null() || count <= 0 {
        return Vec::new();
    }

    let base = ptr.address().to_umem();
    let stride = core::mem::size_of::<SchemaMetadataEntryData>() as umem;

    (0..count)
        .filter_map(|i| {
            let addr = Address::from(base + i as umem * stride);
            let entry = mem.read::<SchemaMetadataEntryData>(addr).data_part().ok()?;
            let name = mem
                .read_utf8_lossy(entry.name.address(), MAX_IDENT_LEN)
                .data_part()
                .ok()?;
            (!name.is_empty()).then_some(name)
        })
        .collect()
}

fn read_class_binding_fields(
    mem: &mut impl MemoryView,
    binding: &SchemaClassBinding,
    class_name: &str,
) -> Vec<ClassField> {
    if binding.fields.is_null() || binding.field_count <= 0 {
        return Vec::new();
    }

    let mut acc = Vec::with_capacity(binding.field_count as usize);
    for i in 0..binding.field_count {
        let field = match mem.read_ptr(binding.fields.at(i as _)).data_part() {
            Ok(f) => f,
            Err(e) => {
                warn!("skipping unreadable field #{} in {}: {}", i, class_name, e);
                continue;
            }
        };

        if field.r#type.is_null() {
            continue;
        }

        let name = match mem
            .read_utf8_lossy(field.name.address(), MAX_IDENT_LEN)
            .data_part()
        {
            Ok(n) if !n.is_empty() => n,
            Ok(_) => continue,
            Err(e) => {
                warn!(
                    "skipping field #{} with unreadable name in {}: {}",
                    i, class_name, e
                );
                continue;
            }
        };

        let r#type = match mem.read_ptr(field.r#type).data_part() {
            Ok(t) => t,
            Err(e) => {
                warn!(
                    "skipping field {}::{} with unreadable SchemaType: {}",
                    class_name, name, e
                );
                continue;
            }
        };

        // Keep whitespace intact (e.g. `unsigned int`, `const char*`) and read up to
        // MAX_TYPE_LEN (512 bytes) so deeply nested templates are never truncated.
        let type_name = match mem
            .read_utf8_lossy(r#type.name.address(), MAX_TYPE_LEN)
            .data_part()
        {
            Ok(t) => t.trim().to_string(),
            Err(e) => {
                warn!(
                    "skipping field {}::{} with unreadable type name: {}",
                    class_name, name, e
                );
                continue;
            }
        };

        let metadata = read_metadata_names(mem, field.metadata, field.metadata_count);

        acc.push(ClassField {
            name,
            type_name,
            offset: field.offset,
            metadata,
        });
    }

    acc
}

fn read_class_binding_metadata(
    mem: &mut impl MemoryView,
    binding: &SchemaClassBinding,
) -> Vec<ClassMetadata> {
    if binding.static_metadata.is_null() || binding.static_metadata_count <= 0 {
        return Vec::new();
    }

    let mut acc = Vec::new();
    for i in 0..binding.static_metadata_count {
        let Ok(metadata) = mem.read_ptr(binding.static_metadata.at(i as _)).data_part() else {
            continue;
        };

        let Ok(name) = mem
            .read_utf8_lossy(metadata.name.address(), MAX_IDENT_LEN)
            .data_part()
        else {
            continue;
        };

        if name.is_empty() {
            continue;
        }

        if metadata.network_value.is_null() {
            acc.push(ClassMetadata::Unknown { name });
            continue;
        }

        let Ok(network_value) = mem.read_ptr(metadata.network_value).data_part() else {
            acc.push(ClassMetadata::Unknown { name });
            continue;
        };

        let entry = match name.as_str() {
            "MNetworkChangeCallback" => unsafe {
                match mem
                    .read_utf8_lossy(network_value.value.name_ptr.address(), MAX_IDENT_LEN)
                    .data_part()
                {
                    Ok(cb) => ClassMetadata::NetworkChangeCallback { name: cb },
                    Err(_) => ClassMetadata::Unknown { name },
                }
            },
            "MNetworkVarNames" => unsafe {
                let var_value = network_value.value.var_value;
                let var_name = mem
                    .read_utf8_lossy(var_value.name.address(), MAX_IDENT_LEN)
                    .data_part()
                    .ok();
                let var_type = mem
                    .read_utf8_lossy(var_value.type_name.address(), MAX_TYPE_LEN)
                    .data_part()
                    .ok();
                match (var_name, var_type) {
                    (Some(n), Some(t)) => ClassMetadata::NetworkVarNames {
                        name: n,
                        type_name: t.trim().to_string(),
                    },
                    _ => ClassMetadata::Unknown { name },
                }
            },
            _ => ClassMetadata::Unknown { name },
        };

        acc.push(entry);
    }

    acc
}

fn read_enum_binding(
    mem: &mut impl MemoryView,
    binding_ptr: Pointer64<SchemaEnumBinding>,
) -> Result<Enum> {
    let binding = mem.read_ptr(binding_ptr).data_part()?;

    let name = mem
        .read_utf8_lossy(binding.name.address(), MAX_IDENT_LEN)
        .data_part()?;

    if name.is_empty() {
        bail!("invalid enum name");
    }

    let byte_size = if binding.size > 0 {
        binding.size
    } else {
        binding.alignment
    };

    if !matches!(byte_size, 1 | 2 | 4 | 8) {
        warn!(
            "enum '{}' has non-standard size/alignment ({}/{}); keeping enum with fallback width",
            name, binding.size, binding.alignment
        );
    }

    let members = read_enum_binding_members(mem, &binding, &name, byte_size);

    Ok(Enum {
        name,
        alignment: binding.alignment,
        size: byte_size,
        enumerator_count: binding.enumerator_count,
        min_value: binding.min_enumerator_value,
        max_value: binding.max_enumerator_value,
        members,
    })
}

fn read_enum_binding_members(
    mem: &mut impl MemoryView,
    binding: &SchemaEnumBinding,
    enum_name: &str,
    byte_size: u8,
) -> Vec<EnumMember> {
    if binding.enumerators.is_null() || binding.enumerator_count == 0 {
        return Vec::new();
    }

    let is_unsigned_range = binding.min_enumerator_value >= 0
        && match byte_size {
            1 => binding.max_enumerator_value > i8::MAX as i64,
            2 => binding.max_enumerator_value > i16::MAX as i64,
            4 => binding.max_enumerator_value > i32::MAX as i64,
            _ => false,
        };

    let mut acc = Vec::with_capacity(binding.enumerator_count as usize);
    for i in 0..binding.enumerator_count {
        let r#enum = match mem.read_ptr(binding.enumerators.at(i as _)).data_part() {
            Ok(e) => e,
            Err(e) => {
                warn!(
                    "skipping unreadable enumerator #{} in {}: {}",
                    i, enum_name, e
                );
                continue;
            }
        };

        let name = match mem
            .read_utf8_lossy(r#enum.name.address(), MAX_IDENT_LEN)
            .data_part()
        {
            Ok(n) if !n.is_empty() => n,
            Ok(_) => continue,
            Err(e) => {
                warn!(
                    "skipping enumerator #{} with unreadable name in {}: {}",
                    i, enum_name, e
                );
                continue;
            }
        };

        let metadata = read_metadata_names(mem, r#enum.metadata, r#enum.metadata_count);

        // Read enumerator value using the declared byte width (sign-extending for signed enums,
        // zero-extending only when min/max metadata confirms an unsigned high-bit range).
        let value = unsafe {
            match (byte_size, is_unsigned_range) {
                (1, false) => (r#enum.value.uchar as i8) as i64,
                (1, true) => r#enum.value.uchar as i64,
                (2, false) => (r#enum.value.ushort as i16) as i64,
                (2, true) => r#enum.value.ushort as i64,
                (4, false) => (r#enum.value.uint as i32) as i64,
                (4, true) => r#enum.value.uint as i64,
                _ => r#enum.value.ulong as i64,
            }
        };

        acc.push(EnumMember {
            name,
            value,
            metadata,
        });
    }

    acc
}

fn read_schema_system<P: Process + MemoryView>(process: &mut P) -> Result<SchemaSystem> {
    let module = process.module_by_name("schemasystem.dll")?;

    let buf = process
        .read_raw(module.base, module.size as _)
        .data_part()?;

    let view = PeView::from_bytes(&buf)?;

    let mut save = [0; 2];

    if !view
        .scanner()
        .finds_code(pattern!("4c8d35${'} 0f2845"), &mut save)
    {
        bail!("outdated schema system pattern");
    }

    let schema_system: SchemaSystem = process.read(module.base + save[1]).data_part()?;

    if schema_system.registration_count == 0 {
        bail!("no schema registrations");
    }

    Ok(schema_system)
}

fn read_type_scopes(
    mem: &mut impl MemoryView,
    schema_system: &SchemaSystem,
) -> Result<Vec<TypeScope>> {
    let type_scopes = &schema_system.type_scopes;
    let mut visited_scopes: HashSet<umem> = HashSet::new();
    let mut global_scope_ptrs: Vec<Pointer64<SchemaSystemTypeScope>> = Vec::new();
    let mut acc = Vec::new();

    for i in 0..type_scopes.count {
        let type_scope_ptr = match type_scopes.element(mem, i as _) {
            Ok(ptr) => ptr,
            Err(e) => {
                warn!("failed to read type_scopes[{}]: {}", i, e);
                continue;
            }
        };
        if !visited_scopes.insert(type_scope_ptr.address().to_umem()) {
            continue;
        }
        let type_scope = match mem.read_ptr(type_scope_ptr).data_part() {
            Ok(ts) => ts,
            Err(e) => {
                warn!("failed to read SchemaSystemTypeScope at index {}: {}", i, e);
                continue;
            }
        };

        if !type_scope.global_scope.is_null() {
            global_scope_ptrs.push(type_scope.global_scope);
        }

        let module_name = read_scope_name(&type_scope);
        let parsed = read_single_type_scope(mem, &type_scope, &module_name);

        if parsed.classes.is_empty() && parsed.enums.is_empty() {
            continue;
        }

        debug!(
            "module \"{}\" contains {} class(es) and {} enum(s)",
            parsed.module_name,
            parsed.classes.len(),
            parsed.enums.len(),
        );

        acc.push(parsed);
    }

    // Also read any unvisited `global_scope` (`!GlobalTypes`) referenced by type scopes.
    for gs_ptr in global_scope_ptrs {
        if !visited_scopes.insert(gs_ptr.address().to_umem()) {
            continue;
        }
        let gs = match mem.read_ptr(gs_ptr).data_part() {
            Ok(ts) => ts,
            Err(e) => {
                warn!(
                    "failed to read global_scope at 0x{:X}: {}",
                    gs_ptr.address().to_umem(),
                    e
                );
                continue;
            }
        };
        let raw_name = read_scope_name(&gs);
        let scope_name = if raw_name.is_empty() {
            "!GlobalTypes".to_string()
        } else {
            raw_name
        };
        let parsed = read_single_type_scope(mem, &gs, &scope_name);
        if parsed.classes.is_empty() && parsed.enums.is_empty() {
            continue;
        }
        debug!(
            "global scope \"{}\" contains {} class(es) and {} enum(s)",
            parsed.module_name,
            parsed.classes.len(),
            parsed.enums.len(),
        );
        acc.push(parsed);
    }

    Ok(acc)
}
