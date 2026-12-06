//! Emitters for `classes/entities.{h,cpp}`, `classes/players.{h,cpp}`, and
//! built-in ergonomic helper methods attached to key `client.dll` schema classes.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

use super::model::SdkModel;
use super::schema_emit::{PatternRefMap, pattern_data_expr};

/// Built-in helper method declarations injected into key `client` schema classes.
/// Returned lines are indented inside the class body.
pub fn builtin_class_helper_decls(module_ns: &str, class_raw: &str) -> &'static [&'static str] {
    if module_ns != "client" {
        return &[];
    }
    match class_raw {
        "CEntityInstance" => &[
            "template <typename T> T* as() noexcept { return static_cast<T*>(this); }",
            "template <typename T> const T* as() const noexcept { return static_cast<const T*>(this); }",
            "::sdk::CSchemaClassBinding* get_schema_class_binding();",
            "bool is_entity_player_controller();",
            "bool is_entity_player();",
        ],
        "C_BaseEntity" => &[
            "template <typename T> T* as() noexcept { return static_cast<T*>(this); }",
            "template <typename T> const T* as() const noexcept { return static_cast<const T*>(this); }",
            "::sdk::CSchemaClassBinding* get_schema_class_binding();",
            "bool is_entity_player_controller();",
            "bool is_entity_player();",
            "bool is_entity_alive();",
            "::sdk::Vector3 get_eye_position();",
            "::sdk::Vector3 get_shoot_position(float tick_fraction = 0.0f);",
            "bool compute_hitbox_surrounding_box(::sdk::Vector3* mins, ::sdk::Vector3* maxs);",
        ],
        "C_CSWeaponBase" => &[
            "CCSWeaponBaseVData* get_weapon_data();",
            "bool can_fire();",
        ],
        "CCSPlayer_ItemServices" => &[
            "bool has_player_armor(int hit_group, const C_CSPlayerPawn* pawn = nullptr);",
        ],
        "CPlayer_MovementServices" => &[
            "float get_duck_amount();",
        ],
        "CCSPlayerController" => &[
            "static CCSPlayerController* get_local_player();",
            "std::uint32_t set_tick_base(std::uint32_t tick_base);",
        ],
        "C_CSPlayerPawn" => &[
            "static C_CSPlayerPawn* get_local_player();",
            "float get_interpolation_timing(int a, int b);",
            "::sdk::CHitboxSet* get_hitbox_set(int index = 0);",
            "int hitbox_to_world_transform(::sdk::CHitboxSet* hitbox_set, ::sdk::Transform* transform, int max_transforms);",
            "CCSPlayer_ItemServices* get_cs_item_services();",
            "CCSPlayer_MovementServices* get_cs_movement_services();",
            "CCSPlayer_WeaponServices* get_cs_weapon_services();",
        ],
        _ => &[],
    }
}

/// Method names reserved by built-in helpers so field accessors never collide with them.
pub fn builtin_reserved_method_names(module_ns: &str, class_raw: &str) -> &'static [&'static str] {
    if module_ns != "client" {
        return &[];
    }
    match class_raw {
        "CEntityInstance" => &[
            "as",
            "get_schema_class_binding",
            "is_entity_player_controller",
            "is_entity_player",
        ],
        "C_BaseEntity" => &[
            "as",
            "get_schema_class_binding",
            "is_entity_player_controller",
            "is_entity_player",
            "is_entity_alive",
            "get_eye_position",
            "get_shoot_position",
            "compute_hitbox_surrounding_box",
        ],
        "C_CSWeaponBase" => &["get_weapon_data", "can_fire"],
        "CCSPlayer_ItemServices" => &["has_player_armor"],
        "CPlayer_MovementServices" => &["get_duck_amount"],
        "CCSPlayerController" => &["get_local_player", "set_tick_base"],
        "C_CSPlayerPawn" => &[
            "get_local_player",
            "get_interpolation_timing",
            "get_hitbox_set",
            "hitbox_to_world_transform",
            "get_cs_item_services",
            "get_cs_movement_services",
            "get_cs_weapon_services",
        ],
        _ => &[],
    }
}

