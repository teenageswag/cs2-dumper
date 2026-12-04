//! Accessor name generation from Source 2 schema field names.
//!
//! Rules:
//! - Check manual overrides in `overrides.toml` (`"Class::m_field" = "new_name"`).
//! - Strip leading `m_`.
//! - Strip Hungarian prefix (`isz`, `vec`, `ang`, `fl`, `sz`, `nt`, `i`, `n`, `b`,
//!   `h`, `p`, `u`, `e`, `s`) when followed by an ASCII uppercase letter or `_`.
//! - Convert to `snake_case`.
//! - Names starting with `is_` or `has_` do not receive a `get_` prefix;
//!   all other names become `get_<snake>`.
//! - Collisions within a class fall back to `get_<raw_field_name>`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{Context, Result};
use heck::ToSnakeCase;

use super::type_parser::{is_cpp_keyword, sanitize_cpp_ident};

/// Hungarian prefixes ordered longest-first so multi-char prefixes match before single-char ones.
const HUNGARIAN_PREFIXES: &[&str] = &[
    "isz", "vec", "ang", "fl", "sz", "nt", "i", "n", "b", "h", "p", "u", "e", "s",
];

/// Manual accessor overrides loaded from `overrides.toml`.
///
/// Format:
/// ```toml
/// "C_CSPlayerPawn::m_iHealth" = "get_hp"
/// ```
#[derive(Clone, Debug, Default)]
pub struct NameOverrides {
    entries: BTreeMap<String, String>,
}

impl NameOverrides {
    pub fn empty() -> Self {
        Self::default()
    }

    pub fn from_map(entries: BTreeMap<String, String>) -> Self {
        Self { entries }
    }

    pub fn load_toml_str(content: &str) -> Result<Self> {
        let parsed: BTreeMap<String, String> =
            toml::from_str(content).context("failed to parse overrides.toml")?;
        Ok(Self { entries: parsed })
    }

    pub fn load_file(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let content = std::fs::read_to_string(path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        Self::load_toml_str(&content)
    }

    pub fn lookup(&self, module: &str, class_raw: &str, field_raw: &str) -> Option<&str> {
        let mod_key = format!("{}::{}::{}", module, class_raw, field_raw);
        if let Some(v) = self.entries.get(&mod_key) {
            return Some(v.as_str());
        }
        let cls_key = format!("{}::{}", class_raw, field_raw);
        self.entries.get(&cls_key).map(String::as_str)
    }
}

/// Derive a single accessor name from a raw schema field name (before collision resolution).
pub fn derive_accessor_name(raw_field: &str) -> String {
    let trimmed = raw_field.trim();
    if trimmed.is_empty() {
        return "get_unnamed".to_string();
    }

    let without_m = trimmed.strip_prefix("m_").unwrap_or(trimmed);

    // Strip a single Hungarian prefix only when followed by an uppercase letter or `_`,
    // and only if the remainder is non-empty. This avoids corrupting words like
    // `m_steamID` -> `team_id` or `m_entitySpottedState` -> `ntity_spotted_state`.
    let stripped = strip_hungarian_prefix(without_m);

    let snake = stripped.to_snake_case();
    let base = if snake.is_empty() {
        sanitize_cpp_ident(trimmed)
    } else {
        snake
    };

    let candidate = if base.starts_with("is_") || base.starts_with("has_") {
        base
    } else {
        format!("get_{}", base)
    };

    sanitize_accessor_ident(&candidate)
}

fn strip_hungarian_prefix(s: &str) -> &str {
    for &prefix in HUNGARIAN_PREFIXES {
        if let Some(rest) = s.strip_prefix(prefix) {
            let mut chars = rest.chars();
            if let Some(first) = chars.next()
                && (first.is_ascii_uppercase() || first == '_')
            {
                let trimmed = rest.trim_start_matches('_');
                if !trimmed.is_empty() {
                    return trimmed;
                }
            }
        }
    }
    s
}

fn sanitize_accessor_ident(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            out.push(c);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        return "get_unnamed".to_string();
    }
    if out.as_bytes()[0].is_ascii_digit() {
        out.insert_str(0, "get_");
    }
    if is_cpp_keyword(&out) {
        out.push('_');
    }
    out
}

