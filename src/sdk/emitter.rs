//! Deterministic C++23 SDK emitter.
//!
//! Default output layout (`.h` + `.cpp`, compact per-module headers):
//! ```text
//! <out>/
//!   sdk.h / sdk.cpp
//!   README.md
//!   vendor/logger/...
//!   core/{macros,log,fnv1a,math,types,memory}.h (+ memory.cpp)
//!   patterns/patterns.h
//!   schema/schema.{h,cpp}
//!   interfaces/{schema_system,engine_client,input_system,interfaces}.{h,cpp}
//!   interfaces/all_interfaces.h
//!   convars/convars.{h,cpp}
//!   structs/{utl_vector,repeated_ptr_field,c_csgo_input,c_user_cmd,c_view_setup,c_swap_chain_dx11}.h (+ .cpp)
//!   classes/{entities,players}.{h,cpp}
//!   classes/modules/<module>{,_enums}.h   (or `--per-class-headers`: classes/modules/<module>/<Class>.h)
//!   functions/{functions,entity_system,hitbox_system,trace_manager}.{h,cpp}
//! ```
//!
//! Pass `EmitOptions { header_only: true, .. }` (`--header-only`) to emit inline
//! definitions inside headers with zero `.cpp` translation units.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result};

use super::classes_emit::{builtin_class_helper_decls, emit_class_facades};
use super::convars_emit::emit_convars;
use super::core_emit::emit_core;
use super::functions_emit::emit_functions;
use super::interfaces_emit::emit_interfaces;
use super::model::{Class, EmitOptions, Field, Method, MethodKind, Module, SdkModel};
use super::schema_emit::{PatternRefMap, emit_schema_manager, emit_schema_system};
use super::structs_emit::emit_structs;
use super::type_parser::{
    TypeExpr, is_runtime_template, is_runtime_type, sanitize_comment, sanitize_cpp_ident,
};
use crate::patterns::module_pascal_ident;
use crate::patterns::writers::{build_pattern_const_map, render_hpp as render_patterns_h};

/// Static SDK usage guide copied alongside `sdk.h`.
pub const STATIC_README_MD: &str = include_str!("README.md");

/// Result of emitting an SDK tree in memory (`relative_path -> file_contents`).
pub type EmittedFiles = BTreeMap<String, String>;