/// Emit `classes/entities.{h,cpp}` and `classes/players.{h,cpp}` (or `*_impl.h` in header-only mode).
pub fn emit_class_facades(
    files: &mut BTreeMap<String, String>,
    model: &SdkModel,
    pat_map: &PatternRefMap,
    header_only: bool,
    per_class_headers: bool,
) {
    let client_classes: BTreeSet<&str> = model
        .modules
        .get("client")
        .map(|m| m.classes.iter().map(|c| c.cpp_name.as_str()).collect())
        .unwrap_or_default();

    let client_include = if model.modules.contains_key("client") {
        if per_class_headers {
            Some("#include \"modules/client/module.h\"")
        } else {
            Some("#include \"modules/client.h\"")
        }
    } else {
        None
    };

    // --- classes/entities.h -------------------------------------------------
    let mut ent_h = String::with_capacity(2048);
    ent_h.push_str("// Generated by cs2-sdk (do not edit)\n");
    ent_h.push_str("#pragma once\n\n");
    ent_h.push_str("#include \"../core/types.h\"\n");
    ent_h.push_str("#include \"../structs/utl_vector.h\"\n");
    ent_h.push_str("#include \"../schema/schema.h\"\n");
    if let Some(inc) = client_include {
        let _ = writeln!(ent_h, "{}", inc);
    }
    ent_h.push_str("\nnamespace sdk {\n\n");

    let entity_aliases: &[(&str, &str)] = &[
        ("CEntityInstance", "CEntityInstance"),
        ("CBaseEntity", "C_BaseEntity"),
        ("CBaseModelEntity", "C_BaseModelEntity"),
        ("CBasePlayerPawn", "C_BasePlayerPawn"),
        ("CGameSceneNode", "CGameSceneNode"),
        ("CSkeletonInstance", "CSkeletonInstance"),
        ("CModelState", "CModelState"),
        ("CCollisionProperty", "CCollisionProperty"),
        ("CCSWeapon", "C_CSWeaponBase"),
        ("CCSWeaponGun", "C_CSWeaponBaseGun"),
        ("CCSWeaponBaseVData", "CCSWeaponBaseVData"),
        ("CC4", "C_C4"),
        ("CPlayerWeaponServices", "CPlayer_WeaponServices"),
        ("CPlayerItemServices", "CCSPlayer_ItemServices"),
        ("CPlayerMovementServices", "CPlayer_MovementServices"),
    ];
    for &(alias, raw) in entity_aliases {
        if client_classes.contains(raw) {
            let _ = writeln!(ent_h, "using {} = ::sdk::client::{};", alias, raw);
        }
    }
    ent_h.push_str("\n} // namespace sdk\n");
    files.insert("classes/entities.h".to_string(), ent_h);

    // --- classes/players.h --------------------------------------------------
    let mut ply_h = String::with_capacity(1024);
    ply_h.push_str("// Generated by cs2-sdk (do not edit)\n");
    ply_h.push_str("#pragma once\n\n");
    ply_h.push_str("#include \"entities.h\"\n\n");
    ply_h.push_str("namespace sdk {\n\n");
    let player_aliases: &[(&str, &str)] = &[
        ("CCSPlayerController", "CCSPlayerController"),
        ("CCSPlayerPawn", "C_CSPlayerPawn"),
        (
            "CCSPlayerControllerInGameMoneyServices",
            "CCSPlayerController_InGameMoneyServices",
        ),
    ];
    for &(alias, raw) in player_aliases {
        if client_classes.contains(raw) {
            let _ = writeln!(ply_h, "using {} = ::sdk::client::{};", alias, raw);
        }
    }
    ply_h.push_str("\n} // namespace sdk\n");
    files.insert("classes/players.h".to_string(), ply_h);

    // --- Implementations for entity & player built-in helpers ---------------
    let ent_impl = render_entities_impl(&client_classes, pat_map);
    let ply_impl = render_players_impl(&client_classes, pat_map);

    if header_only {
        let mut h = String::with_capacity(ent_impl.len() + 256);
        h.push_str("// Generated by cs2-sdk (do not edit)\n#pragma once\n\n");
        h.push_str("#include \"entities.h\"\n#include \"players.h\"\n");
        h.push_str("#include \"../core/fnv1a.h\"\n#include \"../core/memory.h\"\n");
        h.push_str("#include \"../interfaces/schema_system.h\"\n#include \"../functions/hitbox_system.h\"\n");
        h.push_str("#include \"../patterns/patterns.h\"\n\n");
        h.push_str(&ent_impl.replace("CLS_LINKAGE ", "inline "));
        files.insert("classes/entities_impl.h".to_string(), h);

        let mut ph = String::with_capacity(ply_impl.len() + 256);
        ph.push_str("// Generated by cs2-sdk (do not edit)\n#pragma once\n\n");
        ph.push_str("#include \"players.h\"\n#include \"../core/memory.h\"\n");
        ph.push_str("#include \"../functions/entity_system.h\"\n#include \"../functions/hitbox_system.h\"\n");
        ph.push_str("#include \"../patterns/patterns.h\"\n\n");
        ph.push_str(&ply_impl.replace("CLS_LINKAGE ", "inline "));
        files.insert("classes/players_impl.h".to_string(), ph);
    } else {
        let mut cpp = String::with_capacity(ent_impl.len() + 256);
        cpp.push_str("// Generated by cs2-sdk (do not edit)\n");
        cpp.push_str("#include \"entities.h\"\n#include \"players.h\"\n");
        cpp.push_str("#include \"../sdk.h\"\n#include \"../core/fnv1a.h\"\n#include \"../core/memory.h\"\n");
        cpp.push_str("#include \"../interfaces/schema_system.h\"\n#include \"../functions/hitbox_system.h\"\n");
        cpp.push_str("#include \"../patterns/patterns.h\"\n\n");
        cpp.push_str(&ent_impl.replace("CLS_LINKAGE ", ""));
        files.insert("classes/entities.cpp".to_string(), cpp);

        let mut pcpp = String::with_capacity(ply_impl.len() + 256);
        pcpp.push_str("// Generated by cs2-sdk (do not edit)\n");
        pcpp.push_str("#include \"players.h\"\n#include \"../core/memory.h\"\n");
        pcpp.push_str("#include \"../functions/entity_system.h\"\n#include \"../functions/hitbox_system.h\"\n");
        pcpp.push_str("#include \"../patterns/patterns.h\"\n\n");
        pcpp.push_str(&ply_impl.replace("CLS_LINKAGE ", ""));
        files.insert("classes/players.cpp".to_string(), pcpp);
    }
}

