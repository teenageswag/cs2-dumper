//! Deterministic C++20 SDK emitter.
//!
//! Emits directly from the in-memory [`SdkModel`]:
//! ```text
//! <out>/
//!   sdk.hpp
//!   runtime.hpp              (copied verbatim from src/sdk/runtime.hpp)
//!   interfaces.hpp           (when interfaces are present)
//!   <module>/
//!     module.hpp
//!     enums.hpp              (when module has enums)
//!     <ClassName>.hpp        (one class per file)
//! ```

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result};

use super::model::{
    Class, Field, InterfaceResolution, Method, MethodKind, Module, SdkInterface, SdkModel,
};
use super::type_parser::{
    TypeExpr, is_runtime_template, is_runtime_type, sanitize_comment, sanitize_cpp_ident,
};

/// Static runtime header text (never generated dynamically).
pub const STATIC_RUNTIME_HPP: &str = include_str!("runtime.hpp");
/// Static SDK usage guide copied alongside `sdk.hpp`.
pub const STATIC_README_MD: &str = include_str!("README.md");

/// Optional extra generated headers to include from `sdk.hpp`.
#[derive(Clone, Debug, Default)]
pub struct ExtraIncludes {
    /// Relative paths from the SDK root (e.g. `"offsets.hpp"`, `"engine/cusercmd.h"`).
    pub headers: Vec<String>,
}

/// Result of emitting an SDK tree in memory (`relative_path -> file_contents`).
pub type EmittedFiles = BTreeMap<String, String>;

#[derive(Clone, Debug)]
struct TypeLookup {
    /// `(module_ns, cpp_name)` of every class in the model.
    classes: BTreeSet<(String, String)>,
    /// `(module_ns, cpp_name)` of every enum in the model.
    enums: BTreeSet<(String, String)>,
    /// `cpp_name -> sorted list of module_ns` for cross-module resolution of field types.
    class_modules: BTreeMap<String, Vec<String>>,
    enum_modules: BTreeMap<String, Vec<String>>,
}

impl TypeLookup {
    fn from_model(model: &SdkModel) -> Self {
        let mut classes = BTreeSet::new();
        let mut enums = BTreeSet::new();
        let mut class_modules: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut enum_modules: BTreeMap<String, Vec<String>> = BTreeMap::new();

        for (mod_ns, module) in &model.modules {
            for c in &module.classes {
                classes.insert((mod_ns.clone(), c.cpp_name.clone()));
                class_modules
                    .entry(c.cpp_name.clone())
                    .or_default()
                    .push(mod_ns.clone());
            }
            for e in &module.enums {
                enums.insert((mod_ns.clone(), e.cpp_name.clone()));
                enum_modules
                    .entry(e.cpp_name.clone())
                    .or_default()
                    .push(mod_ns.clone());
            }
        }

        Self {
            classes,
            enums,
            class_modules,
            enum_modules,
        }
    }

    fn resolve_named(&self, current_mod: &str, raw_name: &str) -> NamedResolution {
        if is_runtime_type(raw_name) {
            return NamedResolution::Runtime(raw_name.to_string());
        }

        let cpp = sanitize_cpp_ident(raw_name);
        // Same-module class or enum has priority.
        if self.classes.contains(&(current_mod.to_string(), cpp.clone())) {
            return NamedResolution::Class {
                module_ns: current_mod.to_string(),
                cpp_name: cpp,
            };
        }
        if self.enums.contains(&(current_mod.to_string(), cpp.clone())) {
            return NamedResolution::Enum {
                module_ns: current_mod.to_string(),
                cpp_name: cpp,
            };
        }

        // Global scope (`!GlobalTypes` -> `global_types`) fallback.
        if self.classes.contains(&("global_types".to_string(), cpp.clone())) {
            return NamedResolution::Class {
                module_ns: "global_types".to_string(),
                cpp_name: cpp,
            };
        }
        if self.enums.contains(&("global_types".to_string(), cpp.clone())) {
            return NamedResolution::Enum {
                module_ns: "global_types".to_string(),
                cpp_name: cpp,
            };
        }

        // Unique cross-module match (only when unambiguous — 1 owning module).
        if let Some(mods) = self.class_modules.get(&cpp)
            && mods.len() == 1
        {
            return NamedResolution::Class {
                module_ns: mods[0].clone(),
                cpp_name: cpp,
            };
        }
        if let Some(mods) = self.enum_modules.get(&cpp)
            && mods.len() == 1
        {
            return NamedResolution::Enum {
                module_ns: mods[0].clone(),
                cpp_name: cpp,
            };
        }

        NamedResolution::Unresolved
    }
}