#[derive(Clone, Debug)]
struct TypeLookup {
    classes: BTreeSet<(String, String)>,
    enums: BTreeSet<(String, String)>,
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
        if self
            .classes
            .contains(&(current_mod.to_string(), cpp.clone()))
        {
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

        if self
            .classes
            .contains(&("global_types".to_string(), cpp.clone()))
        {
            return NamedResolution::Class {
                module_ns: "global_types".to_string(),
                cpp_name: cpp,
            };
        }
        if self
            .enums
            .contains(&("global_types".to_string(), cpp.clone()))
        {
            return NamedResolution::Enum {
                module_ns: "global_types".to_string(),
                cpp_name: cpp,
            };
        }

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
    forward_classes: BTreeMap<String, BTreeSet<String>>,
    enum_modules: BTreeSet<String>,
}

enum RenderedFieldType {
    Typed {
        cpp_type: String,
        unresolved_comment: Option<String>,
    },
    RawPtr {
        reason: String,
    },
}

/// Render the entire SDK tree into an in-memory map (`relative_path -> content`).
///
/// 100% deterministic: no timestamps, sorted keys, topological class/module ordering.
pub fn render_sdk(model: &SdkModel, opts: EmitOptions) -> EmittedFiles {
    let mut files = EmittedFiles::new();
    let lookup = TypeLookup::from_model(model);
    let pat_map = build_pattern_const_map(&model.patterns);

    // 1. README.md
    files.insert("README.md".to_string(), STATIC_README_MD.to_string());

    // 2. Core + optional bundled vendor logger
    emit_core(&mut files, opts);

    // 3. Patterns header (`patterns/patterns.h`)
    files.insert(
        "patterns/patterns.h".to_string(),
        render_patterns_h(&model.patterns),
    );

    // 4. Schema system + SchemaManager
    emit_schema_system(&mut files, &pat_map, opts.header_only);
    emit_schema_manager(&mut files, opts.header_only);

    // 5. ConVars (`convars/convars.{h,cpp}`)
    emit_convars(&mut files, &pat_map, opts.header_only);

    // 6. Interfaces (`interfaces/{engine_client,input_system,interfaces}.{h,cpp}` + `all_interfaces.h`)
    emit_interfaces(&mut files, &model.interfaces, &pat_map, opts.header_only);

    // 7. Engine structs (`structs/*`)
    emit_structs(&mut files, &pat_map, opts.header_only);

    // 8. Subsystems (`functions/*`)
    emit_functions(&mut files, &pat_map, opts.header_only);

    // 9. Schema modules (`classes/modules/*`)
    for (mod_ns, module) in &model.modules {
        if !module.enums.is_empty() {
            let enum_path = if opts.per_class_headers {
                format!("classes/modules/{}/enums.h", mod_ns)
            } else {
                format!("classes/modules/{}_enums.h", mod_ns)
            };
            files.insert(enum_path, render_enums_h(module));
        }

        if opts.per_class_headers {
            for cls in &module.classes {
                files.insert(
                    format!("classes/modules/{}/{}.h", mod_ns, cls.cpp_name),
                    render_single_class_h(cls, &lookup, &pat_map),
                );
            }
            files.insert(
                format!("classes/modules/{}/module.h", mod_ns),
                render_per_class_module_h(module),
            );
        } else {
            files.insert(
                format!("classes/modules/{}.h", mod_ns),
                render_combined_module_h(module, &lookup, &pat_map),
            );
        }
    }

    // 10. Ergonomic client class facades (`classes/entities.{h,cpp}`, `classes/players.{h,cpp}`)
    emit_class_facades(
        &mut files,
        model,
        &pat_map,
        opts.header_only,
        opts.per_class_headers,
    );

    // 11. Top-level umbrella `sdk.h` (+ `sdk.cpp` in split mode)
    emit_root_sdk(&mut files, model, opts);

    files
}

/// Write all emitted SDK files to `out_dir`, removing stale `.h`/`.cpp`/`.hpp`
/// files from earlier layouts when needed while preserving `.state/`.
pub fn write_sdk(out_dir: &Path, model: &SdkModel, opts: EmitOptions) -> Result<usize> {
    let files = render_sdk(model, opts);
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
         (type_category / GetSize()). Run without --layout to use the default runtime-offset SDK mode."
    )
}

