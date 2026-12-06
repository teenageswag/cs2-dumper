//! Core in-memory data model for the direct C++ SDK generator.
//!
//! Built once from [`crate::analysis::SchemaMap`], [`crate::patterns::PatternReport`],
//! and [`crate::analysis::VTableMap`], and consumed directly by all SDK emitters
//! without intermediate JSON serialization.

use std::collections::BTreeMap;

use serde::Serialize;

use super::type_parser::TypeExpr;
use crate::patterns::PatternHit;

/// Emission mode options for the C++ SDK generator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EmitOptions {
    /// When `true` (`--header-only`), emit inline definitions inside `.h` files only.
    /// When `false` (default), emit `.h` + `.cpp` translation units.
    pub header_only: bool,
    /// When `true` (`--per-class-headers`), emit one header per schema class instead
    /// of compact per-module headers under `classes/modules/`.
    pub per_class_headers: bool,
    /// When `true` (default), copy bundled `vendor/logger/` files into `<out>/vendor/logger/`.
    /// When `false` (`--no-vendor-logger`), omit `vendor/logger/` (use your own `<logger/logger.h>` or disable logging).
    pub include_logger: bool,
    /// When `true` (default), emit active SDK logging calls via `core/log.h`.
    /// When `false` (`--no-logging`), strip all internal SDK logging calls to no-ops.
    pub enable_logging: bool,
}

impl Default for EmitOptions {
    fn default() -> Self {
        Self {
            header_only: false,
            per_class_headers: false,
            include_logger: true,
            enable_logging: true,
        }
    }
}

/// Root in-memory representation of the generated C++ SDK.
#[derive(Clone, Debug, Default)]
pub struct SdkModel {
    pub build_number: Option<u32>,
    /// Modules keyed by deterministic C++ namespace name (`"client"`, `"server"`, ...).
    pub modules: BTreeMap<String, Module>,
    /// Interface vtable wrappers collected from registered & RTTI-discovered interfaces.
    pub interfaces: Vec<SdkInterface>,
    /// Resolved pattern hits used to emit `patterns/patterns.h` and wire subsystems.
    pub patterns: Vec<PatternHit>,
    /// Diagnostics and skipped items recorded while constructing the model.
    pub report: BuildReport,
}

#[derive(Clone, Debug)]
pub struct Module {
    /// Original Source 2 type-scope / DLL name (e.g. `"client.dll"`, `"!GlobalTypes"`).
    pub raw_name: String,
    /// C++ namespace inside `sdk::` and output subdirectory name (e.g. `"client"`).
    pub ns_name: String,
    /// Classes ordered topologically (bases before derived, tie-broken alphabetically).
    pub classes: Vec<Class>,
    /// Enums ordered alphabetically by `cpp_name`.
    pub enums: Vec<Enum>,
}