fn render_entities_impl(client_classes: &BTreeSet<&str>, pat_map: &PatternRefMap) -> String {
    let mut s = String::with_capacity(4096);
    s.push_str("namespace sdk::client {\n\n");

    let shoot_pos_pat = pattern_data_expr(
        pat_map,
        "Client",
        &[
            "C_BaseEntity_CalculateShootPosition",
            "C_CSPlayerPawn_GetInterpolatedShootPosition",
        ],
    );
    let wpn_vdata_pat = pattern_data_expr(
        pat_map,
        "Client",
        &["C_CSWeaponBase_WeaponVDataOffset", "WeaponVDataOffset"],
    );
    let compute_bbox_pat = pattern_data_expr(
        pat_map,
        "Client",
        &[
            "C_BaseEntity_ComputeHitboxSurroundingBox",
            "ComputeHitboxSurroundingBox",
        ],
    );

    if client_classes.contains("CEntityInstance") {
        s.push_str(
            r#"CLS_LINKAGE ::sdk::CSchemaClassBinding* CEntityInstance::get_schema_class_binding() {
    ::sdk::CSchemaClassBinding* p_binding = nullptr;
    ::sdk::Memory::call_vmt<void>(this, 47, &p_binding);
    return p_binding;
}

CLS_LINKAGE bool CEntityInstance::is_entity_player_controller() {
    const auto* binding = this->get_schema_class_binding();
    return binding && binding->sz_name && ::sdk::FNV1A::Hash(binding->sz_name) == ::sdk::FNV1A::Hash("CCSPlayerController");
}

CLS_LINKAGE bool CEntityInstance::is_entity_player() {
    const auto* binding = this->get_schema_class_binding();
    return binding && binding->sz_name && ::sdk::FNV1A::Hash(binding->sz_name) == ::sdk::FNV1A::Hash("C_CSPlayerPawn");
}

"#,
        );
    }

    if client_classes.contains("C_BaseEntity") {
        let compute_bbox_body = match compute_bbox_pat.as_deref() {
            Some(expr) => format!(
                r#"    if (!mins || !maxs) return false;
    using ComputeHitboxBBoxFn = bool(__fastcall*)(C_BaseEntity*, ::sdk::Vector3*, ::sdk::Vector3*);
    static const auto fn = reinterpret_cast<ComputeHitboxBBoxFn>(
        ::sdk::Memory::find_pattern("client.dll", {expr})
    );
    return fn ? fn(this, mins, maxs) : false;"#
            ),
            None => "    (void)mins; (void)maxs;\n    return false;".to_string(),
        };

        let shoot_body = match shoot_pos_pat.as_deref() {
            Some(expr) => format!(
                r#"    auto* local_ctrl = ::sdk::EntitySystem::get_local_player();
    if (!local_ctrl) return {{}};
    const auto tick_off = ::sdk::SchemaManager::get_offset("client.dll", "CBasePlayerController", "m_nTickBase");
    if (!tick_off) return {{}};

    struct ShootInfo {{ int tick; float fraction; }};
    ShootInfo shoot_info{{
        *reinterpret_cast<const int*>(reinterpret_cast<std::uintptr_t>(local_ctrl) + *tick_off),
        tick_fraction
    }};

    using CalcShootPosFn = void*(__fastcall*)(::sdk::Vector3*, C_BaseEntity*, ShootInfo*, void*, void*);
    static const auto fn = reinterpret_cast<CalcShootPosFn>(
        ::sdk::Memory::find_pattern("client.dll", {expr})
    );
    ::sdk::Vector3 shoot_pos{{0.0f, 0.0f, 0.0f}};
    if (fn) fn(&shoot_pos, this, &shoot_info, nullptr, nullptr);
    return shoot_pos;"#
            ),
            None => "    (void)tick_fraction;\n    return get_eye_position();".to_string(),
        };

        let _ = write!(
            s,
            r#"CLS_LINKAGE ::sdk::CSchemaClassBinding* C_BaseEntity::get_schema_class_binding() {{
    ::sdk::CSchemaClassBinding* p_binding = nullptr;
    ::sdk::Memory::call_vmt<void>(this, 47, &p_binding);
    return p_binding;
}}

