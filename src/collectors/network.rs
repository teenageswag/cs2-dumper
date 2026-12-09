//! `NetworkCollector` — extracts complete Google Protobuf `FileDescriptorProto`
//! definitions + libprotobuf `DescriptorTable` in-memory C++ layouts across ALL
//! Source 2 DLLs, generates valid `.proto` files, exports Net/SVC/CLC/UserMessage
//! catalogs, and integrates VPK `*.gameevents`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::binary::PeImage;
use crate::provenance::{Confidence, DataSource};

use super::resources::GameEventRecord;
use super::{Collector, CollectorContext, CollectorId};

const HEADER_ENTRIES: usize = 6; // has_bits, metadata, ext, oneof, weak, inlined

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ProtoEnumValue {
    pub name: String,
    pub number: i32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ProtoEnumDef {
    pub name: String,
    pub values: Vec<ProtoEnumValue>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ProtoFieldDef {
    pub name: String,
    pub number: i32,
    pub label: i32, // 1=optional, 2=required, 3=repeated
    pub ty: i32,    // FieldDescriptorProto.Type
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub type_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oneof_index: Option<i32>,
    /// Exact in-memory byte offset from libprotobuf `DescriptorTable`, when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<u32>,
    /// Exact `_has_bits_` bit index from `DescriptorTable`, when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_bit: Option<u32>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ProtoMessageDef {
    pub name: String,
    pub full_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object_size: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_bits_offset: Option<u32>,
    pub fields: Vec<ProtoFieldDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nested_enums: Vec<ProtoEnumDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nested_messages: Vec<ProtoMessageDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub oneof_decls: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ProtoFileDef {
    pub filename: String,
    pub modules: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub syntax: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dependencies: Vec<String>,
    pub enums: Vec<ProtoEnumDef>,
    pub messages: Vec<ProtoMessageDef>,
    pub has_layout_table: bool,
    pub confidence: Confidence,
    pub source: DataSource,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NetMessageIdRecord {
    pub group: String,
    pub enum_name: String,
    pub name: String,
    pub id: i32,
    pub source_proto: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct NetworkDump {
    pub build_version: String,
    pub total_modules_with_protobufs: usize,
    pub total_proto_files: usize,
    pub total_messages: usize,
    pub total_messages_with_layout: usize,
    pub total_enums: usize,
    pub total_net_message_ids: usize,
    pub total_game_events: usize,
    pub modules: Vec<String>,
    pub files: Vec<ProtoFileDef>,
    #[serde(skip)]
    pub net_messages: Vec<NetMessageIdRecord>,
    #[serde(skip)]
    pub game_events: Vec<GameEventRecord>,
}

pub struct NetworkCollector;

impl Collector for NetworkCollector {
    fn id(&self) -> CollectorId {
        CollectorId::Network
    }

    fn name(&self) -> &'static str {
        "NetworkCollector"
    }

    fn collect(&self, ctx: &mut CollectorContext) -> Result<usize> {
        let mut files_by_name: BTreeMap<String, ProtoFileDef> = BTreeMap::new();
        let mut mods_with_pb: BTreeSet<String> = BTreeSet::new();

        let dlls = ctx.all_dll_names();
        for dll in dlls {
            let Ok(pe) = ctx.load_pe(&dll) else {
                continue;
            };
            let is_source2 = pe.exports.contains_key("CreateInterface")
                || pe.exports.contains_key("InstallSchemaBindings");
            if !is_source2 {
                continue;
            }
            let parsed = scan_pe_protobufs(&pe);
            if parsed.is_empty() {
                continue;
            }
            mods_with_pb.insert(pe.name.clone());
            for pf in parsed {
                files_by_name
                    .entry(pf.filename.clone())
                    .and_modify(|existing| {
                        if !existing.modules.contains(&pe.name) {
                            existing.modules.push(pe.name.clone());
                            existing.modules.sort();
                        }
                        // Prefer the copy that has full DescriptorTable memory layouts
                        if !existing.has_layout_table && pf.has_layout_table {
                            let mods = existing.modules.clone();
                            *existing = pf.clone();
                            existing.modules = mods;
                        }
                    })
                    .or_insert(pf);
            }
        }

        let files: Vec<ProtoFileDef> = files_by_name.into_values().collect();
        let mut total_messages = 0usize;
        let mut total_with_layout = 0usize;
        let mut total_enums = 0usize;
        let mut net_messages = Vec::new();

        for f in &files {
            count_messages(&f.messages, &mut total_messages, &mut total_with_layout);
            total_enums += f.enums.len();
            for e in &f.enums {
                if let Some(group) = classify_net_enum(&e.name) {
                    for v in &e.values {
                        net_messages.push(NetMessageIdRecord {
                            group: group.to_string(),
                            enum_name: e.name.clone(),
                            name: v.name.clone(),
                            id: v.number,
                            source_proto: f.filename.clone(),
                        });
                    }
                }
            }
        }
        net_messages.sort_by(|a, b| {
            a.group
                .cmp(&b.group)
                .then_with(|| a.id.cmp(&b.id))
                .then_with(|| a.name.cmp(&b.name))
        });

        let game_events = ctx.vpk_game_events.clone();
        let total_game_events = game_events.len();

        let dump = NetworkDump {
            build_version: ctx.version_tag(),
            total_modules_with_protobufs: mods_with_pb.len(),
            total_proto_files: files.len(),
            total_messages,
            total_messages_with_layout: total_with_layout,
            total_enums,
            total_net_message_ids: net_messages.len(),
            total_game_events,
            modules: mods_with_pb.into_iter().collect(),
            files,
            net_messages,
            game_events,
        };

        let count = dump.total_messages;
        ctx.network_dump = Some(dump);
        Ok(count)
    }

    fn export(&self, ctx: &CollectorContext, out_dir: &Path) -> Result<Vec<String>> {
        let Some(ref dump) = ctx.network_dump else {
            return Ok(Vec::new());
        };
        let dir = out_dir.join("network");
        let proto_dir = dir.join("proto");
        fs::create_dir_all(&proto_dir)?;

        let mut written = Vec::new();

        // 1. Generated `.proto` files (one per FileDescriptorProto!)
        for pf in &dump.files {
            let safe_rel = sanitize_proto_rel_path(&pf.filename);
            let out_path = proto_dir.join(&safe_rel);
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(&out_path, render_proto_file(pf))?;
            written.push(format!("network/proto/{}", safe_rel.replace('\\', "/")));
        }

        // 2. C++ layout header (`network/protobufs.h`) for DescriptorTable-verified messages
        fs::write(dir.join("protobufs.h"), render_protobufs_hpp(dump))?;
        written.push("network/protobufs.h".to_string());

        // 3. Optional JSON exports under `data/network/`
        if ctx.emit_json {
            let json_dir = out_dir.join("data").join("network");
            fs::create_dir_all(&json_dir)?;

            fs::write(
                json_dir.join("protobufs.json"),
                serde_json::to_string_pretty(dump)?,
            )?;
            written.push("data/network/protobufs.json".to_string());

            let nm_payload = serde_json::json!({
                "build_version": dump.build_version,
                "count": dump.net_messages.len(),
                "messages": dump.net_messages,
            });
            fs::write(
                json_dir.join("net_messages.json"),
                serde_json::to_string_pretty(&nm_payload)?,
            )?;
            written.push("data/network/net_messages.json".to_string());

            let ge_payload = serde_json::json!({
                "build_version": dump.build_version,
                "count": dump.game_events.len(),
                "events": dump.game_events,
            });
            fs::write(
                json_dir.join("gameevents.json"),
                serde_json::to_string_pretty(&ge_payload)?,
            )?;
            written.push("data/network/gameevents.json".to_string());
        }

        Ok(written)
    }
}

fn count_messages(msgs: &[ProtoMessageDef], total: &mut usize, with_layout: &mut usize) {
    for m in msgs {
        *total += 1;
        if m.object_size.is_some() {
            *with_layout += 1;
        }
        count_messages(&m.nested_messages, total, with_layout);
    }
}

fn classify_net_enum(name: &str) -> Option<&'static str> {
    match name {
        "NET_Messages" => Some("NET"),
        "SVC_Messages" | "SVC_Messages_LowFrequency" => Some("SVC"),
        "CLC_Messages" => Some("CLC"),
        "EBaseUserMessages" | "ECstrike15UserMessages" => Some("USER"),
        "EBaseEntityMessages" => Some("ENTITY"),
        "ESplitScreenMessageType" => Some("SPLITSCREEN"),
        "EGCItemMsg" | "ECsgoGCMsg" | "EGCBaseMsg" | "EGCBaseClientMsg" => Some("GC"),
        _ => None,
    }
}

/// Scan a mapped PE64 DLL for all embedded `FileDescriptorProto` blobs and
/// match them against libprotobuf `DescriptorTable` reflection tables.
pub fn scan_pe_protobufs(pe: &PeImage) -> Vec<ProtoFileDef> {
    let buf = &pe.image;
    let base = pe.image_base;

    // 1. Locate all candidate serialized `FileDescriptorProto` blobs: `0A <len> "<name>.proto"`
    let mut blob_vas: BTreeMap<u64, usize> = BTreeMap::new();
    let mut i = 0usize;
    while i + 8 < buf.len() {
        if buf[i] == 0x0A
            && let Some((name_len, hdr)) = read_varint(buf, i + 1)
        {
            let name_start = i + 1 + hdr;
            let name_end = name_start + name_len as usize;
            if name_len > 6
                && name_len < 128
                && name_end <= buf.len()
                && buf[name_start..name_end].ends_with(b".proto")
                && buf[name_start..name_end]
                    .iter()
                    .all(|&c| c.is_ascii_graphic())
            {
                blob_vas.insert(base + i as u64, i);
            }
        }
        i += 1;
    }
    if blob_vas.is_empty() {
        return Vec::new();
    }

    // 2. Scan 8-byte aligned slots for pointers to any blob VA -> DescriptorTable starts at -8.
    let mut out = Vec::new();
    let mut done: BTreeSet<u64> = BTreeSet::new();
    let mut p = 8usize;
    while p + 8 <= buf.len() {
        let val = u64::from_le_bytes(buf[p..p + 8].try_into().unwrap());
        if blob_vas.contains_key(&val)
            && !done.contains(&val)
            && let Some(pf) = parse_descriptor_table_full(pe, p - 8)
        {
            done.insert(val);
            out.push(pf);
        }
        p += 8;
    }

    out
}

fn parse_descriptor_table_full(pe: &PeImage, t: usize) -> Option<ProtoFileDef> {
    let desc_size = pe.read_i32((t + 0x04) as u64)? as usize;
    let desc_va = pe.read_u64((t + 0x08) as u64)?;
    let filename_va = pe.read_u64((t + 0x10) as u64)?;
    let num_messages = pe.read_i32((t + 0x2C) as u64)?;
    let schemas_va = pe.read_u64((t + 0x30) as u64)?;
    let offsets_va = pe.read_u64((t + 0x40) as u64)?;

    if !(0..=4096).contains(&num_messages) {
        return None;
    }
    let desc_rva = pe.va_to_rva(desc_va)? as usize;
    let _ = pe.va_to_rva(filename_va)?;
    if desc_size < 8 || desc_rva + desc_size > pe.image.len() {
        return None;
    }

    let descriptor = &pe.image[desc_rva..desc_rva + desc_size];
    let mut pf = parse_file_descriptor_full(descriptor, &pe.name)?;
    if pf.filename.is_empty() || !pf.filename.ends_with(".proto") {
        return None;
    }

    // Apply DescriptorTable offsets & has-bits if schemas/offsets pointers are valid.
    if num_messages > 0
        && let (Some(schemas_rva), Some(offsets_rva)) =
            (pe.va_to_rva(schemas_va), pe.va_to_rva(offsets_va))
    {
        let mut flat: Vec<*mut ProtoMessageDef> = Vec::new();
        collect_preorder_ptrs(&mut pf.messages, &mut flat);

        let mut attached = 0usize;
        for (idx, &mptr) in flat.iter().enumerate() {
            if idx as i32 >= num_messages {
                break;
            }
            let s = schemas_rva + (idx as u64) * 16;
            let Some(offsets_index) = pe.read_i32(s).map(|v| v as i64) else {
                break;
            };
            let Some(has_bit_index) = pe.read_i32(s + 4).map(|v| v as i64) else {
                break;
            };
            let Some(object_size) = pe.read_u32(s + 12) else {
                break;
            };
            if offsets_index < 0 {
                continue;
            }
            let oi = offsets_index as usize;
            let has_bits_offset = pe
                .read_u32(offsets_rva + (oi as u64) * 4)
                .filter(|&v| v != u32::MAX);

            // SAFETY: `flat` holds disjoint mutable pointers into `pf.messages` alive for this scope.
            let msg = unsafe { &mut *mptr };
            msg.object_size = Some(object_size);
            msg.has_bits_offset = has_bits_offset;
            for (j, f) in msg.fields.iter_mut().enumerate() {
                if let Some(off) =
                    pe.read_u32(offsets_rva + ((oi + HEADER_ENTRIES + j) as u64) * 4)
                {
                    f.offset = Some(off);
                }
                if has_bit_index >= 0 {
                    f.has_bit = pe
                        .read_u32(offsets_rva + ((has_bit_index as usize + j) as u64) * 4)
                        .filter(|&v| v != u32::MAX);
                }
            }
            attached += 1;
        }
        pf.has_layout_table = attached > 0;
    }

    Some(pf)
}

fn collect_preorder_ptrs(msgs: &mut [ProtoMessageDef], out: &mut Vec<*mut ProtoMessageDef>) {
    for m in msgs {
        out.push(m as *mut ProtoMessageDef);
        collect_preorder_ptrs(&mut m.nested_messages, out);
    }
}

// ---- Full wire parser for google.protobuf.FileDescriptorProto --------------

fn read_varint(buf: &[u8], mut pos: usize) -> Option<(u64, usize)> {
    let start = pos;
    let mut val = 0u64;
    let mut shift = 0u32;
    loop {
        let b = *buf.get(pos)?;
        val |= ((b & 0x7F) as u64) << shift;
        pos += 1;
        if b & 0x80 == 0 {
            break;
        }
        shift += 7;
        if shift >= 64 {
            return None;
        }
    }
    Some((val, pos - start))
}

fn for_each_field<'a, F: FnMut(u64, u64, &'a [u8])>(buf: &'a [u8], mut f: F) {
    let mut pos = 0usize;
    while pos < buf.len() {
        let Some((tag, n)) = read_varint(buf, pos) else {
            break;
        };
        pos += n;
        let field = tag >> 3;
        let wire = tag & 7;
        match wire {
            0 => {
                let Some((_, n)) = read_varint(buf, pos) else {
                    break;
                };
                f(field, wire, &buf[pos..pos + n]);
                pos += n;
            }
            2 => {
                let Some((len, n)) = read_varint(buf, pos) else {
                    break;
                };
                pos += n;
                let end = pos.saturating_add(len as usize).min(buf.len());
                f(field, wire, &buf[pos..end]);
                pos = end;
            }
            1 => {
                let end = pos.saturating_add(8).min(buf.len());
                f(field, wire, &buf[pos..end]);
                pos = end;
            }
            5 => {
                let end = pos.saturating_add(4).min(buf.len());
                f(field, wire, &buf[pos..end]);
                pos = end;
            }
            _ => break,
        }
    }
}

fn varint_i32(payload: &[u8]) -> i32 {
    read_varint(payload, 0).map(|(v, _)| v as i32).unwrap_or(0)
}

/// Parse `FileDescriptorProto`:
/// 1=name, 2=package, 3=dependency, 4=message_type, 5=enum_type, 12=syntax
pub fn parse_file_descriptor_full(buf: &[u8], module: &str) -> Option<ProtoFileDef> {
    let mut pf = ProtoFileDef {
        modules: vec![module.to_string()],
        confidence: Confidence::Confirmed,
        source: DataSource::Protobuf,
        ..Default::default()
    };

    for_each_field(buf, |field, wire, payload| match (field, wire) {
        (1, 2) => pf.filename = String::from_utf8_lossy(payload).into_owned(),
        (2, 2) => {
            let s = String::from_utf8_lossy(payload).into_owned();
            if !s.is_empty() {
                pf.package = Some(s);
            }
        }
        (3, 2) => pf
            .dependencies
            .push(String::from_utf8_lossy(payload).into_owned()),
        (4, 2) => pf.messages.push(parse_descriptor_proto_full(payload, "")),
        (5, 2) => pf.enums.push(parse_enum_descriptor(payload)),
        (12, 2) => {
            let s = String::from_utf8_lossy(payload).into_owned();
            if !s.is_empty() {
                pf.syntax = Some(s);
            }
        }
        _ => {}
    });

    if pf.filename.is_empty() {
        return None;
    }
    Some(pf)
}

/// `DescriptorProto`: 1=name, 2=field, 3=nested_type, 4=enum_type, 8=oneof_decl
fn parse_descriptor_proto_full(buf: &[u8], prefix: &str) -> ProtoMessageDef {
    let mut name = String::new();
    let mut fields = Vec::new();
    let mut nested_raw: Vec<&[u8]> = Vec::new();
    let mut nested_enums = Vec::new();
    let mut oneof_decls = Vec::new();

    for_each_field(buf, |field, wire, payload| match (field, wire) {
        (1, 2) => name = String::from_utf8_lossy(payload).into_owned(),
        (2, 2) => fields.push(parse_field_descriptor_full(payload)),
        (3, 2) => nested_raw.push(payload),
        (4, 2) => nested_enums.push(parse_enum_descriptor(payload)),
        (8, 2) => {
            let mut oname = String::new();
            for_each_field(payload, |of, ow, op| {
                if of == 1 && ow == 2 {
                    oname = String::from_utf8_lossy(op).into_owned();
                }
            });
            oneof_decls.push(oname);
        }
        _ => {}
    });

    let full_name = if prefix.is_empty() {
        name.clone()
    } else {
        format!("{prefix}_{name}")
    };
    let nested_messages = nested_raw
        .into_iter()
        .map(|raw| parse_descriptor_proto_full(raw, &full_name))
        .collect();

    ProtoMessageDef {
        name,
        full_name,
        object_size: None,
        has_bits_offset: None,
        fields,
        nested_enums,
        nested_messages,
        oneof_decls,
    }
}

/// `FieldDescriptorProto`: 1=name, 3=number, 4=label, 5=type, 6=type_name, 7=default_value, 9=oneof_index
fn parse_field_descriptor_full(buf: &[u8]) -> ProtoFieldDef {
    let mut f = ProtoFieldDef::default();
    for_each_field(buf, |field, wire, payload| match (field, wire) {
        (1, 2) => f.name = String::from_utf8_lossy(payload).into_owned(),
        (3, 0) => f.number = varint_i32(payload),
        (4, 0) => f.label = varint_i32(payload),
        (5, 0) => f.ty = varint_i32(payload),
        (6, 2) => f.type_name = String::from_utf8_lossy(payload).into_owned(),
        (7, 2) => f.default_value = Some(String::from_utf8_lossy(payload).into_owned()),
        (9, 0) => f.oneof_index = Some(varint_i32(payload)),
        _ => {}
    });
    f
}

/// `EnumDescriptorProto`: 1=name, 2=value (`EnumValueDescriptorProto`: 1=name, 2=number)
fn parse_enum_descriptor(buf: &[u8]) -> ProtoEnumDef {
    let mut e = ProtoEnumDef::default();
    for_each_field(buf, |field, wire, payload| match (field, wire) {
        (1, 2) => e.name = String::from_utf8_lossy(payload).into_owned(),
        (2, 2) => {
            let mut v = ProtoEnumValue::default();
            for_each_field(payload, |vf, vw, vp| match (vf, vw) {
                (1, 2) => v.name = String::from_utf8_lossy(vp).into_owned(),
                (2, 0) => v.number = varint_i32(vp),
                _ => {}
            });
            e.values.push(v);
        }
        _ => {}
    });
    e
}

// ---- `.proto` Generator ----------------------------------------------------

pub fn render_proto_file(pf: &ProtoFileDef) -> String {
    let mut out = String::new();
    let syntax = pf.syntax.as_deref().unwrap_or("proto2");
    let _ = writeln!(out, "// Reconstructed from CS2 FileDescriptorProto ({})", pf.modules.join(", "));
    let _ = writeln!(out, "syntax = \"{syntax}\";\n");
    if let Some(ref pkg) = pf.package {
        let _ = writeln!(out, "package {pkg};\n");
    }
    for dep in &pf.dependencies {
        let _ = writeln!(out, "import \"{dep}\";");
    }
    if !pf.dependencies.is_empty() {
        out.push('\n');
    }

    for e in &pf.enums {
        render_enum_proto(&mut out, e, 0);
        out.push('\n');
    }
    for m in &pf.messages {
        render_message_proto(&mut out, m, syntax == "proto3", 0);
        out.push('\n');
    }
    out
}

fn render_enum_proto(out: &mut String, e: &ProtoEnumDef, indent: usize) {
    let pad = " ".repeat(indent);
    let _ = writeln!(out, "{pad}enum {} {{", e.name);
    // Emit `option allow_alias = true;` automatically if duplicate numbers exist
    let mut nums = BTreeSet::new();
    let has_alias = e.values.iter().any(|v| !nums.insert(v.number));
    if has_alias {
        let _ = writeln!(out, "{pad}    option allow_alias = true;");
    }
    for v in &e.values {
        let _ = writeln!(out, "{pad}    {} = {};", v.name, v.number);
    }
    let _ = writeln!(out, "{pad}}}");
}

fn render_message_proto(out: &mut String, m: &ProtoMessageDef, is_proto3: bool, indent: usize) {
    let pad = " ".repeat(indent);
    let size_note = m
        .object_size
        .map(|s| format!(" // sizeof=0x{s:X}"))
        .unwrap_or_default();
    let _ = writeln!(out, "{pad}message {} {{{size_note}", m.name);

    for e in &m.nested_enums {
        render_enum_proto(out, e, indent + 4);
    }
    for nested in &m.nested_messages {
        render_message_proto(out, nested, is_proto3, indent + 4);
    }

    // Group oneof fields cleanly
    let mut oneof_fields: BTreeMap<i32, Vec<&ProtoFieldDef>> = BTreeMap::new();
    for f in &m.fields {
        if let Some(oi) = f.oneof_index
            && (oi as usize) < m.oneof_decls.len()
        {
            oneof_fields.entry(oi).or_default().push(f);
            continue;
        }
        render_field_proto(out, f, is_proto3, false, indent + 4);
    }

    for (oi, flist) in oneof_fields {
        let oname = &m.oneof_decls[oi as usize];
        let _ = writeln!(out, "{pad}    oneof {oname} {{");
        for f in flist {
            render_field_proto(out, f, is_proto3, true, indent + 8);
        }
        let _ = writeln!(out, "{pad}    }}");
    }

    let _ = writeln!(out, "{pad}}}");
}

fn render_field_proto(
    out: &mut String,
    f: &ProtoFieldDef,
    is_proto3: bool,
    in_oneof: bool,
    indent: usize,
) {
    let pad = " ".repeat(indent);
    let label = if in_oneof {
        ""
    } else {
        match f.label {
            1 => {
                if is_proto3 {
                    ""
                } else {
                    "optional "
                }
            }
            2 => "required ",
            3 => "repeated ",
            _ => "",
        }
    };
    let ty = proto_type_str(f.ty, &f.type_name);
    let default_opt = f
        .default_value
        .as_deref()
        .map(|d| format_proto_default(f.ty, d))
        .unwrap_or_default();
    let layout_comment = match (f.offset, f.has_bit) {
        (Some(off), Some(hb)) => format!(" // +0x{off:X}, has_bit={hb}"),
        (Some(off), None) => format!(" // +0x{off:X}"),
        _ => String::new(),
    };
    let _ = writeln!(
        out,
        "{pad}{label}{ty} {} = {}{default_opt};{layout_comment}",
        f.name, f.number
    );
}

fn proto_type_str(ty: i32, type_name: &str) -> String {
    match ty {
        1 => "double".into(),
        2 => "float".into(),
        3 => "int64".into(),
        4 => "uint64".into(),
        5 => "int32".into(),
        6 => "fixed64".into(),
        7 => "fixed32".into(),
        8 => "bool".into(),
        9 => "string".into(),
        10 => "group".into(),
        11 | 14 => {
            if type_name.is_empty() {
                "bytes".into()
            } else {
                type_name.to_string()
            }
        }
        12 => "bytes".into(),
        13 => "uint32".into(),
        15 => "sfixed32".into(),
        16 => "sfixed64".into(),
        17 => "sint32".into(),
        18 => "sint64".into(),
        _ => "bytes".into(),
    }
}

fn format_proto_default(ty: i32, val: &str) -> String {
    if ty == 9 || ty == 12 {
        let escaped = val.replace('\\', "\\\\").replace('"', "\\\"");
        format!(" [default = \"{escaped}\"]")
    } else {
        format!(" [default = {val}]")
    }
}

fn sanitize_proto_rel_path(filename: &str) -> String {
    filename
        .trim_start_matches('/')
        .replace("..", "_")
        .replace('\\', "/")
}

fn render_protobufs_hpp(dump: &NetworkDump) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "// Generated by cs2-sdk NetworkCollector (build {})",
        dump.build_version
    );
    let _ = writeln!(
        out,
        "// {} proto files, {} messages ({} with DescriptorTable memory layouts)",
        dump.total_proto_files, dump.total_messages, dump.total_messages_with_layout
    );
    let _ = writeln!(out, "#pragma once\n");
    let _ = writeln!(out, "#include <cstddef>");
    let _ = writeln!(out, "#include <cstdint>\n");
    let _ = writeln!(out, "namespace cs2_research::protobufs {{\n");

    let mut emitted = BTreeSet::new();
    for pf in &dump.files {
        emit_msg_offsets_hpp(&mut out, &pf.messages, &mut emitted);
    }

    let _ = writeln!(out, "}} // namespace cs2_research::protobufs");
    out
}