enum NamedResolution {
    Runtime(String),
    Class { module_ns: String, cpp_name: String },
    Enum { module_ns: String, cpp_name: String },
    Unresolved,
}

#[derive(Default)]
struct FieldDeps {
    /// Forward-declared classes keyed by `module_ns -> set of cpp_name`.
    forward_classes: BTreeMap<String, BTreeSet<String>>,
    /// Modules whose `enums.hpp` must be included.
    enum_modules: BTreeSet<String>,
}

enum RenderedFieldType {
    /// Fully typed accessor using `SCHEMA_IN(mod, cls, fld, name, <cpp_type>)`.
    Typed {
        cpp_type: String,
        unresolved_comment: Option<String>,
    },
    /// Unresolved value type or bitfield: emits `void* <name>_ptr()` + comment.
    RawPtr { reason: String },
}

/// Render the entire SDK tree into an in-memory map (`relative_path -> content`).
///
/// 100% deterministic: no timestamps, sorted keys, topological class/module ordering.
pub fn render_sdk(model: &SdkModel, extras: &ExtraIncludes) -> EmittedFiles {
    let mut files = EmittedFiles::new();
    let lookup = TypeLookup::from_model(model);

    // Static runtime.hpp and README.md (copied verbatim).
    files.insert("runtime.hpp".to_string(), STATIC_RUNTIME_HPP.to_string());
    files.insert("README.md".to_string(), STATIC_README_MD.to_string());

    // Per-module headers.
    for (mod_ns, module) in &model.modules {
        if !module.enums.is_empty() {
            files.insert(
                format!("{}/enums.hpp", mod_ns),
                render_enums_hpp(module),
            );
        }

        for cls in &module.classes {
            files.insert(
                format!("{}/{}.hpp", mod_ns, cls.cpp_name),
                render_class_hpp(cls, &lookup),
            );
        }

        files.insert(
            format!("{}/module.hpp", mod_ns),
            render_module_hpp(module),
        );
    }

    // Interfaces header (if any interfaces exist).
    let has_interfaces = !model.interfaces.is_empty();
    let has_convar = model.interfaces.iter().any(|i| i.field_name == "convar");
    if has_interfaces {
        files.insert(
            "interfaces.hpp".to_string(),
            render_interfaces_hpp(&model.interfaces),
        );
    }

    // Umbrella sdk.hpp.
    let module_order = topo_sort_modules(model);
    files.insert(
        "sdk.hpp".to_string(),
        render_umbrella_hpp(
            &module_order,
            has_interfaces,
            has_convar,
            extras,
            model.build_number,
        ),
    );

    files
}

/// Write all emitted SDK files to `out_dir`.
pub fn write_sdk(out_dir: &Path, model: &SdkModel, extras: &ExtraIncludes) -> Result<usize> {
    let files = render_sdk(model, extras);
    fs::create_dir_all(out_dir)
        .with_context(|| format!("failed to create {}", out_dir.display()))?;

    for (rel_path, content) in &files {
        let full_path = out_dir.join(rel_path);
        if let Some(parent) = full_path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("failed to create {}", parent.display()))?;
        }
        fs::write(&full_path, content)
            .with_context(|| format!("failed to write {}", full_path.display()))?;
    }

    Ok(files.len())
}

/// Documented stub for `--layout` mode.
pub fn layout_mode_error() -> anyhow::Error {
    anyhow::anyhow!(
        "--layout mode is not yet supported: CS2's SchemaType reader (src/source2/schema_system/schema_type.rs) \
         currently extracts only the type name string at +0x08 and does not read field byte sizes \
         (type_category / GetSize()). In addition, the schema references external non-schema types and \
         bitfields without known sizeof, making exact padding and `static_assert(sizeof(T) == k_size)` \
         unsound. Run without --layout to use the default runtime-offset SDK mode."
    )
}

