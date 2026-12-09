//! Comprehensive automated tests for the modular Source 2 research collectors,
//! binary parsers (PE64, VPK v2, KeyValues, SHA-256), MSVC RTTI demangler,
//! `.proto` generator, versioned overrides, fault isolation, and C++ HPP safety rules.

use std::fs;
use std::path::{Path, PathBuf};

use cs2_sdk::binary::{SteamInf, VpkArchive, parse_keyvalues, sha256_hex};
use cs2_sdk::collectors::class_layouts::{
    ClassFieldLayout, ClassLayoutCollector, ClassLayoutsDump, NonSchemaClassLayout,
};
use cs2_sdk::collectors::network::{
    ProtoEnumDef, ProtoEnumValue, ProtoFieldDef, ProtoFileDef, ProtoMessageDef, render_proto_file,
};
use cs2_sdk::collectors::rtti::demangle_msvc_rtti;
use cs2_sdk::collectors::{
    Collector, CollectorContext, CollectorId, CollectorRunner, CollectorSelection, DumpMode,
};
use cs2_sdk::events::CancelToken;
use cs2_sdk::provenance::{Confidence, DataSource, VersionedOverrides};

#[test]
fn real_versioned_overrides_load_cleanly() {
    let dir = Path::new("overrides");
    assert!(dir.is_dir(), "overrides/ directory must exist");
    let ov = VersionedOverrides::load_for_build(dir, Some("2000952")).expect("load overrides");
    assert!(
        ov.loaded_files.iter().any(|f| f.ends_with("common.toml")),
        "common.toml should load"
    );
    assert!(
        ov.loaded_files.iter().any(|f| f.ends_with("2000952.toml")),
        "2000952.toml should load"
    );
    assert!(!ov.interface_methods.is_empty(), "IDA Hex-Rays method overrides expected");
    assert!(!ov.class_layouts.is_empty(), "IDA Hex-Rays class layout overrides expected");
    assert!(!ov.functions.is_empty(), "common DXGI function overrides expected");
}

#[test]
fn msvc_rtti_demangler_covers_nested_and_templates() {
    assert_eq!(
        demangle_msvc_rtti(".?AVCUIEngine@panorama@@"),
        ("class", "panorama::CUIEngine".into())
    );
    assert_eq!(
        demangle_msvc_rtti(".?AVCUIPanel@panorama@@"),
        ("class", "panorama::CUIPanel".into())
    );
    assert_eq!(
        demangle_msvc_rtti(".?AUCTextureDx11@@"),
        ("struct", "CTextureDx11".into())
    );
    assert_eq!(
        demangle_msvc_rtti(".?AV?$CBaseAppSystem@VIInputSystem@@@@"),
        ("class", "CBaseAppSystem<IInputSystem>".into())
    );
    assert_eq!(
        demangle_msvc_rtti(".?AW4SignonState_t@@"),
        ("enum", "SignonState_t".into())
    );
}