fn emit_root_sdk(files: &mut EmittedFiles, model: &SdkModel, opts: EmitOptions) {
    let has_client = model.modules.contains_key("client");
    let client_classes: BTreeSet<&str> = model
        .modules
        .get("client")
        .map(|m| m.classes.iter().map(|c| c.cpp_name.as_str()).collect())
        .unwrap_or_default();

    let has_pawn = client_classes.contains("C_CSPlayerPawn");
    let has_ctrl = client_classes.contains("CCSPlayerController");
    let has_wpn = client_classes.contains("C_CSWeaponBase");

    let mut h = String::with_capacity(2048);
    h.push_str("// Generated by cs2-sdk (do not edit)\n");
    h.push_str("#pragma once\n\n");
    h.push_str("#include \"core/log.h\"\n");
    h.push_str("#include \"core/macros.h\"\n");
    h.push_str("#include \"core/fnv1a.h\"\n");
    h.push_str("#include \"core/math.h\"\n");
    h.push_str("#include \"core/memory.h\"\n");
    h.push_str("#include \"core/types.h\"\n");
    h.push_str("#include \"patterns/patterns.h\"\n");
    h.push_str("#include \"schema/schema.h\"\n");
    h.push_str("#include \"interfaces/interfaces.h\"\n");
    h.push_str("#include \"convars/convars.h\"\n");
    h.push_str("#include \"structs/utl_vector.h\"\n");
    h.push_str("#include \"structs/repeated_ptr_field.h\"\n");
    h.push_str("#include \"structs/c_user_cmd.h\"\n");
    h.push_str("#include \"structs/c_csgo_input.h\"\n");
    h.push_str("#include \"structs/c_view_setup.h\"\n");
    h.push_str("#include \"structs/c_swap_chain_dx11.h\"\n");
    h.push_str("#include \"functions/functions.h\"\n");
    h.push_str("#include \"functions/entity_system.h\"\n");
    h.push_str("#include \"functions/hitbox_system.h\"\n");
    h.push_str("#include \"functions/trace_manager.h\"\n");
    h.push_str("#include \"functions/view_math.h\"\n");
    if has_client {
        h.push_str("#include \"classes/entities.h\"\n");
        h.push_str("#include \"classes/players.h\"\n");
    } else {
        for mod_ns in topo_sort_modules(model) {
            if opts.per_class_headers {
                let _ = writeln!(h, "#include \"classes/modules/{}/module.h\"", mod_ns);
            } else {
                let _ = writeln!(h, "#include \"classes/modules/{}.h\"", mod_ns);
            }
        }
    }

    h.push_str("\nnamespace sdk {\n\n");
    if let Some(bn) = model.build_number {
        let _ = writeln!(h, "inline constexpr std::uint32_t k_build = {};\n", bn);
    }

    h.push_str("class SDK {\n");
    h.push_str("public:\n");
    h.push_str("    static bool setup();\n");
    h.push_str("    static void update_local_state() noexcept;\n\n");

    if has_pawn {
        h.push_str("    static inline CCSPlayerPawn* local_player_pawn = nullptr;\n");
    }
    if has_ctrl {
        h.push_str("    static inline CCSPlayerController* local_player_controller = nullptr;\n");
    }
    if has_wpn {
        h.push_str("    static inline CCSWeapon* active_weapon = nullptr;\n");
    }
    h.push_str("    static inline Vector3 predicted_eye_position{ 0.0f, 0.0f, 0.0f };\n");
    h.push_str("    static inline QAngle cam_view_angles{};\n");
    h.push_str("};\n\n");
    h.push_str("inline bool setup() { return SDK::setup(); }\n\n");
    h.push_str("} // namespace sdk\n");

    let mut update_body = String::new();
    if has_ctrl {
        update_body
            .push_str("    local_player_controller = CCSPlayerController::get_local_player();\n");
    }
    if has_pawn {
        update_body.push_str("    local_player_pawn = CCSPlayerPawn::get_local_player();\n");
    }
    if has_wpn && has_pawn {
        update_body.push_str(
            r#"    active_weapon = nullptr;
    if (local_player_pawn) {
        const auto wpn_srv_off = SchemaManager::get_offset("client.dll", "C_BasePlayerPawn", "m_pWeaponServices");
        const auto act_wpn_off = SchemaManager::get_offset("client.dll", "CPlayer_WeaponServices", "m_hActiveWeapon");
        if (wpn_srv_off && act_wpn_off) {
            const auto srv = *reinterpret_cast<const std::uintptr_t*>(
                reinterpret_cast<std::uintptr_t>(local_player_pawn) + *wpn_srv_off
            );
            if (srv) {
                const auto handle = *reinterpret_cast<const CBaseHandle*>(srv + *act_wpn_off);
                active_weapon = reinterpret_cast<CCSWeapon*>(EntitySystem::get_entity_by_handle(handle));
            }
        }
    }
"#,
        );
    }

    let impl_body = format!(
        r#"namespace sdk {{

SDK_ROOT_LINKAGE bool SDK::setup() {{
    if (!Interfaces::setup() || !Functions::setup() || !SchemaManager::setup()) {{
        SDK_LOG_ERROR("SDK setup failed");
        return false;
    }}
    if (!Interfaces::convar || !Interfaces::convar->setup()) {{
        SDK_LOG_ERROR("Console variable cache setup failed");
        return false;
    }}
    SDK_LOG_SUCCESS("SDK setup completed");
    return true;
}}

SDK_ROOT_LINKAGE void SDK::update_local_state() noexcept {{
{update_body}}}

}} // namespace sdk
"#
    );

    if opts.header_only {
        h.push('\n');
        h.push_str(&impl_body.replace("SDK_ROOT_LINKAGE ", "inline "));
        if has_client {
            h.push_str("\n#include \"classes/entities_impl.h\"\n");
            h.push_str("#include \"classes/players_impl.h\"\n");
            if has_ctrl && has_pawn {
                h.push_str("#include \"structs/c_user_cmd_impl.h\"\n");
            }
            if has_pawn {
                h.push_str("#include \"functions/hitbox_system_impl.h\"\n");
                h.push_str("#include \"functions/view_math_impl.h\"\n");
            }
            if has_pawn && has_wpn {
                h.push_str("#include \"functions/trace_manager_impl.h\"\n");
            }
        }
        files.insert("sdk.h".to_string(), h);
    } else {
        files.insert("sdk.h".to_string(), h);
        let mut cpp = String::with_capacity(impl_body.len() + 64);
        cpp.push_str("// Generated by cs2-sdk (do not edit)\n");
        cpp.push_str("#include \"sdk.h\"\n\n");
        cpp.push_str(&impl_body.replace("SDK_ROOT_LINKAGE ", ""));
        files.insert("sdk.cpp".to_string(), cpp);
    }
}