CLS_LINKAGE bool C_BaseEntity::is_entity_player_controller() {{
    const auto* binding = this->get_schema_class_binding();
    return binding && binding->sz_name && ::sdk::FNV1A::Hash(binding->sz_name) == ::sdk::FNV1A::Hash("CCSPlayerController");
}}

CLS_LINKAGE bool C_BaseEntity::is_entity_player() {{
    const auto* binding = this->get_schema_class_binding();
    return binding && binding->sz_name && ::sdk::FNV1A::Hash(binding->sz_name) == ::sdk::FNV1A::Hash("C_CSPlayerPawn");
}}

CLS_LINKAGE bool C_BaseEntity::is_entity_alive() {{
    const auto off = ::sdk::SchemaManager::get_offset("client.dll", "C_BaseEntity", "m_iHealth");
    return off && *reinterpret_cast<const int*>(reinterpret_cast<std::uintptr_t>(this) + *off) > 0;
}}

CLS_LINKAGE ::sdk::Vector3 C_BaseEntity::get_eye_position() {{
    const auto view_off = ::sdk::SchemaManager::get_offset("client.dll", "C_BaseModelEntity", "m_vecViewOffset");
    const auto node_off = ::sdk::SchemaManager::get_offset("client.dll", "C_BaseEntity", "m_pGameSceneNode");
    const auto orig_off = ::sdk::SchemaManager::get_offset("client.dll", "CGameSceneNode", "m_vecAbsOrigin");
    if (!view_off || !node_off || !orig_off) return {{}};
    const auto node = *reinterpret_cast<const std::uintptr_t*>(reinterpret_cast<std::uintptr_t>(this) + *node_off);
    if (!node) return {{}};
    const auto& view_offset = *reinterpret_cast<const ::sdk::Vector3*>(reinterpret_cast<std::uintptr_t>(this) + *view_off);
    const auto& abs_origin = *reinterpret_cast<const ::sdk::Vector3*>(node + *orig_off);
    return view_offset + abs_origin;
}}