/// Resolve accessor names for all fields of a class, applying `overrides`,
/// detecting collisions with sibling fields or `reserved` names (such as `k_size`
/// and method names), and falling back to `get_<raw_field>` on collision.
pub fn resolve_field_accessors(
    module: &str,
    class_raw: &str,
    fields: &[(&str, u32)],
    reserved: &BTreeSet<String>,
    overrides: &NameOverrides,
) -> Vec<String> {
    // Pass 1: compute initial candidate per field.
    let candidates: Vec<(String, bool)> = fields
        .iter()
        .map(|(raw, _)| {
            if let Some(over) = overrides.lookup(module, class_raw, raw) {
                (sanitize_accessor_ident(over), true)
            } else {
                (derive_accessor_name(raw), false)
            }
        })
        .collect();

    // Count occurrences of each candidate name.
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for (cand, _) in &candidates {
        *counts.entry(cand.as_str()).or_insert(0) += 1;
    }

    // Pass 2: on collision (duplicate candidate or clash with reserved), fall back
    // to `get_<raw_field>`.
    let mut resolved: Vec<String> = Vec::with_capacity(fields.len());
    for ((raw, _), (cand, is_override)) in fields.iter().zip(candidates.iter()) {
        let collides = counts.get(cand.as_str()).copied().unwrap_or(0) > 1
            || reserved.contains(cand.as_str());
        if collides && !*is_override {
            resolved.push(sanitize_accessor_ident(&format!("get_{}", raw)));
        } else if collides {
            // Even an override collided with something else — still fall back safely.
            resolved.push(sanitize_accessor_ident(&format!("get_{}", raw)));
        } else {
            resolved.push(cand.clone());
        }
    }

    // Pass 3: guarantee strict uniqueness even if raw names collide or clash with reserved.
    let mut used: BTreeSet<String> = reserved.clone();
    for (idx, name) in resolved.iter_mut().enumerate() {
        if used.contains(name.as_str()) {
            let offset = fields[idx].1;
            let mut disambig = format!("{}_0x{:X}", name, offset);
            let mut suffix = 2usize;
            while used.contains(disambig.as_str()) {
                disambig = format!("{}_0x{:X}_{}", name, offset, suffix);
                suffix += 1;
            }
            *name = disambig;
        }
        used.insert(name.clone());
    }

    resolved
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_hungarian_prefixes_and_formats_snake_case() {
        assert_eq!(derive_accessor_name("m_flFlashDuration"), "get_flash_duration");
        assert_eq!(derive_accessor_name("m_ArmorValue"), "get_armor_value");
        assert_eq!(derive_accessor_name("m_bIsScoped"), "is_scoped");
        assert_eq!(derive_accessor_name("m_bHasHelmet"), "has_helmet");
        assert_eq!(derive_accessor_name("m_vecAbsOrigin"), "get_abs_origin");
        assert_eq!(derive_accessor_name("m_iszPlayerName"), "get_player_name");
        assert_eq!(derive_accessor_name("m_szName"), "get_name");
        assert_eq!(derive_accessor_name("m_angEyeAngles"), "get_eye_angles");
        assert_eq!(derive_accessor_name("m_ntTag"), "get_tag");
        assert_eq!(derive_accessor_name("m_iHealth"), "get_health");
        assert_eq!(derive_accessor_name("m_nTickBase"), "get_tick_base");
        assert_eq!(derive_accessor_name("m_hActiveWeapon"), "get_active_weapon");
        assert_eq!(derive_accessor_name("m_pGameSceneNode"), "get_game_scene_node");
        assert_eq!(derive_accessor_name("m_uFlags"), "get_flags");
        assert_eq!(derive_accessor_name("m_eState"), "get_state");
        assert_eq!(derive_accessor_name("m_sLabel"), "get_label");
    }

    #[test]
    fn preserves_non_prefix_lowercase_words() {
        assert_eq!(derive_accessor_name("m_steamID"), "get_steam_id");
        assert_eq!(derive_accessor_name("m_entitySpottedState"), "get_entity_spotted_state");
        assert_eq!(derive_accessor_name("m_isScoped"), "is_scoped");
        assert_eq!(derive_accessor_name("m_hasDefuser"), "has_defuser");
    }

    #[test]
    fn resolves_collisions_with_raw_field_name() {
        let fields = vec![("m_flSpeed", 0x10), ("m_iSpeed", 0x14), ("m_iHealth", 0x18)];
        let reserved = BTreeSet::from(["k_size".to_string()]);
        let out = resolve_field_accessors(
            "client",
            "C_Test",
            &fields,
            &reserved,
            &NameOverrides::empty(),
        );
        assert_eq!(out, vec!["get_m_flSpeed", "get_m_iSpeed", "get_health"]);
    }

    #[test]
    fn applies_overrides_from_toml() {
        let overrides =
            NameOverrides::load_toml_str(r#""C_CSPlayerPawn::m_iHealth" = "get_hp""#).unwrap();
        let fields = vec![("m_iHealth", 0x344), ("m_bIsScoped", 0x100)];
        let reserved = BTreeSet::new();
        let out = resolve_field_accessors("client", "C_CSPlayerPawn", &fields, &reserved, &overrides);
        assert_eq!(out, vec!["get_hp", "is_scoped"]);
    }
}