fn emit_msg_offsets_hpp(
    out: &mut String,
    msgs: &[ProtoMessageDef],
    emitted: &mut BTreeSet<String>,
) {
    for m in msgs {
        if let Some(size) = m.object_size {
            let ident: String = m
                .full_name
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                .collect();
            if emitted.insert(ident.clone()) {
                let _ = writeln!(out, "namespace {ident} {{");
                let _ = writeln!(out, "    inline constexpr std::size_t kSize = 0x{size:X};");
                if let Some(hb) = m.has_bits_offset {
                    let _ = writeln!(out, "    inline constexpr std::ptrdiff_t kHasBits = 0x{hb:X};");
                }
                for f in &m.fields {
                    if let Some(off) = f.offset {
                        let fname: String = f
                            .name
                            .chars()
                            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                            .collect();
                        let hb = f
                            .has_bit
                            .map(|b| format!(", has_bit={b}"))
                            .unwrap_or_default();
                        let _ = writeln!(
                            out,
                            "    inline constexpr std::ptrdiff_t {fname} = 0x{off:X}; // #{} {}{hb}",
                            f.number,
                            proto_type_str(f.ty, &f.type_name)
                        );
                    }
                }
                let _ = writeln!(out, "}} // namespace {ident}\n");
            }
        }
        emit_msg_offsets_hpp(out, &m.nested_messages, emitted);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_valid_proto2_syntax() {
        let pf = ProtoFileDef {
            filename: "test_msg.proto".into(),
            modules: vec!["client.dll".into()],
            package: Some("cs2.test".into()),
            syntax: Some("proto2".into()),
            dependencies: vec!["common.proto".into()],
            enums: vec![ProtoEnumDef {
                name: "NET_Messages".into(),
                values: vec![
                    ProtoEnumValue { name: "net_NOP".into(), number: 0 },
                    ProtoEnumValue { name: "net_Tick".into(), number: 4 },
                ],
            }],
            messages: vec![ProtoMessageDef {
                name: "CSubtickMoveStep".into(),
                full_name: "CSubtickMoveStep".into(),
                object_size: Some(0x38),
                has_bits_offset: Some(0x10),
                fields: vec![
                    ProtoFieldDef {
                        name: "button".into(),
                        number: 1,
                        label: 1,
                        ty: 4,
                        offset: Some(0x18),
                        has_bit: Some(0),
                        ..Default::default()
                    },
                    ProtoFieldDef {
                        name: "pressed".into(),
                        number: 2,
                        label: 1,
                        ty: 8,
                        offset: Some(0x20),
                        has_bit: Some(1),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            }],
            has_layout_table: true,
            confidence: Confidence::Confirmed,
            source: DataSource::Protobuf,
        };
        let rendered = render_proto_file(&pf);
        assert!(rendered.contains("syntax = \"proto2\";"));
        assert!(rendered.contains("package cs2.test;"));
        assert!(rendered.contains("import \"common.proto\";"));
        assert!(rendered.contains("optional uint64 button = 1; // +0x18, has_bit=0"));
        assert!(rendered.contains("optional bool pressed = 2; // +0x20, has_bit=1"));
    }
}