CLS_LINKAGE ::sdk::Vector3 C_BaseEntity::get_shoot_position(float tick_fraction) {{
{shoot_body}
}}

CLS_LINKAGE bool C_BaseEntity::compute_hitbox_surrounding_box(::sdk::Vector3* mins, ::sdk::Vector3* maxs) {{
{compute_bbox_body}
}}

"#
        );
    }

    if client_classes.contains("CPlayer_MovementServices") {
        s.push_str(
            r#"CLS_LINKAGE float CPlayer_MovementServices::get_duck_amount() {
    static const auto offset = [] {
        auto off = ::sdk::SchemaManager::get_offset("client.dll", "CCSPlayer_MovementServices", "m_flDuckAmount");
        if (!off) off = ::sdk::SchemaManager::get_offset("client.dll", "CPlayer_MovementServices_Humanoid", "m_flDuckAmount");
        return off;
    }();
    return offset ? *reinterpret_cast<const float*>(reinterpret_cast<std::uintptr_t>(this) + *offset) : 0.0f;
}

"#,
        );
    }

    if client_classes.contains("C_CSWeaponBase") {
        let vdata_body = match wpn_vdata_pat.as_deref() {
            Some(expr) => format!(
                r#"    static const auto sig = reinterpret_cast<const std::uint8_t*>(
        ::sdk::Memory::find_pattern("client.dll", {expr})
    );
    if (!sig) return nullptr;
    static const auto offset = *reinterpret_cast<const std::uint32_t*>(sig + 3);
    return *reinterpret_cast<CCSWeaponBaseVData* const*>(reinterpret_cast<std::uintptr_t>(this) + offset);"#
            ),
            None => "    return nullptr;".to_string(),
        };

        let _ = write!(
            s,
            r#"CLS_LINKAGE CCSWeaponBaseVData* C_CSWeaponBase::get_weapon_data() {{
{vdata_body}
}}

CLS_LINKAGE bool C_CSWeaponBase::can_fire() {{
    auto* ctrl = ::sdk::EntitySystem::get_local_player();
    if (!ctrl) return false;
    auto* vdata = this->get_weapon_data();
    if (!vdata) return false;

    const auto reload_off = ::sdk::SchemaManager::get_offset("client.dll", "C_CSWeaponBase", "m_bInReload");
    const auto single_off = ::sdk::SchemaManager::get_offset("client.dll", "CCSWeaponBaseVData", "m_bReloadsSingleShells");
    const auto clip_off = ::sdk::SchemaManager::get_offset("client.dll", "C_BasePlayerWeapon", "m_iClip1");
    const auto next_off = ::sdk::SchemaManager::get_offset("client.dll", "C_BasePlayerWeapon", "m_nNextPrimaryAttackTick");
    const auto tick_off = ::sdk::SchemaManager::get_offset("client.dll", "CBasePlayerController", "m_nTickBase");
    if (!reload_off || !single_off || !clip_off || !next_off || !tick_off) return false;

    const bool in_reload = *reinterpret_cast<const bool*>(reinterpret_cast<std::uintptr_t>(this) + *reload_off);
    const bool single_shell = *reinterpret_cast<const bool*>(reinterpret_cast<std::uintptr_t>(vdata) + *single_off);
    if (in_reload && !single_shell) return false;

    const int clip = *reinterpret_cast<const int*>(reinterpret_cast<std::uintptr_t>(this) + *clip_off);
    if (clip <= 0) return false;

    const float server_time = static_cast<float>(
        *reinterpret_cast<const std::uint32_t*>(reinterpret_cast<std::uintptr_t>(ctrl) + *tick_off)
    ) * ::sdk::Math::kTickInterval;
    const float next_attack = static_cast<float>(
        *reinterpret_cast<const int*>(reinterpret_cast<std::uintptr_t>(this) + *next_off)
    ) * ::sdk::Math::kTickInterval;
    return server_time >= next_attack;
}}