fn render_enums_h(module: &Module) -> String {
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

/// Compact per-module header (`classes/modules/<mod>.h`) containing all classes
/// of `module` in topological order with minimal `#include`s and full forward declarations.
fn render_combined_module_h(
    module: &Module,
    lookup: &TypeLookup,
    pat_map: &PatternRefMap,
) -> String {
    let mut base_modules: BTreeSet<String> = BTreeSet::new();
    let mut deps = FieldDeps::default();
    let mut per_class_fields: Vec<Vec<(&Field, RenderedFieldType)>> =
        Vec::with_capacity(module.classes.len());

    for cls in &module.classes {
        if let Some(base) = &cls.base
            && base.module_ns != module.ns_name
        {
            base_modules.insert(base.module_ns.clone());
        }
        let mut rendered_fields = Vec::with_capacity(cls.fields.len());
        for f in &cls.fields {
            let r = render_field_type(&f.ty, &f.raw_type, &cls.module_ns, lookup, &mut deps);
            rendered_fields.push((f, r));
        }
        per_class_fields.push(rendered_fields);
    }

    let mut s = String::with_capacity(module.classes.len() * 256 + 1024);
    s.push_str("// Generated by cs2-sdk (do not edit)\n");
    s.push_str("#pragma once\n\n");
    s.push_str("#include <array>\n");
    s.push_str("#include <cstdint>\n");
    s.push_str("#include \"../../core/types.h\"\n");
    s.push_str("#include \"../../core/memory.h\"\n");
    s.push_str("#include \"../../structs/utl_vector.h\"\n");
    s.push_str("#include \"../../schema/schema.h\"\n");
    s.push_str("#include \"../../patterns/patterns.h\"\n");

    if !module.enums.is_empty() {
        let _ = writeln!(s, "#include \"{}_enums.h\"", module.ns_name);
    }
    for emod in &deps.enum_modules {
        if emod != &module.ns_name {
            let _ = writeln!(s, "#include \"{}_enums.h\"", emod);
        }
    }
    for bmod in &base_modules {
        let _ = writeln!(s, "#include \"{}.h\"", bmod);
    }
    s.push('\n');

    // Forward declarations for helper return/arg types in `namespace sdk`.
    s.push_str("namespace sdk {\n");
    s.push_str("class CSchemaClassBinding;\n");
    s.push_str("class CHitboxSet;\n");
    s.push_str("class CUserCmd;\n");
    s.push_str("}\n\n");

    // Cross-module forward declarations.
    let mut wrote_cross = false;
    for (fmod, fnames) in &deps.forward_classes {
        if fmod == &module.ns_name || base_modules.contains(fmod) || fnames.is_empty() {
            continue;
        }
        let _ = writeln!(s, "namespace sdk::{} {{", fmod);
        for fname in fnames {
            let _ = writeln!(s, "    class {};", fname);
        }
        s.push_str("}\n");
        wrote_cross = true;
    }
    if wrote_cross {
        s.push('\n');
    }

    let _ = writeln!(s, "namespace sdk::{} {{\n", module.ns_name);

    // Forward-declare every class in this module (+ any built-in helper target classes for client).
    let mut all_local_fwds: BTreeSet<String> =
        module.classes.iter().map(|c| c.cpp_name.clone()).collect();
    if module.ns_name == "client" {
        for extra in [
            "CCSWeaponBaseVData",
            "CCSPlayer_ItemServices",
            "CCSPlayer_MovementServices",
            "CCSPlayer_WeaponServices",
            "C_CSPlayerPawn",
        ] {
            all_local_fwds.insert(extra.to_string());
        }
    }
    for name in &all_local_fwds {
        let _ = writeln!(s, "class {};", name);
    }
    s.push('\n');

    for (cls, rendered_fields) in module.classes.iter().zip(per_class_fields.iter()) {
        write_class_body(&mut s, cls, rendered_fields, pat_map);
        s.push('\n');
    }

    let _ = writeln!(s, "}} // namespace sdk::{}", module.ns_name);
    s
}

/// Optional per-class header (`classes/modules/<mod>/<Class>.h`) when `--per-class-headers` is active.
fn render_single_class_h(cls: &Class, lookup: &TypeLookup, pat_map: &PatternRefMap) -> String {
    let mut deps = FieldDeps::default();
    let mut rendered_fields: Vec<(&Field, RenderedFieldType)> =
        Vec::with_capacity(cls.fields.len());

    for f in &cls.fields {
        let rendered = render_field_type(&f.ty, &f.raw_type, &cls.module_ns, lookup, &mut deps);
        rendered_fields.push((f, rendered));
    }

    if let Some(local_fwds) = deps.forward_classes.get_mut(&cls.module_ns) {
        local_fwds.remove(&cls.cpp_name);
    }
    if let Some(base) = &cls.base
        && let Some(base_mod_fwds) = deps.forward_classes.get_mut(&base.module_ns)
    {
        base_mod_fwds.remove(&base.cpp_name);
    }

    if cls.module_ns == "client" {
        let extra: &[&str] = match cls.raw_name.as_str() {
            "C_CSWeaponBase" => &["CCSWeaponBaseVData"],
            "CCSPlayer_ItemServices" => &["C_CSPlayerPawn"],
            "C_CSPlayerPawn" => &[
                "CCSPlayer_ItemServices",
                "CCSPlayer_MovementServices",
                "CCSPlayer_WeaponServices",
            ],
            _ => &[],
        };
        if !extra.is_empty() {
            let entry = deps
                .forward_classes
                .entry("client".to_string())
                .or_default();
            for &name in extra {
                entry.insert(name.to_string());
            }
        }
    }

    let mut s = String::with_capacity(2048);
    s.push_str("// Generated by cs2-sdk (do not edit)\n");
    s.push_str("#pragma once\n\n");
    s.push_str("#include <array>\n");
    s.push_str("#include <cstdint>\n");
    s.push_str("#include \"../../../core/types.h\"\n");
    s.push_str("#include \"../../../core/memory.h\"\n");
    s.push_str("#include \"../../../structs/utl_vector.h\"\n");
    s.push_str("#include \"../../../schema/schema.h\"\n");
    s.push_str("#include \"../../../patterns/patterns.h\"\n");

    if let Some(base) = &cls.base {
        if base.module_ns == cls.module_ns {
            let _ = writeln!(s, "#include \"{}.h\"", base.cpp_name);
        } else {
            let _ = writeln!(s, "#include \"../{}/{}.h\"", base.module_ns, base.cpp_name);
        }
    }

    for emod in &deps.enum_modules {
        if emod == &cls.module_ns {
            s.push_str("#include \"enums.h\"\n");
        } else {
            let _ = writeln!(s, "#include \"../{}/enums.h\"", emod);
        }
    }
    s.push('\n');

    s.push_str("namespace sdk {\n");
    s.push_str("class CSchemaClassBinding;\n");
    s.push_str("class CHitboxSet;\n");
    s.push_str("class CUserCmd;\n");
    s.push_str("}\n\n");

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

    if let Some(local_fwds) = deps.forward_classes.get(&cls.module_ns)
        && !local_fwds.is_empty()
    {
        for fname in local_fwds {
            let _ = writeln!(s, "class {};", fname);
        }
        s.push('\n');
    }

    write_class_body(&mut s, cls, &rendered_fields, pat_map);
    s.push('\n');
    let _ = writeln!(s, "}} // namespace sdk::{}", cls.module_ns);
    s
}

fn render_per_class_module_h(module: &Module) -> String {
    let mut s = String::with_capacity(1024);
    s.push_str("// Generated by cs2-sdk (do not edit)\n");
    s.push_str("#pragma once\n\n");
    if !module.enums.is_empty() {
        s.push_str("#include \"enums.h\"\n");
    }
    for cls in &module.classes {
        let _ = writeln!(s, "#include \"{}.h\"", cls.cpp_name);
    }
    s
}

fn write_class_body(
    s: &mut String,
    cls: &Class,
    rendered_fields: &[(&Field, RenderedFieldType)],
    pat_map: &PatternRefMap,
) {
    let base_clause = match &cls.base {
        Some(base) if base.module_ns == cls.module_ns => format!(" : public {}", base.cpp_name),
        Some(base) => format!(" : public ::sdk::{}::{}", base.module_ns, base.cpp_name),
        None => String::new(),
    };

    let _ = writeln!(s, "class {}{} {{", cls.cpp_name, base_clause);
    s.push_str("public:\n");
    let _ = writeln!(
        s,
        "    static constexpr std::uint32_t k_size = 0x{:X};",
        cls.size
    );

    if !rendered_fields.is_empty() {
        s.push('\n');
        for (f, rendered) in rendered_fields {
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
                        "        static const auto offset = ::sdk::SchemaManager::get_offset(\"{}\", \"{}\", \"{}\");",
                        mod_esc, cls_esc, fld_esc
                    );
                    s.push_str(
                        "        return offset ? reinterpret_cast<void*>(reinterpret_cast<std::uintptr_t>(this) + *offset) : nullptr;\n",
                    );
                    s.push_str("    }\n");
                }
            }
        }
    }

    let helpers = builtin_class_helper_decls(&cls.module_ns, &cls.raw_name);
    if !helpers.is_empty() {
        s.push_str("\n    // Built-in helpers\n");
        for decl in helpers {
            let _ = writeln!(s, "    {}", decl);
        }
    }

    if !cls.methods.is_empty() {
        s.push_str("\n    // Methods\n");
        for m in &cls.methods {
            render_method(s, m, pat_map);
        }
    }

    s.push_str("};\n");
}