#[test]
fn class_layout_hpp_emits_static_assert_only_for_confirmed() {
    let tmp = std::env::temp_dir().join(format!("cs2_layout_assert_test_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);

    let confirmed_cls = NonSchemaClassLayout {
        name: "CConfirmedTest".into(),
        mangled: ".?AVCConfirmedTest@@".into(),
        module: "test.dll".into(),
        subsystem: "rendering".into(),
        is_priority: true,
        direct_bases: vec![],
        all_bases: vec![],
        primary_vtable_rva: Some("0x1000".into()),
        virtual_method_count: 4,
        size: Some(0x28),
        size_confidence: Confidence::Confirmed,
        size_source: DataSource::Override,
        fields: vec![
            ClassFieldLayout {
                name: "vftable".into(),
                ty: "void**".into(),
                offset: 0x0,
                size: 8,
                confidence: Confidence::Confirmed,
                source: DataSource::Rtti,
                note: None,
            },
            ClassFieldLayout {
                name: "m_nWidth".into(),
                ty: "std::uint32_t".into(),
                offset: 0x18,
                size: 4,
                confidence: Confidence::Confirmed,
                source: DataSource::Decompile,
                note: None,
            },
            ClassFieldLayout {
                name: "field_0x20".into(),
                ty: "std::uint64_t".into(),
                offset: 0x20,
                size: 8,
                confidence: Confidence::Inferred,
                source: DataSource::Pe,
                note: None,
            },
        ],
        dependencies: vec![],
        note: None,
    };

    let inferred_cls = NonSchemaClassLayout {
        name: "CInferredOnly".into(),
        mangled: ".?AVCInferredOnly@@".into(),
        module: "test.dll".into(),
        subsystem: "rendering".into(),
        is_priority: false,
        direct_bases: vec![],
        all_bases: vec![],
        primary_vtable_rva: None,
        virtual_method_count: 0,
        size: Some(0x40),
        size_confidence: Confidence::Inferred,
        size_source: DataSource::Pe,
        fields: vec![ClassFieldLayout {
            name: "field_0x10".into(),
            ty: "std::uint32_t".into(),
            offset: 0x10,
            size: 4,
            confidence: Confidence::Inferred,
            source: DataSource::Pe,
            note: None,
        }],
        dependencies: vec![],
        note: None,
    };

    let mut ctx = CollectorContext::new(DumpMode::Static, None, VersionedOverrides::default());
    ctx.class_layouts_dump = Some(ClassLayoutsDump {
        build_version: "2000952".into(),
        total_non_schema_classes: 2,
        priority_classes_found: 1,
        classes_with_size: 2,
        classes_with_confirmed_size: 1,
        classes_with_fields: 2,
        total_recovered_fields: 4,
        confirmed_fields: 2,
        subsystem_counts: Default::default(),
        detailed_classes: vec![confirmed_cls, inferred_cls],
    });

    let files = ClassLayoutCollector
        .export(&ctx, &tmp)
        .expect("export class layouts");
    assert!(files.iter().any(|f| f == "structs/engine/rendering.h"));

    let hpp = fs::read_to_string(tmp.join("structs/engine/rendering.h")).expect("read h");
    // Explicit padding for gap [0x08..0x18)
    assert!(hpp.contains("std::uint8_t _pad_0x8[0x10];"));
    // Confirmed size + confirmed fields MUST have static_assert
    assert!(hpp.contains("static_assert(sizeof(CConfirmedTest) == 0x28"));
    assert!(hpp.contains("static_assert(offsetof(CConfirmedTest, vftable) == 0x0"));
    assert!(hpp.contains("static_assert(offsetof(CConfirmedTest, m_nWidth) == 0x18"));
    // Inferred field & inferred class size MUST NOT have static_assert
    assert!(!hpp.contains("offsetof(CConfirmedTest, field_0x20)"));
    assert!(!hpp.contains("sizeof(CInferredOnly)"));
    assert!(!hpp.contains("offsetof(CInferredOnly, field_0x10)"));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn proto_generator_handles_nested_oneof_and_enum_alias() {
    let pf = ProtoFileDef {
        filename: "sample_net.proto".into(),
        modules: vec!["engine2.dll".into()],
        package: Some("source2.net".into()),
        syntax: Some("proto2".into()),
        dependencies: vec!["base.proto".into()],
        enums: vec![ProtoEnumDef {
            name: "ECode".into(),
            values: vec![
                ProtoEnumValue { name: "CODE_A".into(), number: 1 },
                ProtoEnumValue { name: "CODE_ALIAS".into(), number: 1 },
            ],
        }],
        messages: vec![ProtoMessageDef {
            name: "Outer".into(),
            full_name: "Outer".into(),
            object_size: Some(0x30),
            has_bits_offset: Some(0x10),
            fields: vec![ProtoFieldDef {
                name: "payload_text".into(),
                number: 1,
                label: 1,
                ty: 9,
                oneof_index: Some(0),
                offset: Some(0x18),
                ..Default::default()
            }],
            oneof_decls: vec!["body".into()],
            nested_enums: vec![],
            nested_messages: vec![ProtoMessageDef {
                name: "Inner".into(),
                full_name: "Outer_Inner".into(),
                fields: vec![ProtoFieldDef {
                    name: "flag".into(),
                    number: 1,
                    label: 1,
                    ty: 8,
                    ..Default::default()
                }],
                ..Default::default()
            }],
        }],
        has_layout_table: true,
        confidence: Confidence::Confirmed,
        source: DataSource::Protobuf,
    };

    let out = render_proto_file(&pf);
    assert!(out.contains("option allow_alias = true;"));
    assert!(out.contains("oneof body {"));
    assert!(out.contains("message Inner {"));
    assert_eq!(out.matches('{').count(), out.matches('}').count());
}

#[test]
fn keyvalues_and_vpk_and_steam_inf_and_sha256_work_together() {
    let kv = parse_keyvalues(
        r#"
"gameevents"
{
    "player_death"
    {
        "userid" "player_controller"
        "attacker" "player_controller"
        "headshot" "bool"
    }
}
"#,
    )
    .expect("parse gameevents kv");
    let pd = kv
        .get("gameevents")
        .and_then(|g| g.get("player_death"))
        .expect("player_death");
    assert_eq!(pd.get_str("headshot"), Some("bool"));

    let inf = SteamInf::parse("ClientVersion=2000952\nPatchVersion=1.42.0.1\nappID=730\n");
    assert_eq!(inf.build_tag().as_deref(), Some("2000952"));
    assert_eq!(inf.app_id, Some(730));

    assert_eq!(
        sha256_hex(b"source2"),
        "992f4eb241ee6eefe4928025a2747db08b919834c93c5f5741725fa26b633841"
    );

    // Invalid VPK magic must return Err cleanly (never panic)
    assert!(VpkArchive::from_bytes(PathBuf::from("bad.vpk"), b"not_a_vpk_file_at_all").is_err());
}

#[test]
fn collector_runner_handles_all_ids_and_determinism() {
    // Ensure every CollectorId roundtrips through parse(as_str())
    for &id in CollectorId::ALL {
        assert_eq!(CollectorId::parse(id.as_str()).unwrap(), id);
    }

    let tmp = std::env::temp_dir().join(format!("cs2_runner_skip_test_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);

    let runner = CollectorRunner::new();
    let mut ctx = CollectorContext::new(DumpMode::Static, None, VersionedOverrides::default());
    let sel = CollectorSelection::from_lists(&["metadata".into()], &[]).expect("selection");
    let cancel = CancelToken::new();
    let mut events = Vec::new();
    let summary = runner
        .run(&mut ctx, &sel, &tmp, &cancel, &mut |e| events.push(e))
        .expect("run metadata only");

    assert_eq!(summary.collectors.len(), CollectorId::ALL.len());
    assert_eq!(
        summary
            .collectors
            .iter()
            .filter(|c| c.status == "ok")
            .count(),
        1
    );
    assert_eq!(
        summary
            .collectors
            .iter()
            .filter(|c| c.status == "skipped")
            .count(),
        CollectorId::ALL.len() - 1
    );

    // Default `emit_json == false`: emits C++ header (`metadata/build_info.h`) and ZERO JSON files.
    assert!(tmp.join("metadata/build_info.h").is_file());
    assert!(!tmp.join("data/summary.json").exists());
    assert!(!tmp.join("data/metadata/build_metadata.json").exists());

    // Opt-in `emit_json == true`: also emits `data/summary.json` and `data/metadata/build_metadata.json`.
    ctx.emit_json = true;
    runner
        .run(&mut ctx, &sel, &tmp, &cancel, &mut |e| events.push(e))
        .expect("run metadata with json");
    assert!(tmp.join("data/summary.json").is_file());
    assert!(tmp.join("data/metadata/build_metadata.json").is_file());

    let _ = fs::remove_dir_all(&tmp);
}
