use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use cs2_sdk::analysis::{
    BaseClassInfo, Class as RawClass, ClassField as RawField, Enum as RawEnum,
    EnumMember as RawEnumMember, IfaceClass, IfaceMethod, SchemaMap, VTableInfo, VTableMap,
    VTableMethod,
};
use cs2_sdk::patterns::{PatternHit, PatternReport, ResolveKind};
use cs2_sdk::sdk::{
    EmitOptions, MethodsConfig, NameOverrides, NamesLock, STATIC_README_MD, build_model,
    layout_mode_error, render_sdk, write_sdk,
};

fn raw_field(name: &str, type_name: &str, offset: i32) -> RawField {
    RawField {
        name: name.to_string(),
        type_name: type_name.to_string(),
        offset,
        metadata: Vec::new(),
    }
}

fn raw_class(
    module: &str,
    name: &str,
    parent: Option<&str>,
    parent_module: Option<&str>,
    size: u32,
    fields: Vec<RawField>,
) -> RawClass {
    let base_classes = match parent {
        Some(p) => vec![BaseClassInfo {
            name: p.to_string(),
            module: parent_module.map(str::to_string),
            offset: 0,
        }],
        None => Vec::new(),
    };
    RawClass {
        name: name.to_string(),
        module_name: module.to_string(),
        parent_name: parent.map(str::to_string),
        parent_module: parent_module.map(str::to_string),
        base_classes,
        size,
        alignment: 8,
        metadata: Vec::new(),
        fields,
    }
}

fn make_hit(
    raw_name: &str,
    module: &str,
    found: bool,
    rva: Option<u64>,
    pattern_synth: Option<&str>,
) -> PatternHit {
    PatternHit {
        name: raw_name.to_string(),
        raw_name: raw_name.to_string(),
        module: module.to_string(),
        resolve: "raw",
        resolve_kind: ResolveKind::None,
        extra_off: 0,
        pattern: "48 89 5C 24 ? 57".to_string(),
        class: None,
        method: None,
        ret: None,
        args: Vec::new(),
        is_vfunc: false,
        vfunc_interface: None,
        prototype: Some("__int64 __fastcall sub_180001000(__int64 a1)".into()),
        bytes: None,
        pattern_synth: pattern_synth.map(str::to_string),
        healed_from: None,
        found,
        match_rva: rva,
        match_va: rva,
        rva,
        va: rva,
        matches: if found { 1 } else { 0 },
        error: if found {
            None
        } else {
            Some("pattern not found".into())
        },
        aliases: Vec::new(),
    }
}