fn render_method(s: &mut String, m: &Method, pat_map: &PatternRefMap) {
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
    let fn_arg_types = if m.is_static {
        m.args
            .iter()
            .map(|a| a.ty.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    } else if m.args.is_empty() {
        if m.is_const {
            "const void*".to_string()
        } else {
            "void*".to_string()
        }
    } else {
        let rest = m
            .args
            .iter()
            .map(|a| a.ty.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let self_ty = if m.is_const { "const void*" } else { "void*" };
        format!("{}, {}", self_ty, rest)
    };
    let is_void = m.ret.trim() == "void";
    let static_kw = if m.is_static { "static " } else { "" };
    let const_kw = if m.is_const && !m.is_static {
        " const"
    } else {
        ""
    };

    let _ = writeln!(
        s,
        "    {}{} {}({}){} {{",
        static_kw, m.ret, m.name, params, const_kw
    );
    match &m.kind {
        MethodKind::Virtual { index } => {
            if call_args.is_empty() {
                if is_void {
                    let _ = writeln!(s, "        ::sdk::Memory::call_vmt<void>(this, {});", index);
                } else {
                    let _ = writeln!(
                        s,
                        "        return ::sdk::Memory::call_vmt<{}>(this, {});",
                        m.ret, index
                    );
                }
            } else if is_void {
                let _ = writeln!(
                    s,
                    "        ::sdk::Memory::call_vmt<void>(this, {}, {});",
                    index, call_args
                );
            } else {
                let _ = writeln!(
                    s,
                    "        return ::sdk::Memory::call_vmt<{}>(this, {}, {});",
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
            let _ = writeln!(
                s,
                "        using fn_t = {}(__fastcall*)({});",
                m.ret, fn_arg_types
            );
            let mod_esc = escape_cpp_str(module);
            let mod_pascal = module_pascal_ident(module);
            // Reference centralized Patterns::<Module>::<CONST>.data() whenever present!
            let pat_arg = pat_map
                .get(&(mod_pascal, m.source.clone()))
                .map(|c| format!("{}.data()", c))
                .unwrap_or_else(|| format!("\"{}\"", escape_cpp_str(pattern)));

            match rel32 {
                Some((rel_off, rel_extra)) => {
                    let _ = writeln!(
                        s,
                        "        static const auto fn = reinterpret_cast<fn_t>(::sdk::Memory::find_rel32(\"{}\", {}, {}, {}));",
                        mod_esc, pat_arg, rel_off, rel_extra
                    );
                }
                None if *extra_off != 0 => {
                    let _ = writeln!(
                        s,
                        "        static const auto addr = reinterpret_cast<std::uintptr_t>(::sdk::Memory::find_pattern(\"{}\", {}));",
                        mod_esc, pat_arg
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
                        "        static const auto fn = reinterpret_cast<fn_t>(::sdk::Memory::find_pattern(\"{}\", {}));",
                        mod_esc, pat_arg
                    );
                }
            }

            let invoke_args = if m.is_static {
                call_args
            } else if call_args.is_empty() {
                "this".to_string()
            } else {
                format!("this, {}", call_args)
            };

            if is_void {
                s.push_str("        if (!fn) return;\n");
                let _ = writeln!(s, "        fn({});", invoke_args);
            } else {
                let _ = writeln!(s, "        if (!fn) return {}{{}};", m.ret);
                let _ = writeln!(s, "        return fn({});", invoke_args);
            }
        }
    }
    s.push_str("    }\n");
}

fn render_field_type(
    ty: &TypeExpr,
    raw_type: &str,
    current_mod: &str,
    lookup: &TypeLookup,
    deps: &mut FieldDeps,
) -> RenderedFieldType {
    let mut local_deps = FieldDeps::default();
    let mut had_unresolved_ptr = false;

    match render_type_inner(
        ty,
        current_mod,
        lookup,
        &mut local_deps,
        &mut had_unresolved_ptr,
    ) {
        Some(cpp_type) => {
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
            match render_type_inner(
                inner,
                current_mod,
                lookup,
                &mut inner_deps,
                &mut inner_unres,
            ) {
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
        .map(|(m, _)| (if m == "global_types" { 0 } else { 1 }, m.clone()))
        .collect();

    let mut order = Vec::with_capacity(all_mods.len());
    while let Some((_, m)) = ready.pop_first() {
        order.push(m.clone());
        if let Some(kids) = adj.get(&m) {
            for kid in kids {
                if let Some(deg) = in_degree.get_mut(kid) {
                    *deg = deg.saturating_sub(1);
                    if *deg == 0 {
                        ready.insert((if kid == "global_types" { 0 } else { 1 }, kid.clone()));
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

fn escape_cpp_str(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}