#[derive(Clone, Debug)]
pub struct Class {
    /// Original Source 2 class name (passed verbatim to `SCHEMA_IN`).
    pub raw_name: String,
    /// Sanitized C++ identifier and `<cpp_name>.hpp` filename (`::` replaced with `_`).
    pub cpp_name: String,
    /// Original Source 2 module name (e.g. `"client.dll"`, passed verbatim to `SCHEMA_IN`).
    pub module_raw: String,
    /// Owning C++ namespace name (e.g. `"client"`).
    pub module_ns: String,
    /// Total class byte size (`k_size`).
    pub size: u32,
    pub alignment: u8,
    /// Resolved base class reference (same module, explicit parent module, or global scope).
    pub base: Option<BaseClassRef>,
    /// Own fields sorted deterministically by `(offset, raw_name)`.
    pub fields: Vec<Field>,
    /// Explicit methods attached from `methods.toml` or annotated patterns, sorted by `name`.
    pub methods: Vec<Method>,
    /// Class-level schema annotations (informational comments).
    pub metadata: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BaseClassRef {
    pub module_raw: String,
    pub module_ns: String,
    pub raw_name: String,
    pub cpp_name: String,
}

#[derive(Clone, Debug)]
pub struct Field {
    /// Original Source 2 field name (passed verbatim to `SCHEMA_IN`).
    pub raw_name: String,
    /// Final resolved C++ accessor identifier (after overrides, lockfile, and collision fallback).
    pub accessor_name: String,
    /// Parsed field type AST.
    pub ty: TypeExpr,
    /// Raw schema type string preserved for comments/diagnostics.
    pub raw_type: String,
    /// Field byte offset within the class.
    pub offset: u32,
    pub metadata: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Enum {
    pub raw_name: String,
    pub cpp_name: String,
    pub module_ns: String,
    pub underlying: EnumUnderlying,
    /// Enumerators sorted deterministically by `(value, name)`.
    pub members: Vec<EnumMember>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnumUnderlying {
    Int8,
    UInt8,
    Int16,
    UInt16,
    Int32,
    UInt32,
    Int64,
    UInt64,
}

impl EnumUnderlying {
    pub fn cpp_name(self) -> &'static str {
        match self {
            Self::Int8 => "std::int8_t",
            Self::UInt8 => "std::uint8_t",
            Self::Int16 => "std::int16_t",
            Self::UInt16 => "std::uint16_t",
            Self::Int32 => "std::int32_t",
            Self::UInt32 => "std::uint32_t",
            Self::Int64 => "std::int64_t",
            Self::UInt64 => "std::uint64_t",
        }
    }
}

#[derive(Clone, Debug)]
pub struct EnumMember {
    pub name: String,
    pub value: i64,
    pub metadata: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Method {
    pub name: String,
    pub ret: String,
    pub args: Vec<MethodArg>,
    pub kind: MethodKind,
    pub is_static: bool,
    pub is_const: bool,
    /// Source signature / configuration name for comments and diagnostics.
    pub source: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MethodArg {
    pub ty: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MethodKind {
    Pattern {
        module: String,
        pattern: String,
        /// `Some((rel_off, extra_off))` when calling through a `Rel32` match;
        /// `None` for direct prologue patterns (including synthesized patterns).
        rel32: Option<(usize, i64)>,
        extra_off: i64,
    },
    Virtual {
        index: usize,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InterfaceResolution {
    /// Registered in a module's exported `CreateInterface` factory.
    CreateInterface {
        module: String,
        interface_name: String,
    },
    /// Resolved at runtime via an IDA-style pattern (`sdk::find_rel32` or `sdk::find`).
    Pattern {
        module: String,
        pattern: String,
        rel32: Option<(usize, i64)>,
        deref: bool,
    },
    /// No automatic runtime resolver available (pointer remains `nullptr`).
    None,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InterfaceHelper {
    pub name: String,
    pub ret: String,
    pub args: Vec<MethodArg>,
    pub is_const: bool,
    pub body: String,
}

#[derive(Clone, Debug)]
pub struct SdkInterface {
    pub module_raw: String,
    pub module_ns: String,
    pub iface_names: Vec<String>,
    pub cpp_name: String,
    /// Deterministic `snake_case` field name on `sdk::Interfaces`.
    pub field_name: String,
    /// How `sdk::Interfaces::setup()` obtains this interface pointer automatically.
    pub resolution: InterfaceResolution,
    /// Whether this interface is required for `sdk::Interfaces::setup()` to report `true`.
    pub required: bool,
    pub methods: Vec<InterfaceMethod>,
    /// Non-virtual inline helper methods emitted inside the struct (zero vtable impact).
    pub helpers: Vec<InterfaceHelper>,
}

#[derive(Clone, Debug)]
pub struct InterfaceMethod {
    pub index: usize,
    pub name: String,
    pub ret: String,
    pub args: Vec<MethodArg>,
    pub curated: bool,
}

/// Diagnostics collected during [`super::builder::build_model`].
#[derive(Clone, Debug, Default, Serialize)]
pub struct BuildReport {
    pub skipped_methods: Vec<SkippedMethod>,
    pub unresolved_bases: Vec<UnresolvedBase>,
    pub shadowed_fields_diff_offset: Vec<ShadowedField>,
    pub out_of_bounds_fields: Vec<OutOfBoundsField>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SkippedMethod {
    pub class: String,
    pub method: String,
    pub signature: String,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UnresolvedBase {
    pub module: String,
    pub class: String,
    pub parent_name: String,
    pub parent_module: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ShadowedField {
    pub module: String,
    pub class: String,
    pub field: String,
    pub child_offset: u32,
    pub parent_offset: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct OutOfBoundsField {
    pub module: String,
    pub class: String,
    pub field: String,
    pub offset: u32,
    pub class_size: u32,
}