/// Build a comprehensive multi-module fixture covering every SDK edge case:
/// - empty class in inheritance chain (`C_EmptyMarker`)
/// - 3-level inheritance chain (`C_BaseEntity` -> `C_BasePlayerPawn` -> `C_CSPlayerPawn`)
/// - cross-module base via explicit `parent_module` (`client::C_PlayerCamera` -> `server::CPlayerPawnComponent`)
/// - global scope (`!GlobalTypes`) base (`client::C_GlobalDerived` -> `!GlobalTypes::CGlobalRoot`)
/// - unresolved cross-module base without `parent_module` (`C_OrphanDerived` -> `base=None` + report)
/// - doubly-nested template (`CNetworkUtlVectorBase<CHandle<C_BaseEntity>>`)
/// - multi-arg template with comma (`CUtlHashtable<CHandle<C_BaseEntity>, int32>`)
/// - fixed & multi-dimensional arrays (`int32[4]`, `int32[2][3]`, `C_EmptyMarker[2]`)
/// - unresolved value type (`OpaqueEngineBlob`), `bitfield:4` -> `void* <name>_ptr()`
/// - unresolved pointer type (`OpaqueHandle*`) -> `std::uintptr_t` + comment
/// - signed enum, unsigned enum, and non-standard alignment enum (not silently dropped)
/// - accessor name collision (`m_flSpeed` vs `m_iSpeed`) + `overrides.toml`
/// - inherited field dedup (same name + same offset removed; same name + diff offset kept + warning)
/// - `offset >= k_size` bounds check in `BuildReport`
/// - same-named class in `client.dll` and `server.dll` (`CBasePlayerController`) with different module in `SCHEMA_IN`
/// - explicit methods (pattern, dynamic vfunc from VTableMap RVA, skipped missing pattern, ignored Hex-Rays prototype)
fn build_comprehensive_fixture() -> (
    SchemaMap,
    PatternReport,
    VTableMap,
    Vec<IfaceClass>,
    NameOverrides,
    MethodsConfig,
) {
    let mut schemas: SchemaMap = BTreeMap::new();

    // !GlobalTypes
    let global_classes = vec![raw_class(
        "!GlobalTypes",
        "CGlobalRoot",
        None,
        None,
        0x10,
        vec![raw_field("m_nGlobalId", "uint32", 0x0)],
    )];
    schemas.insert("!GlobalTypes".to_string(), (global_classes, Vec::new()));

    // server.dll
    let server_classes = vec![
        raw_class(
            "server.dll",
            "CPlayerPawnComponent",
            None,
            None,
            0x40,
            vec![raw_field("m_bEnabled", "bool", 0x8)],
        ),
        raw_class(
            "server.dll",
            "CBasePlayerController",
            None,
            None,
            0x7D8,
            vec![
                raw_field("m_iszPlayerName", "char[128]", 0x10),
                raw_field("m_nTickBase", "uint32", 0x90),
            ],
        ),
        raw_class(
            "server.dll",
            "CServerOnlyBase",
            None,
            None,
            0x20,
            vec![raw_field("m_iServerTag", "int32", 0x0)],
        ),
    ];
    let server_enums = vec![RawEnum {
        name: "ServerFlags_t".into(),
        alignment: 3, // non-standard alignment — must NOT be silently dropped
        size: 3,
        enumerator_count: 2,
        min_value: 0,
        max_value: 2,
        members: vec![
            RawEnumMember {
                name: "FLAG_NONE".into(),
                value: 0,
                metadata: Vec::new(),
            },
            RawEnumMember {
                name: "FLAG_ACTIVE".into(),
                value: 2,
                metadata: Vec::new(),
            },
        ],
    }];
    schemas.insert("server.dll".to_string(), (server_classes, server_enums));

    // client.dll
    let client_classes = vec![
        raw_class("client.dll", "C_EmptyMarker", None, None, 0x8, Vec::new()),
        raw_class(
            "client.dll",
            "C_BaseEntity",
            Some("C_EmptyMarker"),
            None,
            0x400,
            vec![
                raw_field("m_iHealth", "int32", 0x344),
                raw_field("m_vecAbsOrigin", "Vector", 0xD0),
                raw_field("m_eTeam", "TeamId_t", 0x3E0),
            ],
        ),
        raw_class(
            "client.dll",
            "C_BasePlayerPawn",
            Some("C_BaseEntity"),
            None,
            0x1200,
            vec![
                // Exact duplicate of parent field (same name AND same offset) -> must be omitted
                raw_field("m_iHealth", "int32", 0x344),
                // Same name as parent but DIFFERENT offset -> must be kept + BuildReport warning
                raw_field("m_vecAbsOrigin", "Vector", 0x500),
                raw_field("m_hActiveWeapon", "CHandle<C_BaseEntity>", 0x520),
                raw_field(
                    "m_nestedHandles",
                    "CNetworkUtlVectorBase<CHandle<C_BaseEntity>>",
                    0x530,
                ),
                raw_field(
                    "m_entityLookup",
                    "CUtlHashtable<CHandle<C_BaseEntity>, int32>",
                    0x550,
                ),
            ],
        ),
        raw_class(
            "client.dll",
            "C_CSPlayerPawn",
            Some("C_BasePlayerPawn"),
            None,
            0x2000,
            vec![
                raw_field("m_ArmorValue", "int32", 0x1500),
                raw_field("m_bIsScoped", "bool", 0x1504),
                raw_field("m_bHasHelmet", "bool", 0x1505),
                raw_field("m_flFlashDuration", "float32", 0x1508),
                raw_field("m_flSpeed", "float32", 0x1510),
                raw_field("m_iSpeed", "int32", 0x1514),
                raw_field("m_arrScores", "int32[4]", 0x1520),
                raw_field("m_matGrid", "int32[2][3]", 0x1540),
                raw_field("m_markers", "C_EmptyMarker[2]", 0x1560),
                raw_field("m_pOpaqueData", "OpaqueHandle*", 0x1570),
                raw_field("m_opaqueBlob", "OpaqueEngineBlob", 0x1578),
                raw_field("m_bBitFlags", "bitfield:4", 0x1580),
                // Out-of-bounds offset (>= k_size 0x2000) -> flagged in BuildReport
                raw_field("m_iOutOfBounds", "int32", 0x2100),
            ],
        ),
        raw_class(
            "client.dll",
            "CBasePlayerController",
            None,
            None,
            0x800,
            vec![
                raw_field("m_steamID", "uint64", 0x6C0),
                raw_field("m_iDesiredFOV", "uint32", 0x6D0),
            ],
        ),
        raw_class(
            "client.dll",
            "C_PlayerCamera",
            Some("CPlayerPawnComponent"),
            Some("server.dll"),
            0x60,
            vec![raw_field("m_iFOV", "uint32", 0x44)],
        ),
        raw_class(
            "client.dll",
            "C_GlobalDerived",
            Some("CGlobalRoot"),
            None,
            0x20,
            vec![raw_field("m_flWeight", "float32", 0x10)],
        ),
        raw_class(
            "client.dll",
            "C_OrphanDerived",
            Some("CServerOnlyBase"),
            None,
            0x30,
            vec![raw_field("m_iLocalVal", "int32", 0x20)],
        ),
        raw_class(
            "client.dll",
            "CPulseCell_Timeline::TimelineEvent_t",
            None,
            None,
            0x18,
            vec![raw_field("m_flTime", "float32", 0x0)],
        ),
        raw_class(
            "client.dll",
            "C_EmptyLeaf",
            Some("C_EmptyMarker"),
            None,
            0x8,
            Vec::new(),
        ),
    ];

    let client_enums = vec![
        RawEnum {
            name: "TeamId_t".into(),
            alignment: 4,
            size: 4,
            enumerator_count: 3,
            min_value: -1,
            max_value: 3,
            members: vec![
                RawEnumMember {
                    name: "TEAM_INVALID".into(),
                    value: -1,
                    metadata: Vec::new(),
                },
                RawEnumMember {
                    name: "TEAM_T".into(),
                    value: 2,
                    metadata: Vec::new(),
                },
                RawEnumMember {
                    name: "TEAM_CT".into(),
                    value: 3,
                    metadata: Vec::new(),
                },
            ],
        },
        RawEnum {
            name: "C_BaseEntity::RenderBits_t".into(),
            alignment: 1,
            size: 1,
            enumerator_count: 2,
            min_value: 0,
            max_value: 1,
            members: vec![
                RawEnumMember {
                    name: "RENDER_NONE".into(),
                    value: 0,
                    metadata: Vec::new(),
                },
                RawEnumMember {
                    name: "RENDER_VISIBLE".into(),
                    value: 1,
                    metadata: Vec::new(),
                },
            ],
        },
    ];
    schemas.insert("client.dll".to_string(), (client_classes, client_enums));

    let patterns = PatternReport {
        total: 12,
        found: 11,
        unique_functions: 11,
        modules: vec!["client.dll".into(), "engine2.dll".into()],
        hits: vec![
            make_hit(
                "C_BaseEntity_UpdateSubclass",
                "client.dll",
                true,
                Some(0x1010),
                Some("4C 8B DC 53 48 81 EC ? ? ? ? 48 8B 41 10"),
            ),
            make_hit(
                "C_CSPlayerPawn_CanShoot",
                "client.dll",
                true,
                Some(0x2020),
                Some("40 53 48 83 EC 20 80 B9 ? ? ? ? 00"),
            ),
            // Found pattern with Hex-Rays prototype ONLY — must NOT emit any method
            make_hit(
                "C_CSPlayerPawn_UnannotatedProto",
                "client.dll",
                true,
                Some(0x3030),
                Some("48 89 5C 24 08"),
            ),
            // Missing pattern — must NOT emit method, recorded in BuildReport::skipped_methods
            make_hit(
                "C_CSPlayerPawn_BrokenPattern",
                "client.dll",
                false,
                None,
                None,
            ),
            make_hit(
                "IsInGame",
                "engine2.dll",
                true,
                Some(0x4010),
                Some("48 8B 05 ? ? ? ? 48 85 C0 74 15 80 B8 3F 14"),
            ),
            make_hit(
                "Engine_IsConnected",
                "engine2.dll",
                true,
                Some(0x4020),
                Some("48 8B 05 ? ? ? ? 48 85 C0 74 0B 83 B8 30 02 00 00 02 0F"),
            ),
            make_hit(
                "GetViewAngles",
                "client.dll",
                true,
                Some(0x5010),
                Some("4C 8B C1 85 D2 74 08 48 8D 05 ? ? ? ? C3 8B"),
            ),
            make_hit(
                "SetViewAngles",
                "client.dll",
                true,
                Some(0x5020),
                Some("85 D2 75 3D 48 63 81 50 0B 00 00 F2 41 0F 10 00"),
            ),
            PatternHit {
                resolve: "rip_rel",
                resolve_kind: ResolveKind::RipRel { rel_off: 3 },
                pattern: "48 89 05 ? ? ? ? 0F 57 C0 0F 11 05".into(),
                ..make_hit(
                    "pCSGOInputInstance",
                    "client.dll",
                    true,
                    Some(0x2574560),
                    None,
                )
            },
            PatternHit {
                resolve: "rip_rel",
                resolve_kind: ResolveKind::RipRel { rel_off: 3 },
                pattern: "48 8D 0D ? ? ? ? 33 D2 FF 50".into(),
                ..make_hit("pPVSManager", "engine2.dll", true, Some(0x6B9110), None)
            },
            PatternHit {
                resolve: "rip_rel",
                resolve_kind: ResolveKind::RipRel { rel_off: 3 },
                pattern: "48 8B 1D ? ? ? ? 48 89 1D ? ? ? ?".into(),
                ..make_hit(
                    "pGameEntitySystem",
                    "client.dll",
                    true,
                    Some(0x27145B0),
                    None,
                )
            },
            PatternHit {
                resolve: "rip_rel",
                resolve_kind: ResolveKind::RipRel { rel_off: 3 },
                pattern: "48 8B 05 ? ? ? ? 41 89 BE".into(),
                ..make_hit(
                    "pLocalPlayerController",
                    "client.dll",
                    true,
                    Some(0x2536300),
                    None,
                )
            },
        ],
    };

    let mut vtables: VTableMap = BTreeMap::new();
    let mut client_vts = BTreeMap::new();
    client_vts.insert(
        "CSPlayerPawn001".into(),
        VTableInfo {
            vtable_rva: 0x9000,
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
                    rva: 0x1500,
                    name: None,
                },
                VTableMethod {
                    module: "client.dll".into(),
                    rva: 0x2020,
                    name: Some("C_CSPlayerPawn_CanShoot".into()),
                },
            ],
        },
    );
    vtables.insert("client.dll".into(), client_vts);

    let iface_classes = vec![
        IfaceClass {
            module: "inputsystem.dll".into(),
            iface_name: "InputSystemVersion001".into(),
            rtti_class: Some("CInputSystem".into()),
            methods: vec![
                IfaceMethod {
                    index: 0,
                    name: Some("Connect".into()),
                },
                IfaceMethod {
                    index: 76,
                    name: None,
                },
            ],
            manual: false,
        },
        IfaceClass {
            module: "engine2.dll".into(),
            iface_name: "Source2EngineToClient001".into(),
            rtti_class: Some("CEngineClient".into()),
            methods: vec![IfaceMethod {
                index: 0,
                name: None,
            }],
            manual: false,
        },
        IfaceClass {
            module: "tier0.dll".into(),
            iface_name: "VEngineCvar007".into(),
            rtti_class: Some("CCvar".into()),
            methods: vec![IfaceMethod {
                index: 0,
                name: None,
            }],
            manual: false,
        },
        IfaceClass {
            module: "schemasystem.dll".into(),
            iface_name: "SchemaSystem_001".into(),
            rtti_class: Some("CSchemaSystem".into()),
            methods: vec![IfaceMethod {
                index: 0,
                name: None,
            }],
            manual: false,
        },
        IfaceClass {
            module: "client.dll".into(),
            iface_name: "pCSGOInputInstance".into(),
            rtti_class: Some("CCSGOInput".into()),
            methods: vec![IfaceMethod {
                index: 0,
                name: None,
            }],
            manual: true,
        },
        IfaceClass {
            module: "engine2.dll".into(),
            iface_name: "pPVSManager".into(),
            rtti_class: Some("CEnginePVSManager".into()),
            methods: vec![
                IfaceMethod {
                    index: 0,
                    name: None,
                },
                IfaceMethod {
                    index: 6,
                    name: None,
                },
            ],
            manual: true,
        },
        IfaceClass {
            module: "client.dll".into(),
            iface_name: "EmptyWorldService001_Client".into(),
            rtti_class: Some("CEmptyWorldService".into()),
            methods: vec![IfaceMethod {
                index: 0,
                name: None,
            }],
            manual: false,
        },
        IfaceClass {
            module: "server.dll".into(),
            iface_name: "EmptyWorldService001_Server".into(),
            rtti_class: Some("CEmptyWorldService".into()),
            methods: vec![IfaceMethod {
                index: 0,
                name: None,
            }],
            manual: false,
        },
    ];

    let overrides = NameOverrides::load_toml_str(r#""C_CSPlayerPawn::m_ArmorValue" = "get_armor""#)
        .expect("valid overrides toml");

    let methods_cfg = MethodsConfig::load_toml_str(
        r#"
        [[method]]
        signature = "C_BaseEntity_UpdateSubclass"
        class = "C_BaseEntity"
        module = "client"
        method = "update_subclass"
        ret = "void"
        args = []

        [[method]]
        signature = "C_CSPlayerPawn_CanShoot"
        class = "C_CSPlayerPawn"
        module = "client"
        method = "can_shoot"
        ret = "bool"
        args = []
        is_vfunc = true

        [[method]]
        signature = "C_CSPlayerPawn_BrokenPattern"
        class = "C_CSPlayerPawn"
        module = "client"
        method = "broken_call"
        ret = "int"
        args = ["int slot"]
        "#,
    )
    .expect("valid methods toml");

    (
        schemas,
        patterns,
        vtables,
        iface_classes,
        overrides,
        methods_cfg,
    )
}