"#
        );
    }

    if client_classes.contains("CCSPlayer_ItemServices") {
        s.push_str(
            r#"CLS_LINKAGE bool CCSPlayer_ItemServices::has_player_armor(int hit_group, const C_CSPlayerPawn* pawn) {
    switch (hit_group) {
    case ::sdk::HITGROUP_HEAD: {
        const auto off = ::sdk::SchemaManager::get_offset("client.dll", "CCSPlayer_ItemServices", "m_bHasHelmet");
        return off && *reinterpret_cast<const bool*>(reinterpret_cast<std::uintptr_t>(this) + *off);
    }
    case ::sdk::HITGROUP_GENERIC:
    case ::sdk::HITGROUP_CHEST:
    case ::sdk::HITGROUP_STOMACH:
    case ::sdk::HITGROUP_LEFTARM:
    case ::sdk::HITGROUP_RIGHTARM: {
        const auto* target = pawn ? pawn : ::sdk::EntitySystem::get_local_pawn();
        if (!target) return false;
        const auto off = ::sdk::SchemaManager::get_offset("client.dll", "C_CSPlayerPawn", "m_ArmorValue");
        return off && *reinterpret_cast<const int*>(reinterpret_cast<std::uintptr_t>(target) + *off) > 0;
    }
    default:
        return false;
    }
}

"#,
        );
    }

    s.push_str("} // namespace sdk::client\n");
    s
}

fn render_players_impl(client_classes: &BTreeSet<&str>, pat_map: &PatternRefMap) -> String {
    let mut s = String::with_capacity(4096);
    s.push_str("namespace sdk::client {\n\n");

    let local_ctrl_fn_pat = pattern_data_expr(
        pat_map,
        "Client",
        &[
            "GetLocalPlayerController",
            "CGameEntitySystem_GetLocalPlayerController",
        ],
    );
    let local_pawn_fn_pat = pattern_data_expr(pat_map, "Client", &["GetLocalPawn"]);
    let interp_pat = pattern_data_expr(
        pat_map,
        "Client",
        &["C_CSPlayerPawn_GetInterpolationTiming", "GetInterpolationTiming"],
    );
    let hitbox_set_pat =
        pattern_data_expr(pat_map, "Client", &["C_BaseEntity_GetHitBoxSet", "GetHitBoxSet"]);
    let hitbox_xform_pat = pattern_data_expr(
        pat_map,
        "Client",
        &[
            "C_CSPlayerPawn_HitboxToWorldTransform",
            "CSkeletonInstance_GetTransformsForHitboxList",
            "GetTransformsForHitboxList",
        ],
    );

    if client_classes.contains("CCSPlayerController") {
        let local_ctrl_body = match local_ctrl_fn_pat.as_deref() {
            Some(expr) => format!(
                r#"    using GetLocalPlayerFn = CCSPlayerController*(__fastcall*)(int);
    static const auto fn = reinterpret_cast<GetLocalPlayerFn>(
        ::sdk::Memory::find_pattern("client.dll", {expr})
    );
    if (fn) return fn(-1);
    return ::sdk::EntitySystem::get_local_player();"#
            ),
            None => "    return ::sdk::EntitySystem::get_local_player();".to_string(),
        };

        let _ = write!(
            s,
            r#"CLS_LINKAGE CCSPlayerController* CCSPlayerController::get_local_player() {{
{local_ctrl_body}
}}

CLS_LINKAGE std::uint32_t CCSPlayerController::set_tick_base(std::uint32_t tick_base) {{
    const auto offset = ::sdk::SchemaManager::get_offset("client.dll", "CBasePlayerController", "m_nTickBase");
    if (!offset) return 0;
    return *reinterpret_cast<std::uint32_t*>(reinterpret_cast<std::uintptr_t>(this) + *offset) = tick_base;
}}

"#
        );
    }

    if client_classes.contains("C_CSPlayerPawn") {
        let local_pawn_body = match local_pawn_fn_pat.as_deref() {
            Some(expr) => format!(
                r#"    using GetLocalPawnFn = C_CSPlayerPawn*(__fastcall*)(int);
    static const auto fn = reinterpret_cast<GetLocalPawnFn>(
        ::sdk::Memory::find_pattern("client.dll", {expr})
    );
    if (fn) return fn(-1);
    return ::sdk::EntitySystem::get_local_pawn();"#
            ),
            None => "    return ::sdk::EntitySystem::get_local_pawn();".to_string(),
        };

        let interp_body = match interp_pat.as_deref() {
            Some(expr) => format!(
                r#"    using GetInterpFn = float(__fastcall*)(C_CSPlayerPawn*, int, int);
    static const auto fn = reinterpret_cast<GetInterpFn>(
        ::sdk::Memory::find_pattern("client.dll", {expr})
    );
    return fn ? fn(this, a, b) : 0.0f;"#
            ),
            None => "    (void)a; (void)b;\n    return 0.0f;".to_string(),
        };

        let hitbox_set_body = match hitbox_set_pat.as_deref() {
            Some(expr) => format!(
                r#"    using GetHitboxSetFn = ::sdk::CHitboxSet*(__fastcall*)(C_CSPlayerPawn*, int);
    static const auto fn = reinterpret_cast<GetHitboxSetFn>(
        ::sdk::Memory::find_pattern("client.dll", {expr})
    );
    return fn ? fn(this, index) : nullptr;"#
            ),
            None => "    (void)index;\n    return nullptr;".to_string(),
        };

        let xform_body = match hitbox_xform_pat.as_deref() {
            Some(expr) => format!(
                r#"    if (!hitbox_set || !transform || max_transforms <= 0) return 0;
    using HitboxToWorldFn = int(__fastcall*)(C_CSPlayerPawn*, ::sdk::CHitboxSet*, ::sdk::Transform*, int);
    static const auto fn = reinterpret_cast<HitboxToWorldFn>(
        ::sdk::Memory::find_pattern("client.dll", {expr})
    );
    return fn ? fn(this, hitbox_set, transform, max_transforms) : 0;"#
            ),
            None => "    (void)hitbox_set; (void)transform; (void)max_transforms;\n    return 0;"
                .to_string(),
        };

        let _ = write!(
            s,
            r#"CLS_LINKAGE C_CSPlayerPawn* C_CSPlayerPawn::get_local_player() {{
{local_pawn_body}
}}