fn render_enums_hpp(module: &Module) -> String {
    let mut s = String::with_capacity(4096);
    s.push_str("// Generated by cs2-sdk (do not edit)\n");
    s.push_str("#pragma once\n\n");
    s.push_str("#include <cstdint>\n\n");
    let _ = writeln!(s, "namespace sdk::{} {{\n", module.ns_name);

    for e in &module.enums {
        let _ = writeln!(
            s,
            "enum class {} : {} {{",
            e.cpp_name,
            e.underlying.cpp_name()
        );
        for m in &e.members {
            let val_str = if m.value < 0 {
                format!("{}", m.value)
            } else {
                format!("0x{:X}", m.value as u64)
            };
            if m.metadata.is_empty() {
                let _ = writeln!(s, "    {} = {},", m.name, val_str);
            } else {
                let _ = writeln!(
                    s,
                    "    {} = {}, // {}",
                    m.name,
                    val_str,
                    m.metadata.join(", ")
                );
            }
        }
        s.push_str("};\n\n");
    }

    let _ = writeln!(s, "}} // namespace sdk::{}", module.ns_name);
    s
}

fn render_class_hpp(cls: &Class, lookup: &TypeLookup) -> String {
    let mut deps = FieldDeps::default();
    let mut rendered_fields: Vec<(&Field, RenderedFieldType)> = Vec::with_capacity(cls.fields.len());

    for f in &cls.fields {
        let rendered = render_field_type(&f.ty, &f.raw_type, &cls.module_ns, lookup, &mut deps);
        rendered_fields.push((f, rendered));
    }

    // Do not forward-declare the class itself or its direct base (already included).
    if let Some(local_fwds) = deps.forward_classes.get_mut(&cls.module_ns) {
        local_fwds.remove(&cls.cpp_name);
    }
    if let Some(base) = &cls.base
        && let Some(base_mod_fwds) = deps.forward_classes.get_mut(&base.module_ns)
    {
        base_mod_fwds.remove(&base.cpp_name);
    }

    let mut s = String::with_capacity(2048);
    s.push_str("// Generated by cs2-sdk (do not edit)\n");
    s.push_str("#pragma once\n\n");
    s.push_str("#include \"../runtime.hpp\"\n");

    // Base class include ONLY (no element includes for arrays or fields).
    if let Some(base) = &cls.base {
        if base.module_ns == cls.module_ns {
            let _ = writeln!(s, "#include \"{}.hpp\"", base.cpp_name);
        } else {
            let _ = writeln!(s, "#include \"../{}/{}.hpp\"", base.module_ns, base.cpp_name);
        }
    }

    // Enum header includes (acyclic — enums.hpp only includes <cstdint>).
    for emod in &deps.enum_modules {
        if emod == &cls.module_ns {
            s.push_str("#include \"enums.hpp\"\n");
        } else {
            let _ = writeln!(s, "#include \"../{}/enums.hpp\"", emod);
        }
    }
    s.push('\n');

    // Cross-module forward declarations (sorted deterministically by BTreeMap/BTreeSet).
    let mut wrote_cross_fwd = false;
    for (fmod, fnames) in &deps.forward_classes {
        if fmod == &cls.module_ns || fnames.is_empty() {
            continue;
        }
        let _ = writeln!(s, "namespace sdk::{} {{", fmod);
        for fname in fnames {
            let _ = writeln!(s, "    class {};", fname);
        }
        s.push_str("}\n");
        wrote_cross_fwd = true;
    }
    if wrote_cross_fwd {
        s.push('\n');
    }

    let _ = writeln!(s, "namespace sdk::{} {{\n", cls.module_ns);

    // Same-module forward declarations.
    if let Some(local_fwds) = deps.forward_classes.get(&cls.module_ns)
        && !local_fwds.is_empty()
    {
        for fname in local_fwds {
            let _ = writeln!(s, "class {};", fname);
        }
        s.push('\n');
    }

    let base_clause = match &cls.base {
        Some(base) if base.module_ns == cls.module_ns => format!(" : public {}", base.cpp_name),
        Some(base) => format!(" : public ::sdk::{}::{}", base.module_ns, base.cpp_name),
        None => String::new(),
    };

    let _ = writeln!(s, "class {}{} {{", cls.cpp_name, base_clause);
    s.push_str("public:\n");
    let _ = writeln!(s, "    static constexpr std::uint32_t k_size = 0x{:X};", cls.size);

    if !rendered_fields.is_empty() {
        s.push('\n');
        for (f, rendered) in &rendered_fields {
            match rendered {
                RenderedFieldType::Typed {
                    cpp_type,
                    unresolved_comment,
                } => {
                    let mod_esc = escape_cpp_str(&cls.module_raw);
                    let cls_esc = escape_cpp_str(&cls.raw_name);
                    let fld_esc = escape_cpp_str(&f.raw_name);
                    match unresolved_comment {
                        Some(comment) => {
                            let _ = writeln!(
                                s,
                                "    SCHEMA_IN(\"{}\", \"{}\", \"{}\", {}, {}) /* unresolved: {} */",
                                mod_esc,
                                cls_esc,
                                fld_esc,
                                f.accessor_name,
                                cpp_type,
                                sanitize_comment(comment),
                            );
                        }
                        None => {
                            let _ = writeln!(
                                s,
                                "    SCHEMA_IN(\"{}\", \"{}\", \"{}\", {}, {})",
                                mod_esc, cls_esc, fld_esc, f.accessor_name, cpp_type,
                            );
                        }
                    }
                }
                RenderedFieldType::RawPtr { reason } => {
                    let mod_esc = escape_cpp_str(&cls.module_raw);
                    let cls_esc = escape_cpp_str(&cls.raw_name);
                    let fld_esc = escape_cpp_str(&f.raw_name);
                    let _ = writeln!(s, "    // unresolved: {}", sanitize_comment(reason));
                    let _ = writeln!(s, "    void* {}_ptr() {{", f.accessor_name);
                    let _ = writeln!(
                        s,
                        "        static const auto offset = ::sdk::SchemaManager::require_offset(\"{}\", \"{}\", \"{}\");",
                        mod_esc, cls_esc, fld_esc
                    );
                    s.push_str(
                        "        return reinterpret_cast<void*>(reinterpret_cast<std::uintptr_t>(this) + offset);\n",
                    );
                    s.push_str("    }\n");
                }
            }
        }
    }

    if !cls.methods.is_empty() {
        s.push_str("\n    // Methods\n");
        for m in &cls.methods {
            render_method(&mut s, m);
        }
    }

    s.push_str("};\n\n");
    let _ = writeln!(s, "}} // namespace sdk::{}", cls.module_ns);
    s
}