#[test]
fn client_and_server_same_named_classes_use_distinct_modules_in_schema_in() {
    let (schemas, patterns, vtables, ifaces, overrides, methods_cfg) =
        build_comprehensive_fixture();
    let mut lock = NamesLock::empty();
    let model = build_model(
        &schemas,
        Some(&patterns),
        Some(&vtables),
        &ifaces,
        &overrides,
        &mut lock,
        &methods_cfg,
        Some(14201),
    );
    let files = render_sdk(&model, EmitOptions::default());

    let client_mod = files
        .get("classes/modules/client.h")
        .expect("classes/modules/client.h must exist");
    let server_mod = files
        .get("classes/modules/server.h")
        .expect("classes/modules/server.h must exist");

    assert!(
        client_mod.contains(r#"SCHEMA_IN("client.dll", "CBasePlayerController", "m_steamID", get_steam_id, std::uint64_t)"#),
        "client module header must pass client.dll to SCHEMA_IN"
    );
    assert!(
        server_mod.contains(r#"SCHEMA_IN("server.dll", "CBasePlayerController", "m_nTickBase", get_tick_base, std::uint32_t)"#),
        "server module header must pass server.dll to SCHEMA_IN"
    );
    assert!(
        !server_mod.contains(r#""client.dll""#),
        "server module header must not reference client.dll"
    );
}

#[test]
fn per_class_headers_mode_emits_individual_headers() {
    let (schemas, patterns, vtables, ifaces, overrides, methods_cfg) =
        build_comprehensive_fixture();
    let mut lock = NamesLock::empty();
    let model = build_model(
        &schemas,
        Some(&patterns),
        Some(&vtables),
        &ifaces,
        &overrides,
        &mut lock,
        &methods_cfg,
        Some(14201),
    );
    let opts = EmitOptions {
        per_class_headers: true,
        ..EmitOptions::default()
    };
    let files = render_sdk(&model, opts);

    assert!(files.contains_key("classes/modules/client/CBasePlayerController.h"));
    assert!(files.contains_key("classes/modules/server/CBasePlayerController.h"));
    assert!(
        files["classes/modules/client/CBasePlayerController.h"]
            .contains(r#"SCHEMA_IN("client.dll", "CBasePlayerController", "m_steamID", get_steam_id, std::uint64_t)"#)
    );
    assert!(
        files["classes/modules/server/CBasePlayerController.h"]
            .contains(r#"SCHEMA_IN("server.dll", "CBasePlayerController", "m_nTickBase", get_tick_base, std::uint32_t)"#)
    );
}

#[test]
fn split_and_header_only_modes_emit_expected_file_sets() {
    let (schemas, patterns, vtables, ifaces, overrides, methods_cfg) =
        build_comprehensive_fixture();
    let mut lock = NamesLock::empty();
    let model = build_model(
        &schemas,
        Some(&patterns),
        Some(&vtables),
        &ifaces,
        &overrides,
        &mut lock,
        &methods_cfg,
        Some(14201),
    );

    let split_files = render_sdk(&model, EmitOptions::default());
    assert!(split_files.contains_key("sdk.h"));
    assert!(split_files.contains_key("sdk.cpp"));
    assert!(split_files.contains_key("core/memory.cpp"));
    assert!(split_files.contains_key("schema/schema.cpp"));
    assert!(split_files.contains_key("interfaces/interfaces.cpp"));
    assert!(split_files.contains_key("convars/convars.cpp"));
    assert!(split_files.contains_key("structs/c_user_cmd.cpp"));
    assert!(split_files.contains_key("classes/entities.cpp"));
    assert!(split_files.contains_key("classes/players.cpp"));
    assert!(split_files.contains_key("functions/entity_system.cpp"));
    assert!(split_files.contains_key("functions/hitbox_system.cpp"));
    assert!(split_files.contains_key("functions/trace_manager.cpp"));
    assert!(split_files.contains_key("functions/view_math.cpp"));
    assert!(split_files.contains_key("vendor/logger/logger.h"));

    let ho_files = render_sdk(
        &model,
        EmitOptions {
            header_only: true,
            ..EmitOptions::default()
        },
    );
    assert!(ho_files.contains_key("sdk.h"));
    assert!(!ho_files.contains_key("sdk.cpp"));
    assert!(ho_files.contains_key("functions/view_math_impl.h"));
    // No .cpp files anywhere in header-only mode (including bundled vendor logger!).
    let cpp_files: Vec<&String> = ho_files.keys().filter(|k| k.ends_with(".cpp")).collect();
    assert!(
        cpp_files.is_empty(),
        "header-only mode must not emit any .cpp files, found: {:?}",
        cpp_files
    );
    assert!(ho_files.contains_key("vendor/logger/logger.h"));

    // Optional vendor/logger exclusion + disabled SDK internal logging
    let no_log_files = render_sdk(
        &model,
        EmitOptions {
            include_logger: false,
            enable_logging: false,
            ..EmitOptions::default()
        },
    );
    assert!(
        !no_log_files.keys().any(|k| k.starts_with("vendor/logger/")),
        "include_logger=false must omit all vendor/logger/ files"
    );
    let log_h = no_log_files
        .get("core/log.h")
        .expect("core/log.h must exist");
    assert!(log_h.contains("#define SDK_LOG_ERROR(...) ((void)0)"));
    assert!(!log_h.contains("vendor/logger/logger.h"));

    // Excluded vendor/logger with external logging still enabled
    let ext_log_files = render_sdk(
        &model,
        EmitOptions {
            include_logger: false,
            enable_logging: true,
            ..EmitOptions::default()
        },
    );
    assert!(
        !ext_log_files
            .keys()
            .any(|k| k.starts_with("vendor/logger/"))
    );
    let ext_log_h = ext_log_files
        .get("core/log.h")
        .expect("core/log.h must exist");
    assert!(ext_log_h.contains("#include <logger/logger.h>"));
    assert!(!ext_log_h.contains("../vendor/logger/logger.h"));
}

#[test]
fn fixture_enforces_build_report_rules_and_determinism() {
    let (schemas, patterns, vtables, ifaces, overrides, methods_cfg) =
        build_comprehensive_fixture();
    let mut lock1 = NamesLock::empty();
    let model1 = build_model(
        &schemas,
        Some(&patterns),
        Some(&vtables),
        &ifaces,
        &overrides,
        &mut lock1,
        &methods_cfg,
        Some(14201),
    );
    let files1 = render_sdk(&model1, EmitOptions::default());

    let mut lock2 = NamesLock::empty();
    let model2 = build_model(
        &schemas,
        Some(&patterns),
        Some(&vtables),
        &ifaces,
        &overrides,
        &mut lock2,
        &methods_cfg,
        Some(14201),
    );
    let files2 = render_sdk(&model2, EmitOptions::default());

    assert_eq!(files1, files2);
    assert_eq!(lock1, lock2);

    assert_eq!(model1.report.skipped_methods.len(), 1);
    assert_eq!(model1.report.skipped_methods[0].method, "broken_call");

    assert_eq!(model1.report.unresolved_bases.len(), 1);
    assert_eq!(model1.report.unresolved_bases[0].class, "C_OrphanDerived");

    assert_eq!(model1.report.shadowed_fields_diff_offset.len(), 1);
    assert_eq!(
        model1.report.shadowed_fields_diff_offset[0].field,
        "m_vecAbsOrigin"
    );

    assert_eq!(model1.report.out_of_bounds_fields.len(), 1);
    assert_eq!(
        model1.report.out_of_bounds_fields[0].field,
        "m_iOutOfBounds"
    );

    let err_msg = layout_mode_error().to_string();
    assert!(err_msg.contains("--layout") && err_msg.contains("SchemaType"));
}

#[test]
fn patterns_interfaces_and_subsystems_are_generated_cleanly() {
    let (schemas, patterns, vtables, ifaces, overrides, methods_cfg) =
        build_comprehensive_fixture();
    let mut lock = NamesLock::empty();
    let model = build_model(
        &schemas,
        Some(&patterns),
        Some(&vtables),
        &ifaces,
        &overrides,
        &mut lock,
        &methods_cfg,
        Some(14201),
    );
    let files = render_sdk(&model, EmitOptions::default());

    // Patterns::* namespace
    let pat_h = files
        .get("patterns/patterns.h")
        .expect("patterns/patterns.h must exist");
    assert!(pat_h.contains("namespace sdk::Patterns"));
    assert!(pat_h.contains("namespace Client"));
    assert!(pat_h.contains("namespace Engine2"));
    assert!(pat_h.contains("inline constexpr std::string_view P_CSGO_INPUT_INSTANCE"));
    assert!(pat_h.contains("inline constexpr std::string_view IS_IN_GAME"));

    // Interfaces
    let ifc_h = files
        .get("interfaces/interfaces.h")
        .expect("interfaces/interfaces.h must exist");
    let ifc_cpp = files
        .get("interfaces/interfaces.cpp")
        .expect("interfaces/interfaces.cpp must exist");
    assert!(ifc_h.contains("class Interfaces"));
    assert!(ifc_h.contains("static inline CEngineClient* engine_client = nullptr;"));
    assert!(ifc_h.contains("static inline CInputSystem* input_system = nullptr;"));
    assert!(ifc_h.contains("static inline IEngineCvar* convar = nullptr;"));
    assert!(ifc_h.contains("static inline ISchemaSystem* schema_system = nullptr;"));
    assert!(ifc_h.contains("static inline CCSGOInput* csgo_input = nullptr;"));
    assert!(ifc_cpp.contains("Interfaces::setup()"));
    assert!(ifc_cpp.contains("Memory::get_interface<CEngineClient>"));

    // Classes facades with short aliases
    let entities_h = files
        .get("classes/entities.h")
        .expect("classes/entities.h must exist");
    assert!(entities_h.contains("using CBaseEntity = ::sdk::client::C_BaseEntity;"));
    let players_h = files
        .get("classes/players.h")
        .expect("classes/players.h must exist");
    assert!(players_h.contains("using CCSPlayerPawn = ::sdk::client::C_CSPlayerPawn;"));

    // Top-level sdk.h + sdk.cpp
    let sdk_h = files.get("sdk.h").expect("sdk.h must exist");
    let sdk_cpp = files.get("sdk.cpp").expect("sdk.cpp must exist");
    assert!(sdk_h.contains("class SDK"));
    assert!(sdk_h.contains("static bool setup();"));
    assert!(sdk_h.contains("static void update_local_state() noexcept;"));
    assert!(sdk_cpp.contains("Interfaces::setup()"));
    assert!(sdk_cpp.contains("SchemaManager::setup()"));
    assert!(sdk_cpp.contains("Functions::setup()"));
}

#[test]
fn golden_fixture_matches_expected_tree() {
    let (schemas, patterns, vtables, ifaces, overrides, methods_cfg) =
        build_comprehensive_fixture();
    let mut lock = NamesLock::empty();
    let model = build_model(
        &schemas,
        Some(&patterns),
        Some(&vtables),
        &ifaces,
        &overrides,
        &mut lock,
        &methods_cfg,
        Some(14201),
    );
    let files = render_sdk(&model, EmitOptions::default());

    let golden_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("golden");

    let is_excluded_from_golden =
        |rel: &str| rel == "README.md" || rel.starts_with("vendor/logger/");

    if std::env::var("UPDATE_GOLDEN").as_deref() == Ok("1") {
        if golden_root.exists() {
            fs::remove_dir_all(&golden_root).expect("clear golden dir");
        }
        for (rel, content) in &files {
            if is_excluded_from_golden(rel) {
                continue;
            }
            let target = golden_root.join(rel);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).expect("create golden parent");
            }
            fs::write(&target, content).expect("write golden file");
        }
        return;
    }

    let mut golden_files: BTreeMap<String, String> = BTreeMap::new();
    collect_files(&golden_root, &golden_root, &mut golden_files);
    assert!(
        !golden_files.is_empty(),
        "tests/golden/ is empty — generate it with UPDATE_GOLDEN=1"
    );

    let generated_for_golden: BTreeMap<String, String> = files
        .into_iter()
        .filter(|(k, _)| !is_excluded_from_golden(k))
        .map(|(k, v)| (k, normalize_lf(&v)))
        .collect();

    let golden_keys: Vec<&String> = golden_files.keys().collect();
    let gen_keys: Vec<&String> = generated_for_golden.keys().collect();
    assert_eq!(
        gen_keys, golden_keys,
        "generated file set differs from tests/golden/"
    );

    for (rel, expected) in &golden_files {
        let actual = generated_for_golden.get(rel).expect("present in generated");
        assert_eq!(actual, expected, "golden mismatch for tests/golden/{}", rel);
    }
}

#[test]
fn real_include_schemas_json_parses_and_emits_deterministically() {
    let schemas_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("include")
        .join("schemas")
        .join("schemas.json");
    if !schemas_path.exists() {
        return;
    }

    let raw_json = fs::read_to_string(&schemas_path).expect("read include/schemas/schemas.json");
    let v: serde_json::Value = serde_json::from_str(&raw_json).expect("parse schemas.json");
    let obj = v.as_object().expect("schemas.json root object");

    let mut schemas: SchemaMap = BTreeMap::new();
    for (mod_name, mod_val) in obj {
        let mut classes = Vec::new();
        if let Some(arr) = mod_val.get("classes").and_then(|x| x.as_array()) {
            for c in arr {
                let name = c
                    .get("name")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string();
                let parent = c.get("parent").and_then(|x| x.as_str()).map(str::to_string);
                let size = c.get("size").and_then(|x| x.as_u64()).unwrap_or(0) as u32;
                let mut fields = Vec::new();
                if let Some(farr) = c.get("fields").and_then(|x| x.as_array()) {
                    for f in farr {
                        fields.push(RawField {
                            name: f
                                .get("name")
                                .and_then(|x| x.as_str())
                                .unwrap_or("")
                                .to_string(),
                            type_name: f
                                .get("type")
                                .and_then(|x| x.as_str())
                                .unwrap_or("")
                                .to_string(),
                            offset: f.get("offset").and_then(|x| x.as_i64()).unwrap_or(0) as i32,
                            metadata: Vec::new(),
                        });
                    }
                }
                classes.push(RawClass {
                    name,
                    module_name: mod_name.clone(),
                    parent_name: parent,
                    parent_module: None,
                    base_classes: Vec::new(),
                    size,
                    alignment: 8,
                    metadata: Vec::new(),
                    fields,
                });
            }
        }
        let mut enums = Vec::new();
        if let Some(arr) = mod_val.get("enums").and_then(|x| x.as_array()) {
            for e in arr {
                let name = e
                    .get("name")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string();
                let alignment = e.get("alignment").and_then(|x| x.as_u64()).unwrap_or(4) as u8;
                let mut members = Vec::new();
                if let Some(marr) = e.get("members").and_then(|x| x.as_array()) {
                    for m in marr {
                        members.push(RawEnumMember {
                            name: m
                                .get("name")
                                .and_then(|x| x.as_str())
                                .unwrap_or("")
                                .to_string(),
                            value: m.get("value").and_then(|x| x.as_i64()).unwrap_or(0),
                            metadata: Vec::new(),
                        });
                    }
                }
                enums.push(RawEnum {
                    name,
                    alignment,
                    size: alignment,
                    enumerator_count: members.len() as u16,
                    min_value: members.iter().map(|m| m.value).min().unwrap_or(0),
                    max_value: members.iter().map(|m| m.value).max().unwrap_or(0),
                    members,
                });
            }
        }
        schemas.insert(mod_name.clone(), (classes, enums));
    }

    // Build synthetic hits for the database patterns so methods.toml and Patterns::* are populated too.
    let db_hits: Vec<PatternHit> = cs2_sdk::patterns::database::CS2_PATTERNS
        .iter()
        .enumerate()
        .map(|(idx, entry)| PatternHit {
            name: entry.name.to_string(),
            raw_name: entry.name.to_string(),
            module: entry.module.to_string(),
            resolve: match entry.resolve {
                ResolveKind::None => "raw",
                ResolveKind::Rel32 { .. } => "rel32",
                ResolveKind::RipRel { .. } => "riprel",
            },
            resolve_kind: entry.resolve,
            extra_off: entry.extra_off,
            pattern: entry.needle.to_string(),
            class: entry.class.map(str::to_string),
            method: entry.method.map(str::to_string),
            ret: entry.ret.map(str::to_string),
            args: entry.args.iter().map(|s| (*s).to_string()).collect(),
            is_vfunc: entry.is_vfunc,
            vfunc_interface: entry.vfunc_interface.map(str::to_string),
            prototype: None,
            bytes: None,
            pattern_synth: None,
            healed_from: None,
            found: true,
            match_rva: Some(0x10000 + (idx as u64) * 0x100),
            match_va: Some(0x180010000 + (idx as u64) * 0x100),
            rva: Some(0x10000 + (idx as u64) * 0x100),
            va: Some(0x180010000 + (idx as u64) * 0x100),
            matches: 1,
            error: None,
            aliases: Vec::new(),
        })
        .collect();
    let pattern_report = PatternReport {
        total: db_hits.len(),
        found: db_hits.len(),
        unique_functions: db_hits.len(),
        modules: vec![
            "client.dll".into(),
            "engine2.dll".into(),
            "tier0.dll".into(),
            "schemasystem.dll".into(),
        ],
        hits: db_hits,
    };

    let overrides = NameOverrides::load_file(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("overrides.toml")
            .as_path(),
    )
    .unwrap_or_else(|_| NameOverrides::empty());
    let methods_cfg = MethodsConfig::load_file(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("methods.toml")
            .as_path(),
    )
    .unwrap_or_else(|_| MethodsConfig::empty());

    let mut lock1 = NamesLock::empty();
    let model1 = build_model(
        &schemas,
        Some(&pattern_report),
        None,
        &[],
        &overrides,
        &mut lock1,
        &methods_cfg,
        Some(14201),
    );
    let files1 = render_sdk(&model1, EmitOptions::default());

    let mut lock2 = NamesLock::empty();
    let model2 = build_model(
        &schemas,
        Some(&pattern_report),
        None,
        &[],
        &overrides,
        &mut lock2,
        &methods_cfg,
        Some(14201),
    );
    let files2 = render_sdk(&model2, EmitOptions::default());

    assert_eq!(files1, files2, "real dump emission must be deterministic");
    assert!(files1.contains_key("classes/modules/client.h"));
    assert!(files1.contains_key("classes/modules/server.h"));
    assert!(files1["classes/modules/client.h"].contains(r#"SCHEMA_IN("client.dll","#));
    assert!(files1["classes/modules/server.h"].contains(r#"SCHEMA_IN("server.dll","#));
    assert!(
        files1["classes/players.h"]
            .contains("using CCSPlayerPawn = ::sdk::client::C_CSPlayerPawn;")
    );
    assert!(
        files1["classes/players.h"]
            .contains("using CCSPlayerController = ::sdk::client::CCSPlayerController;")
    );
    assert!(
        files1["classes/entities.h"].contains("using CCSWeapon = ::sdk::client::C_CSWeaponBase;")
    );
    assert_eq!(
        files1.get("README.md").map(String::as_str),
        Some(STATIC_README_MD)
    );

    // Optionally dump to temp dirs when CS2_SYNTAX_CHECK_DIR is set so clang++ can compile all modes.
    if let Ok(out_dir) = std::env::var("CS2_SYNTAX_CHECK_DIR") {
        let base = Path::new(&out_dir);
        let split_dir = base.join("split");
        let ho_dir = base.join("header_only");
        let nolog_dir = base.join("no_log");
        for d in [&split_dir, &ho_dir, &nolog_dir] {
            if d.exists() {
                let _ = fs::remove_dir_all(d);
            }
        }
        write_sdk(&split_dir, &model1, EmitOptions::default())
            .expect("write real dump SDK (split) for syntax check");
        write_sdk(
            &ho_dir,
            &model1,
            EmitOptions {
                header_only: true,
                ..EmitOptions::default()
            },
        )
        .expect("write real dump SDK (header-only) for syntax check");
        write_sdk(
            &nolog_dir,
            &model1,
            EmitOptions {
                include_logger: false,
                enable_logging: false,
                ..EmitOptions::default()
            },
        )
        .expect("write real dump SDK (no-logger + no-logging) for syntax check");
    }
}

fn collect_files(root: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_files(root, &path, out);
        } else if path.is_file() {
            let rel = path
                .strip_prefix(root)
                .expect("strip prefix")
                .to_string_lossy()
                .replace('\\', "/");
            let content = fs::read_to_string(&path).expect("read golden file");
            out.insert(rel, normalize_lf(&content));
        }
    }
}

fn normalize_lf(s: &str) -> String {
    s.replace("\r\n", "\n")
}