CLS_LINKAGE float C_CSPlayerPawn::get_interpolation_timing(int a, int b) {{
{interp_body}
}}

CLS_LINKAGE ::sdk::CHitboxSet* C_CSPlayerPawn::get_hitbox_set(int index) {{
{hitbox_set_body}
}}

CLS_LINKAGE int C_CSPlayerPawn::hitbox_to_world_transform(::sdk::CHitboxSet* hitbox_set, ::sdk::Transform* transform, int max_transforms) {{
{xform_body}
}}

CLS_LINKAGE CCSPlayer_ItemServices* C_CSPlayerPawn::get_cs_item_services() {{
    const auto off = ::sdk::SchemaManager::get_offset("client.dll", "C_BasePlayerPawn", "m_pItemServices");
    return off ? *reinterpret_cast<CCSPlayer_ItemServices* const*>(reinterpret_cast<std::uintptr_t>(this) + *off) : nullptr;
}}

CLS_LINKAGE CCSPlayer_MovementServices* C_CSPlayerPawn::get_cs_movement_services() {{
    const auto off = ::sdk::SchemaManager::get_offset("client.dll", "C_BasePlayerPawn", "m_pMovementServices");
    return off ? *reinterpret_cast<CCSPlayer_MovementServices* const*>(reinterpret_cast<std::uintptr_t>(this) + *off) : nullptr;
}}

CLS_LINKAGE CCSPlayer_WeaponServices* C_CSPlayerPawn::get_cs_weapon_services() {{
    const auto off = ::sdk::SchemaManager::get_offset("client.dll", "C_BasePlayerPawn", "m_pWeaponServices");
    return off ? *reinterpret_cast<CCSPlayer_WeaponServices* const*>(reinterpret_cast<std::uintptr_t>(this) + *off) : nullptr;
}}

"#
        );
    }

    s.push_str("} // namespace sdk::client\n");
    s
}