fn render_method(s: &mut String, m: &Method) {
    let params = m
        .args
        .iter()
        .map(|a| format!("{} {}", a.ty, a.name))
        .collect::<Vec<_>>()
        .join(", ");
    let call_args = m
        .args
        .iter()
        .map(|a| a.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let fn_arg_types = if m.args.is_empty() {
        "void*".to_string()
    } else {
        let rest = m
            .args
            .iter()
            .map(|a| a.ty.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        format!("void*, {}", rest)
    };
    let is_void = m.ret.trim() == "void";

    let _ = writeln!(s, "    {} {}({}) {{", m.ret, m.name, params);
    match &m.kind {
        MethodKind::Virtual { index } => {
            if call_args.is_empty() {
                if is_void {
                    let _ = writeln!(s, "        ::sdk::vfunc<void>(this, {});", index);
                } else {
                    let _ = writeln!(s, "        return ::sdk::vfunc<{}>(this, {});", m.ret, index);
                }
            } else if is_void {
                let _ = writeln!(s, "        ::sdk::vfunc<void>(this, {}, {});", index, call_args);
            } else {
                let _ = writeln!(
                    s,
                    "        return ::sdk::vfunc<{}>(this, {}, {});",
                    m.ret, index, call_args
                );
            }
        }
        MethodKind::Pattern {
            module,
            pattern,
            rel32,
            extra_off,
        } => {
            let _ = writeln!(s, "        using fn_t = {}(__fastcall*)({});", m.ret, fn_arg_types);
            let mod_esc = escape_cpp_str(module);
            let pat_esc = escape_cpp_str(pattern);
            match rel32 {
                Some((rel_off, rel_extra)) => {
                    let _ = writeln!(
                        s,
                        "        static const auto fn = reinterpret_cast<fn_t>(::sdk::find_rel32(\"{}\", \"{}\", {}, {}));",
                        mod_esc, pat_esc, rel_off, rel_extra
                    );
                }
                None if *extra_off != 0 => {
                    let _ = writeln!(
                        s,
                        "        static const auto addr = reinterpret_cast<std::uintptr_t>(::sdk::find(\"{}\", \"{}\"));",
                        mod_esc, pat_esc
                    );
                    let _ = writeln!(
                        s,
                        "        static const auto fn = addr ? reinterpret_cast<fn_t>(addr + ({})) : nullptr;",
                        extra_off
                    );
                }
                None => {
                    let _ = writeln!(
                        s,
                        "        static const auto fn = reinterpret_cast<fn_t>(::sdk::find(\"{}\", \"{}\"));",
                        mod_esc, pat_esc
                    );
                }
            }
            if is_void {
                s.push_str("        if (!fn) return;\n");
                if call_args.is_empty() {
                    s.push_str("        fn(this);\n");
                } else {
                    let _ = writeln!(s, "        fn(this, {});", call_args);
                }
            } else {
                let _ = writeln!(s, "        if (!fn) return {}{{}};", m.ret);
                if call_args.is_empty() {
                    s.push_str("        return fn(this);\n");
                } else {
                    let _ = writeln!(s, "        return fn(this, {});", call_args);
                }
            }
        }
    }
    s.push_str("    }\n");
}

/// Render a field's [`TypeExpr`] according to rules 1 and 2:
/// - Unresolved VALUE types and `bitfield:N` -> `RawPtr` (`void* <name>_ptr()` + comment).
/// - Unresolved POINTER types (`Unknown*`, `Unknown**`, `Unknown*[N]`) -> `std::uintptr_t` + comment.
/// - Arrays `T[N]` -> `std::array<T, N>` (no `FixedArray`, no element includes; forward-decl only).
fn render_field_type(
    ty: &TypeExpr,
    raw_type: &str,
    current_mod: &str,
    lookup: &TypeLookup,
    deps: &mut FieldDeps,
) -> RenderedFieldType {
    let mut local_deps = FieldDeps::default();
    let mut had_unresolved_ptr = false;

    match render_type_inner(ty, current_mod, lookup, &mut local_deps, &mut had_unresolved_ptr) {
        Some(cpp_type) => {
            // Merge dependencies only when we actually emit the typed accessor.
            for (m, set) in local_deps.forward_classes {
                deps.forward_classes.entry(m).or_default().extend(set);
            }
            deps.enum_modules.extend(local_deps.enum_modules);
            RenderedFieldType::Typed {
                cpp_type,
                unresolved_comment: had_unresolved_ptr.then(|| raw_type.to_string()),
            }
        }
        None => RenderedFieldType::RawPtr {
            reason: raw_type.to_string(),
        },
    }
}

/// Returns `Some(cpp_type)` when the type can be emitted as a typed `SCHEMA_IN` accessor,
/// or `None` when an unresolved VALUE type / bitfield is encountered (caller emits `void* _ptr()`).
fn render_type_inner(
    ty: &TypeExpr,
    current_mod: &str,
    lookup: &TypeLookup,
    deps: &mut FieldDeps,
    had_unresolved_ptr: &mut bool,
) -> Option<String> {
    match ty {
        TypeExpr::Primitive(p) => Some((*p).to_string()),
        TypeExpr::IntLiteral(n) => Some(n.to_string()),
        TypeExpr::Unresolved(_) => None,
        TypeExpr::Named(name) => match lookup.resolve_named(current_mod, name) {
            NamedResolution::Runtime(r) => Some(format!("::sdk::{}", r)),
            NamedResolution::Class {
                module_ns,
                cpp_name,
            } => {
                deps.forward_classes
                    .entry(module_ns.clone())
                    .or_default()
                    .insert(cpp_name.clone());
                if module_ns == current_mod {
                    Some(cpp_name)
                } else {
                    Some(format!("::sdk::{}::{}", module_ns, cpp_name))
                }
            }
            NamedResolution::Enum {
                module_ns,
                cpp_name,
            } => {
                deps.enum_modules.insert(module_ns.clone());
                if module_ns == current_mod {
                    Some(cpp_name)
                } else {
                    Some(format!("::sdk::{}::{}", module_ns, cpp_name))
                }
            }
            NamedResolution::Unresolved => None,
        },
        TypeExpr::Pointer(inner) => {
            let mut inner_deps = FieldDeps::default();
            let mut inner_unres = false;
            match render_type_inner(inner, current_mod, lookup, &mut inner_deps, &mut inner_unres) {
                Some(inner_cpp) => {
                    for (m, set) in inner_deps.forward_classes {
                        deps.forward_classes.entry(m).or_default().extend(set);
                    }
                    deps.enum_modules.extend(inner_deps.enum_modules);
                    if inner_unres {
                        *had_unresolved_ptr = true;
                        Some("std::uintptr_t".to_string())
                    } else {
                        Some(format!("{}*", inner_cpp))
                    }
                }
                None => {
                    // Pointer to an unresolved type -> std::uintptr_t (Rule 2).
                    *had_unresolved_ptr = true;
                    Some("std::uintptr_t".to_string())
                }
            }
        }
        TypeExpr::Array { elem, len } => {
            let elem_cpp = render_type_inner(elem, current_mod, lookup, deps, had_unresolved_ptr)?;
            Some(format!("std::array<{}, {}>", elem_cpp, len))
        }
        TypeExpr::Template { name, args } => {
            if !is_runtime_template(name) {
                return None;
            }
            let mut rendered_args = Vec::with_capacity(args.len());
            for arg in args {
                let a = render_type_inner(arg, current_mod, lookup, deps, had_unresolved_ptr)?;
                rendered_args.push(a);
            }
            let prefix = if name.starts_with("std::") {
                name.clone()
            } else {
                format!("::sdk::{}", name)
            };
            Some(format!("{}<{}>", prefix, rendered_args.join(", ")))
        }
    }
}

fn render_module_hpp(module: &Module) -> String {
    let mut s = String::with_capacity(1024);
    s.push_str("// Generated by cs2-sdk (do not edit)\n");
    s.push_str("#pragma once\n\n");
    if !module.enums.is_empty() {
        s.push_str("#include \"enums.hpp\"\n");
    }
    for cls in &module.classes {
        let _ = writeln!(s, "#include \"{}.hpp\"", cls.cpp_name);
    }
    s
}

fn interface_display_priority(field_name: &str) -> u8 {
    match field_name {
        "schema_system" => 0,
        "input_system" => 1,
        "engine_client" => 2,
        "convar" => 3,
        "csgo_input" => 4,
        "pvs_manager" => 5,
        "panorama_ui_engine" => 6,
        "source2_client" => 7,
        "prediction" => 8,
        "inventory_manager" => 9,
        "client_mode" => 10,
        "game_resource_service" => 11,
        "game_event_system" => 12,
        "material_system" => 13,
        "scene_system" => 14,
        "resource_system" => 15,
        "network_system" => 16,
        "localize" => 17,
        "sound_system" => 18,
        "particle_system_mgr" => 19,
        "render_device_mgr" => 20,
        "animation_system" => 21,
        _ => 100,
    }
}

fn render_interfaces_hpp(interfaces: &[SdkInterface]) -> String {
    let mut s = String::with_capacity(8192);
    s.push_str("// Generated by cs2-sdk (do not edit)\n");
    s.push_str("#pragma once\n\n");
    s.push_str("#include <cstddef>\n");
    s.push_str("#include <cstdint>\n");
    s.push_str("#include \"runtime.hpp\"\n\n");
    s.push_str("namespace sdk::interfaces {\n\n");

    let mut by_mod: BTreeMap<&str, Vec<&SdkInterface>> = BTreeMap::new();
    for iface in interfaces {
        by_mod.entry(iface.module_ns.as_str()).or_default().push(iface);
    }

    for (mod_ns, list) in by_mod {
        let _ = writeln!(s, "namespace {} {{\n", mod_ns);
        for iface in list {
            if !iface.iface_names.is_empty() {
                let _ = writeln!(s, "// interfaces: {}", iface.iface_names.join(", "));
            }
            let _ = writeln!(s, "struct {} {{", iface.cpp_name);
            for m in &iface.methods {
                let params = m
                    .args
                    .iter()
                    .map(|a| format!("{} {}", a.ty, a.name))
                    .collect::<Vec<_>>()
                    .join(", ");
                let _ = writeln!(
                    s,
                    "    virtual {} {}({}) = 0; // slot {}",
                    m.ret, m.name, params, m.index
                );
            }
            if !iface.helpers.is_empty() {
                s.push('\n');
                for h in &iface.helpers {
                    let params = h
                        .args
                        .iter()
                        .map(|a| format!("{} {}", a.ty, a.name))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let const_qual = if h.is_const { " const" } else { "" };
                    let _ = writeln!(s, "    {} {}({}){} noexcept {{", h.ret, h.name, params, const_qual);
                    let _ = writeln!(s, "        {}", h.body);
                    s.push_str("    }\n");
                }
            }
            s.push_str("};\n\n");
        }
        let _ = writeln!(s, "}} // namespace {}\n", mod_ns);
    }

    s.push_str("} // namespace sdk::interfaces\n\n");

    // Emit ready-to-use `sdk::Interfaces` registry with automatic setup().
    let mut ordered: Vec<&SdkInterface> = interfaces.iter().collect();
    ordered.sort_by(|a, b| {
        interface_display_priority(&a.field_name)
            .cmp(&interface_display_priority(&b.field_name))
            .then_with(|| a.field_name.cmp(&b.field_name))
    });

    s.push_str("namespace sdk {\n\n");
    s.push_str("/// Pre-resolved CS2 interface pointers (populated by `sdk::setup()` / `sdk::Interfaces::setup()`).\n");
    s.push_str("class Interfaces {\n");
    s.push_str("public:\n");
    for iface in &ordered {
        let _ = writeln!(
            s,
            "    static inline ::sdk::interfaces::{}::{}* {} = nullptr;",
            iface.module_ns, iface.cpp_name, iface.field_name
        );
    }

    s.push('\n');
    s.push_str("    /// Automatically resolves all registered (CreateInterface) and pattern-backed\n");
    s.push_str("    /// singleton interfaces. Safe to call multiple times as new DLLs load.\n");
    s.push_str("    static bool setup() noexcept {\n");
    for iface in &ordered {
        let cpp_ty = format!("::sdk::interfaces::{}::{}", iface.module_ns, iface.cpp_name);
        match &iface.resolution {
            InterfaceResolution::CreateInterface {
                module,
                interface_name,
            } => {
                let _ = writeln!(s, "        if (!{}) {{", iface.field_name);
                let _ = writeln!(
                    s,
                    "            {} = ::sdk::get_interface<{}>(\"{}\", \"{}\");",
                    iface.field_name,
                    cpp_ty,
                    escape_cpp_str(module),
                    escape_cpp_str(interface_name)
                );
                s.push_str("        }\n");
            }
            InterfaceResolution::Pattern {
                module,
                pattern,
                rel32,
                deref,
            } => {
                let _ = writeln!(s, "        if (!{}) {{", iface.field_name);
                let addr_expr = match rel32 {
                    Some((rel_off, extra_off)) => format!(
                        "::sdk::find_rel32(\"{}\", \"{}\", {}, {})",
                        escape_cpp_str(module),
                        escape_cpp_str(pattern),
                        rel_off,
                        extra_off
                    ),
                    None => format!(
                        "::sdk::find(\"{}\", \"{}\")",
                        escape_cpp_str(module),
                        escape_cpp_str(pattern)
                    ),
                };
                if *deref {
                    let _ = writeln!(
                        s,
                        "            if (auto* slot = reinterpret_cast<{}**>({})) {} = *slot;",
                        cpp_ty, addr_expr, iface.field_name
                    );
                } else {
                    let _ = writeln!(
                        s,
                        "            {} = reinterpret_cast<{}*>({});",
                        iface.field_name, cpp_ty, addr_expr
                    );
                }
                s.push_str("        }\n");
            }
            InterfaceResolution::None => {}
        }
    }
    s.push_str("        return is_ready();\n");
    s.push_str("    }\n\n");

    let required_fields: Vec<&str> = ordered
        .iter()
        .filter(|i| i.required && i.resolution != InterfaceResolution::None)
        .map(|i| i.field_name.as_str())
        .collect();
    s.push_str("    static bool is_ready() noexcept {\n");
    if required_fields.is_empty() {
        s.push_str("        return true;\n");
    } else {
        let _ = writeln!(s, "        return {};", required_fields.join(" && "));
    }
    s.push_str("    }\n\n");

    s.push_str("    static void reset() noexcept {\n");
    for iface in &ordered {
        let _ = writeln!(s, "        {} = nullptr;", iface.field_name);
    }
    s.push_str("    }\n");
    s.push_str("};\n\n");
    s.push_str("} // namespace sdk\n");
    s
}

fn render_umbrella_hpp(
    module_order: &[String],
    has_interfaces: bool,
    has_convar: bool,
    extras: &ExtraIncludes,
    build_number: Option<u32>,
) -> String {
    let mut s = String::with_capacity(1024);
    s.push_str("// Generated by cs2-sdk (do not edit)\n");
    s.push_str("#pragma once\n\n");
    s.push_str("#include \"runtime.hpp\"\n\n");
    if let Some(bn) = build_number {
        let _ = writeln!(s, "namespace sdk {{ inline constexpr std::uint32_t k_build = {}; }}\n", bn);
    }

    for mod_ns in module_order {
        let _ = writeln!(s, "#include \"{}/module.hpp\"", mod_ns);
    }

    if has_interfaces {
        s.push_str("\n#include \"interfaces.hpp\"\n");
    }

    let mut has_entity_system = false;
    if !extras.headers.is_empty() {
        s.push('\n');
        let mut sorted = extras.headers.clone();
        sorted.sort();
        sorted.dedup();
        for h in sorted {
            if h == "impl/entity_system.hpp" {
                has_entity_system = true;
            }
            let _ = writeln!(s, "#include \"{}\"", h);
        }
    }

    // Emit unified one-shot `sdk::setup()` entry point.
    s.push_str("\nnamespace sdk {\n\n");
    s.push_str("/// One-shot SDK initialization: resolves game interfaces, initializes\n");
    s.push_str("/// EntitySystem, loads/validates SchemaManager offsets, and populates\n");
    s.push_str("/// the runtime ConVar cache.\n");
    s.push_str("inline bool setup() {\n");
    s.push_str("    bool ok = true;\n");
    if has_interfaces {
        s.push_str("    ok = Interfaces::setup() && ok;\n");
    }
    if has_entity_system {
        s.push_str("    EntitySystem::setup();\n");
    }
    s.push_str("    ok = SchemaManager::validate() && ok;\n");
    if has_convar {
        s.push_str("    if (Interfaces::convar) {\n");
        s.push_str("        Interfaces::convar->setup();\n");
        s.push_str("    }\n");
    }
    s.push_str("    return ok;\n");
    s.push_str("}\n\n");
    s.push_str("#ifndef SDK_CUSTOM_SCHEMA_MANAGER\n");
    s.push_str("inline bool setup(SchemaManager::ValidationFailCallback on_missing_schema) {\n");
    s.push_str("    bool ok = true;\n");
    if has_interfaces {
        s.push_str("    ok = Interfaces::setup() && ok;\n");
    }
    if has_entity_system {
        s.push_str("    EntitySystem::setup();\n");
    }
    s.push_str("    ok = SchemaManager::validate(on_missing_schema) && ok;\n");
    if has_convar {
        s.push_str("    if (Interfaces::convar) {\n");
        s.push_str("        Interfaces::convar->setup();\n");
        s.push_str("    }\n");
    }
    s.push_str("    return ok;\n");
    s.push_str("}\n");
    s.push_str("#endif // SDK_CUSTOM_SCHEMA_MANAGER\n\n");
    s.push_str("} // namespace sdk\n");

    s
}

/// Topologically sort modules by cross-module base dependencies (`global_types` first,
/// alphabetical tie-breaking via `BTreeSet`).
fn topo_sort_modules(model: &SdkModel) -> Vec<String> {
    let all_mods: BTreeSet<String> = model.modules.keys().cloned().collect();
    let mut in_degree: BTreeMap<String, usize> = BTreeMap::new();
    let mut adj: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

    for m in &all_mods {
        in_degree.insert(m.clone(), 0);
    }

    for (mod_ns, module) in &model.modules {
        let mut deps: BTreeSet<String> = BTreeSet::new();
        for c in &module.classes {
            if let Some(base) = &c.base
                && base.module_ns != *mod_ns
                && all_mods.contains(&base.module_ns)
            {
                deps.insert(base.module_ns.clone());
            }
        }
        for dep in deps {
            if adj.entry(dep).or_default().insert(mod_ns.clone()) {
                *in_degree.entry(mod_ns.clone()).or_insert(0) += 1;
            }
        }
    }

    let mut ready: BTreeSet<(u8, String)> = in_degree
        .iter()
        .filter(|&(_, &deg)| deg == 0)
        .map(|(m, _)| (mod_priority(m), m.clone()))
        .collect();

    let mut order = Vec::with_capacity(all_mods.len());
    while let Some((_, m)) = ready.pop_first() {
        order.push(m.clone());
        if let Some(kids) = adj.get(&m) {
            for kid in kids {
                if let Some(deg) = in_degree.get_mut(kid) {
                    *deg = deg.saturating_sub(1);
                    if *deg == 0 {
                        ready.insert((mod_priority(kid), kid.clone()));
                    }
                }
            }
        }
    }

    if order.len() < all_mods.len() {
        let placed: BTreeSet<String> = order.iter().cloned().collect();
        for m in all_mods {
            if !placed.contains(&m) {
                order.push(m);
            }
        }
    }

    order
}

fn mod_priority(mod_ns: &str) -> u8 {
    if mod_ns == "global_types" { 0 } else { 1 }
}

fn escape_cpp_str(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}
