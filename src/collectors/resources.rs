//! `ResourceCollector` — native VPK v2 archive parser + Valve KeyValues extractor
//! for `scripts/items/items_game.txt` (weapons, items, definition indices,
//! paint kits, sticker kits, music kits, rarities, item sets, attributes),
//! `resource/*.gameevents`, and VPK resource inventory.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::binary::{KvValue, VpkArchive, parse_keyvalues};
use crate::provenance::{Confidence, DataSource};

use super::{Collector, CollectorContext, CollectorId};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ItemDefinition {
    pub def_index: u32,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefab: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_class: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_type_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_rarity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_slot: Option<String>,
    pub is_weapon: bool,
    pub is_base_item: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_player: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_world: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_inventory: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PaintKitRecord {
    pub id: u32,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description_tag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description_string: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rarity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wear_remap_min: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wear_remap_max: Option<f32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StickerKitRecord {
    pub id: u32,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_rarity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sticker_material: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MusicKitRecord {
    pub id: u32,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loc_name: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RarityRecord {
    pub name: String,
    pub value: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loc_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GameEventFieldRecord {
    pub name: String,
    pub field_type: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GameEventRecord {
    pub name: String,
    pub source_file: String,
    pub fields: Vec<GameEventFieldRecord>,
    pub confidence: Confidence,
    pub source: DataSource,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VpkArchiveSummary {
    pub path: String,
    pub version: u32,
    pub entry_count: usize,
    pub total_bytes: u64,
    pub extension_counts: BTreeMap<String, usize>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ResourcesDump {
    pub build_version: String,
    pub vpk_archives: Vec<VpkArchiveSummary>,
    pub total_vpk_entries: usize,
    pub total_items: usize,
    pub total_weapons: usize,
    pub total_paint_kits: usize,
    pub total_sticker_kits: usize,
    pub total_music_kits: usize,
    pub total_rarities: usize,
    pub total_prefabs: usize,
    pub total_attributes: usize,
    pub total_game_events: usize,
    pub confidence: Confidence,
    pub source: DataSource,
    #[serde(skip)]
    pub items: Vec<ItemDefinition>,
    #[serde(skip)]
    pub weapons: Vec<ItemDefinition>,
    #[serde(skip)]
    pub paint_kits: Vec<PaintKitRecord>,
    #[serde(skip)]
    pub sticker_kits: Vec<StickerKitRecord>,
    #[serde(skip)]
    pub music_kits: Vec<MusicKitRecord>,
    #[serde(skip)]
    pub rarities: Vec<RarityRecord>,
    #[serde(skip)]
    pub game_events: Vec<GameEventRecord>,
}

pub struct ResourceCollector;

impl Collector for ResourceCollector {
    fn id(&self) -> CollectorId {
        CollectorId::Resources
    }

    fn name(&self) -> &'static str {
        "ResourceCollector"
    }

    fn collect(&self, ctx: &mut CollectorContext) -> Result<usize> {
        let mut dump = ResourcesDump {
            build_version: ctx.version_tag(),
            confidence: Confidence::Confirmed,
            source: DataSource::Vpk,
            ..Default::default()
        };

        let vpk_paths = ctx
            .install
            .as_ref()
            .map(|i| i.vpk_dirs.clone())
            .unwrap_or_default();

        let mut events_map: BTreeMap<String, GameEventRecord> = BTreeMap::new();

        for vpk_path in vpk_paths {
            let Ok(arc) = VpkArchive::open(&vpk_path) else {
                continue;
            };
            let mut ext_counts: BTreeMap<String, usize> = BTreeMap::new();
            let mut total_bytes = 0u64;
            for e in arc.entries.values() {
                total_bytes = total_bytes.saturating_add(e.total_size());
                let ext = e
                    .path
                    .rsplit_once('.')
                    .map(|(_, x)| x.to_ascii_lowercase())
                    .unwrap_or_else(|| "(none)".to_string());
                *ext_counts.entry(ext).or_default() += 1;
            }
            dump.total_vpk_entries += arc.entries.len();
            dump.vpk_archives.push(VpkArchiveSummary {
                path: vpk_path.display().to_string(),
                version: arc.version,
                entry_count: arc.entries.len(),
                total_bytes,
                extension_counts: ext_counts,
            });

            // 1. Parse `scripts/items/items_game.txt` when present in this VPK.
            if arc.entries.contains_key("scripts/items/items_game.txt")
                && let Ok(raw_bytes) = arc.read_file("scripts/items/items_game.txt")
            {
                let text = String::from_utf8_lossy(&raw_bytes);
                if let Ok(kv) = parse_keyvalues(&text) {
                    extract_items_game(&kv, &mut dump);
                }
            }

            // 2. Parse all `resource/*.gameevents` files in this VPK.
            let ge_files: Vec<String> = arc
                .find_entries("resource/", ".gameevents")
                .into_iter()
                .map(|e| e.path.clone())
                .collect();
            for ge_path in ge_files {
                if let Ok(raw_bytes) = arc.read_file(&ge_path) {
                    let text = String::from_utf8_lossy(&raw_bytes);
                    if let Ok(kv) = parse_keyvalues(&text) {
                        extract_game_events(&kv, &ge_path, &mut events_map);
                    }
                }
            }
        }

        dump.game_events = events_map.into_values().collect();
        dump.total_game_events = dump.game_events.len();

        let count = dump.total_items + dump.total_paint_kits + dump.total_game_events;
        ctx.vpk_game_events = dump.game_events.clone();
        ctx.resources_dump = Some(dump);
        Ok(count)
    }

    fn export(&self, ctx: &CollectorContext, out_dir: &Path) -> Result<Vec<String>> {
        let Some(ref dump) = ctx.resources_dump else {
            return Ok(Vec::new());
        };
        let mut written = Vec::new();

        // C++ header (`resources/items_game.h`) with ItemDefIndex & PaintKitId enums
        let cpp_dir = out_dir.join("resources");
        fs::create_dir_all(&cpp_dir)?;
        fs::write(cpp_dir.join("items_game.h"), render_items_game_hpp(dump))?;
        written.push("resources/items_game.h".to_string());

        if ctx.emit_json {
            let json_dir = out_dir.join("data").join("resources");
            fs::create_dir_all(&json_dir)?;

            // 1. VPK inventory summary
            fs::write(
                json_dir.join("vpk_inventory.json"),
                serde_json::to_string_pretty(dump)?,
            )?;
            written.push("data/resources/vpk_inventory.json".to_string());

            // 2. Full items_game JSON (items, rarities, sticker_kits, music_kits)
            let ig_payload = serde_json::json!({
                "build_version": dump.build_version,
                "confidence": dump.confidence,
                "source": dump.source,
                "counts": {
                    "items": dump.total_items,
                    "weapons": dump.total_weapons,
                    "paint_kits": dump.total_paint_kits,
                    "sticker_kits": dump.total_sticker_kits,
                    "music_kits": dump.total_music_kits,
                    "rarities": dump.total_rarities,
                    "prefabs": dump.total_prefabs,
                    "attributes": dump.total_attributes,
                },
                "rarities": dump.rarities,
                "items": dump.items,
                "sticker_kits": dump.sticker_kits,
                "music_kits": dump.music_kits,
            });
            fs::write(
                json_dir.join("items_game.json"),
                serde_json::to_string_pretty(&ig_payload)?,
            )?;
            written.push("data/resources/items_game.json".to_string());

            // 3. Dedicated weapons.json
            let weapons_payload = serde_json::json!({
                "build_version": dump.build_version,
                "count": dump.weapons.len(),
                "weapons": dump.weapons,
            });
            fs::write(
                json_dir.join("weapons.json"),
                serde_json::to_string_pretty(&weapons_payload)?,
            )?;
            written.push("data/resources/weapons.json".to_string());

            // 4. Dedicated paint_kits.json
            let pk_payload = serde_json::json!({
                "build_version": dump.build_version,
                "count": dump.paint_kits.len(),
                "paint_kits": dump.paint_kits,
            });
            fs::write(
                json_dir.join("paint_kits.json"),
                serde_json::to_string_pretty(&pk_payload)?,
            )?;
            written.push("data/resources/paint_kits.json".to_string());
        }

        Ok(written)
    }
}

fn extract_items_game(root: &KvValue, dump: &mut ResourcesDump) {
    let Some(ig) = root.get("items_game") else {
        return;
    };

    // Collect prefabs for resolving inherited item_class / item_slot / item_name
    let mut prefabs: BTreeMap<String, &KvValue> = BTreeMap::new();
    for block in ig.get_all("prefabs") {
        if let Some(entries) = block.as_obj() {
            for (k, v) in entries {
                prefabs.insert(k.clone(), v);
            }
        }
    }
    dump.total_prefabs = prefabs.len();

    // Rarities
    let mut rarities = BTreeMap::new();
    for block in ig.get_all("rarities") {
        if let Some(entries) = block.as_obj() {
            for (k, v) in entries {
                let value = v
                    .get_str("value")
                    .and_then(|s| s.parse::<i32>().ok())
                    .unwrap_or(0);
                rarities.insert(
                    (value, k.clone()),
                    RarityRecord {
                        name: k.clone(),
                        value,
                        loc_key: v.get_str("loc_key").map(str::to_string),
                        color: v.get_str("color").map(str::to_string),
                    },
                );
            }
        }
    }
    dump.rarities = rarities.into_values().collect();
    dump.total_rarities = dump.rarities.len();

    // Attributes count
    let mut attr_count = 0usize;
    for block in ig.get_all("attributes") {
        if let Some(entries) = block.as_obj() {
            attr_count += entries.len();
        }
    }
    dump.total_attributes = attr_count;

    // Paint kit rarities map (`paint_kit_name -> rarity`)
    let mut pk_rarities: BTreeMap<String, String> = BTreeMap::new();
    for block in ig.get_all("paint_kits_rarity") {
        if let Some(entries) = block.as_obj() {
            for (k, v) in entries {
                if let Some(r) = v.as_str() {
                    pk_rarities.insert(k.clone(), r.to_string());
                }
            }
        }
    }

    // Items & weapons
    let mut items_map: BTreeMap<u32, ItemDefinition> = BTreeMap::new();
    for block in ig.get_all("items") {
        let Some(entries) = block.as_obj() else {
            continue;
        };
        for (id_str, v) in entries {
            let Ok(def_index) = id_str.parse::<u32>() else {
                continue;
            };
            let Some(name) = v.get_str("name").map(str::to_string) else {
                continue;
            };
            let prefab = v.get_str("prefab").map(str::to_string);
            let resolve_prop = |prop: &str| -> Option<String> {
                if let Some(direct) = v.get_str(prop) {
                    return Some(direct.to_string());
                }
                if let Some(ref pf_list) = prefab {
                    for pf in pf_list.split_ascii_whitespace() {
                        if let Some(val) = lookup_prefab_prop(&prefabs, pf, prop, 0) {
                            return Some(val);
                        }
                    }
                }
                None
            };

            let item_class = resolve_prop("item_class");
            let item_name = resolve_prop("item_name");
            let item_type_name = resolve_prop("item_type_name");
            let item_rarity = resolve_prop("item_rarity");
            let item_slot = resolve_prop("item_slot");
            let is_base_item = v.get_str("baseitem").is_some_and(|s| s == "1");
            let is_weapon = name.starts_with("weapon_")
                || item_class
                    .as_deref()
                    .is_some_and(|c| c.starts_with("weapon_"))
                || matches!(
                    item_slot.as_deref(),
                    Some("rifle" | "smg" | "secondary" | "heavy" | "melee" | "grenade" | "c4" | "equipment")
                );

            let model_player = resolve_prop("model_player");
            let model_world = resolve_prop("model_world");
            let image_inventory = resolve_prop("image_inventory");

            items_map.insert(
                def_index,
                ItemDefinition {
                    def_index,
                    name,
                    prefab,
                    item_class,
                    item_name,
                    item_type_name,
                    item_rarity,
                    item_slot,
                    is_weapon,
                    is_base_item,
                    model_player,
                    model_world,
                    image_inventory,
                },
            );
        }
    }

    dump.items = items_map.into_values().collect();
    dump.weapons = dump.items.iter().filter(|i| i.is_weapon).cloned().collect();
    dump.total_items = dump.items.len();
    dump.total_weapons = dump.weapons.len();

    // Paint kits
    let mut pks: BTreeMap<u32, PaintKitRecord> = BTreeMap::new();
    for block in ig.get_all("paint_kits") {
        let Some(entries) = block.as_obj() else {
            continue;
        };
        for (id_str, v) in entries {
            let Ok(id) = id_str.parse::<u32>() else {
                continue;
            };
            let Some(name) = v.get_str("name").map(str::to_string) else {
                continue;
            };
            let rarity = pk_rarities.get(&name).cloned();
            pks.insert(
                id,
                PaintKitRecord {
                    id,
                    name,
                    description_tag: v.get_str("description_tag").map(str::to_string),
                    description_string: v.get_str("description_string").map(str::to_string),
                    style: v.get_str("style").map(str::to_string),
                    rarity,
                    wear_remap_min: v.get_str("wear_remap_min").and_then(|s| s.parse().ok()),
                    wear_remap_max: v.get_str("wear_remap_max").and_then(|s| s.parse().ok()),
                },
            );
        }
    }
    dump.paint_kits = pks.into_values().collect();
    dump.total_paint_kits = dump.paint_kits.len();

    // Sticker kits
    let mut sks: BTreeMap<u32, StickerKitRecord> = BTreeMap::new();
    for block in ig.get_all("sticker_kits") {
        let Some(entries) = block.as_obj() else {
            continue;
        };
        for (id_str, v) in entries {
            let Ok(id) = id_str.parse::<u32>() else {
                continue;
            };
            let Some(name) = v.get_str("name").map(str::to_string) else {
                continue;
            };
            sks.insert(
                id,
                StickerKitRecord {
                    id,
                    name,
                    item_name: v.get_str("item_name").map(str::to_string),
                    item_rarity: v.get_str("item_rarity").map(str::to_string),
                    sticker_material: v.get_str("sticker_material").map(str::to_string),
                },
            );
        }
    }
    dump.sticker_kits = sks.into_values().collect();
    dump.total_sticker_kits = dump.sticker_kits.len();

    // Music kits
    let mut mks: BTreeMap<u32, MusicKitRecord> = BTreeMap::new();
    for block in ig.get_all("music_definitions") {
        let Some(entries) = block.as_obj() else {
            continue;
        };
        for (id_str, v) in entries {
            let Ok(id) = id_str.parse::<u32>() else {
                continue;
            };
            let Some(name) = v.get_str("name").map(str::to_string) else {
                continue;
            };
            mks.insert(
                id,
                MusicKitRecord {
                    id,
                    name,
                    loc_name: v.get_str("loc_name").map(str::to_string),
                },
            );
        }
    }
    dump.music_kits = mks.into_values().collect();
    dump.total_music_kits = dump.music_kits.len();
}

fn lookup_prefab_prop(
    prefabs: &BTreeMap<String, &KvValue>,
    name: &str,
    prop: &str,
    depth: u8,
) -> Option<String> {
    if depth > 6 {
        return None;
    }
    let node = prefabs.get(name)?;
    if let Some(v) = node.get_str(prop) {
        return Some(v.to_string());
    }
    if let Some(parent_list) = node.get_str("prefab") {
        for parent in parent_list.split_ascii_whitespace() {
            if let Some(v) = lookup_prefab_prop(prefabs, parent, prop, depth + 1) {
                return Some(v);
            }
        }
    }
    None
}

fn extract_game_events(
    root: &KvValue,
    source_file: &str,
    out: &mut BTreeMap<String, GameEventRecord>,
) {
    let Some(top) = root.as_obj() else {
        return;
    };
    for (_section_name, sec_val) in top {
        let Some(events) = sec_val.as_obj() else {
            continue;
        };
        for (event_name, ev_val) in events {
            let Some(fields_obj) = ev_val.as_obj() else {
                continue;
            };
            let mut fields = Vec::new();
            for (fname, fval) in fields_obj {
                if let Some(ft) = fval.as_str() {
                    fields.push(GameEventFieldRecord {
                        name: fname.clone(),
                        field_type: ft.to_string(),
                    });
                }
            }
            out.insert(
                event_name.clone(),
                GameEventRecord {
                    name: event_name.clone(),
                    source_file: source_file.to_string(),
                    fields,
                    confidence: Confidence::Confirmed,
                    source: DataSource::Vpk,
                },
            );
        }
    }
}

fn render_items_game_hpp(dump: &ResourcesDump) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "// Generated by cs2-sdk ResourceCollector (build {})",
        dump.build_version
    );
    let _ = writeln!(
        out,
        "// {} items ({} weapons), {} paint kits, {} sticker kits, {} music kits",
        dump.total_items,
        dump.total_weapons,
        dump.total_paint_kits,
        dump.total_sticker_kits,
        dump.total_music_kits
    );
    let _ = writeln!(out, "#pragma once\n");
    let _ = writeln!(out, "#include <cstdint>\n");
    let _ = writeln!(out, "namespace cs2_research::resources {{\n");

    let _ = writeln!(out, "enum class WeaponDefIndex : std::uint16_t {{");
    let mut used = std::collections::BTreeSet::new();
    for w in &dump.weapons {
        let mut id: String = w
            .name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        if id.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            id.insert(0, '_');
        }
        if !used.insert(id.clone()) {
            id = format!("{id}_{}", w.def_index);
            used.insert(id.clone());
        }
        let _ = writeln!(out, "    {id} = {},", w.def_index);
    }
    let _ = writeln!(out, "}};\n");

    let _ = writeln!(out, "enum class PaintKitId : std::uint16_t {{");
    let mut used_pk = std::collections::BTreeSet::new();
    for pk in &dump.paint_kits {
        let mut id: String = pk
            .name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        if id.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            id.insert(0, '_');
        }
        if !used_pk.insert(id.clone()) {
            id = format!("{id}_{}", pk.id);
            used_pk.insert(id.clone());
        }
        let _ = writeln!(out, "    {id} = {},", pk.id);
    }
    let _ = writeln!(out, "}};\n");

    let _ = writeln!(out, "}} // namespace cs2_research::resources");
    out
}
