//! PE/section-aware IDA-style Pattern scanner for CS2 modules.
//!
//! This module is the Rust port + evolution of the C++ `EnhancedScanner`
//! from the standalone Pattern-dumper.  It supports:
//!
//!   * IDA-style patterns (`"48 8B ? ? ? ? E8"`) scoped to a module's
//!     `.text` section (with fallback to `.rdata`/`.data` for globals).
//!   * Automatic relative address resolution:
//!       - `Rel32`     : follow E8/E9 disp32 to call/jump target
//!       - `RipRel`    : follow 48 8B/8D/89 05/0D disp32 to data/global
//!       - `StringRef` : locate a unique string in `.rdata`, find the
//!                       `.text` LEA that references it, walk back to the
//!                       function prologue — the Ghidra "find by string"
//!                       workflow, robust across CS2 patches.

use std::collections::BTreeMap;

use anyhow::{Context, Result, anyhow};
use heck::ToShoutySnakeCase;
use iced_x86::{Decoder, DecoderOptions, OpKind};
use memflow::prelude::v1::*;
use pelite::pe64::{Pe, PeView};

use crate::events::{CancelToken, DumpEvent};

pub mod database;
pub mod writers;

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResolveKind {
    None,
    Rel32 { rel_off: usize },
    RipRel { rel_off: usize },
}

#[derive(Clone, Copy, Debug)]
pub struct Pattern {
    pub name: &'static str,
    pub module: &'static str,
    /// IDA-style bytes.
    pub needle: &'static str,
    pub resolve: ResolveKind,
    pub extra_off: i64,
    /// IDA / Hex-Rays C-style function prototype (informational only; NOT used
    /// as an automatic source of C++ SDK method signatures).
    pub prototype: &'static str,
    /// Optional explicit owning schema class name for SDK method emission.
    pub class: Option<&'static str>,
    /// Optional explicit C++ method name for SDK method emission.
    pub method: Option<&'static str>,
    /// Optional explicit C++ return type (required for SDK method emission).
    pub ret: Option<&'static str>,
    /// Explicit C++ argument list as `"<type> <name>"` strings.
    pub args: &'static [&'static str],
    /// When true, the method is emitted as a virtual call whose vtable slot
    /// index is resolved dynamically at dump time via the vtable RVA match.
    pub is_vfunc: bool,
    /// Optional interface / RTTI class name to disambiguate vtable slot lookup.
    pub vfunc_interface: Option<&'static str>,
}

impl Pattern {
    pub const DEFAULT: Self = Self {
        name: "",
        module: "",
        needle: "",
        resolve: ResolveKind::None,
        extra_off: 0,
        prototype: "",
        class: None,
        method: None,
        ret: None,
        args: &[],
        is_vfunc: false,
        vfunc_interface: None,
    };
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct PatternHit {
    pub name: String,
    /// Original database entry name before `display_name()` class-prefix stripping.
    #[serde(skip)]
    pub raw_name: String,
    pub module: String,
    pub resolve: &'static str,
    #[serde(skip)]
    pub resolve_kind: ResolveKind,
    #[serde(skip)]
    pub extra_off: i64,
    pub pattern: String,
    /// Optional explicit SDK method annotations copied from `Pattern`.
    #[serde(skip)]
    pub class: Option<String>,
    #[serde(skip)]
    pub method: Option<String>,
    #[serde(skip)]
    pub ret: Option<String>,
    #[serde(skip)]
    pub args: Vec<String>,
    #[serde(skip)]
    pub is_vfunc: bool,
    #[serde(skip)]
    pub vfunc_interface: Option<String>,
    /// IDA / Hex-Rays C-style function prototype recovered for this
    /// Pattern, e.g. `__int64 __fastcall(__int64 a1, float *a2)`.
    /// Copied verbatim from `Pattern::prototype` so the JSON / hpp / rs
    /// / md emitters can render real argument lists for hookers.  `None`
    /// when no prototype has been recorded yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prototype: Option<String>,
    /// 24 bytes of the resolved function's prologue, formatted as an
    /// IDA-style space-separated hex pattern (no wildcards).  Useful as a
    /// drop-in Pattern on builds where the database pattern is missing
    /// (e.g. `StringRef` entries) or has gone stale.  `None` for misses or
    /// when the resolved RVA falls outside the module's `.text`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<String>,
    /// Auto-synthesised IDA pattern at the resolved RVA, with `?`
    /// wildcards on relocatable bytes (CALL/JMP rel32 displacements,
    /// RIP-relative LEA/MOV displacements).  Designed to be the
    /// shortest unique-in-`.text` pattern for the resolved function;
    /// safe to paste straight into IDA / x64dbg / ReClass.NET.  `None`
    /// when the resolved RVA is outside `.text`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern_synth: Option<String>,
    /// Set when the database pattern stopped matching (or matched several
    /// places) and the function was re-found through the previous dump's
    /// prologue bytes: holds the old pattern; `pattern` is the fresh unique
    /// one generated at the new address. See [`heal`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub healed_from: Option<String>,
    pub found: bool,
    pub match_rva: Option<u64>,
    pub match_va: Option<u64>,
    pub rva: Option<u64>,
    pub va: Option<u64>,
    /// Number of distinct matches the pattern produced.
    /// `1` is ideal; `>1` means the pattern is ambiguous and should be tightened.
    pub matches: u32,
    pub error: Option<String>,
    /// Other database names that resolve to this same function. The entry is
    /// published once under `name`; these still identify it (site search/API).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
}

#[derive(Default, Debug, serde::Serialize)]
pub struct PatternReport {
    pub total: usize,
    pub found: usize,
    /// Distinct functions/globals among the found hits (aliases folded).
    pub unique_functions: usize,
    pub modules: Vec<String>,
    pub hits: Vec<PatternHit>,
}

// ---------------------------------------------------------------------------
/// Entry point
// ---------------------------------------------------------------------------

/// What the previous dump knew about a published entry: its 24 prologue
/// bytes and where it was. Keyed by published name and by every alias.
pub struct PrevHit {
    pub bytes: Vec<u8>,
    pub rva: u64,
}
pub type PrevMap = BTreeMap<String, PrevHit>;

/// Load `patterns/patterns.json` from a previous dump (strict JSON, dumper
/// >= 2.1.4). Missing or unreadable files just disable self-healing.
pub fn load_previous(path: &std::path::Path) -> Option<PrevMap> {
    let text = std::fs::read_to_string(path).ok()?;
    let text = text.trim_start_matches('\u{feff}');
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    let mut map = PrevMap::new();
    for p in v.get("patterns")?.as_array()? {
        let (Some(name), Some(bytes), Some(rva)) = (
            p.get("name").and_then(|x| x.as_str()),
            p.get("bytes").and_then(|x| x.as_str()),
            p.get("rva").and_then(|x| x.as_str()),
        ) else { continue };
        let Ok((b, _)) = parse_ida(bytes) else { continue };
        let Ok(rva) = u64::from_str_radix(rva.trim_start_matches("0x"), 16) else { continue };
        if b.len() < 16 {
            continue;
        }
        let mut names = vec![name.to_string()];
        if let Some(al) = p.get("aliases").and_then(|x| x.as_array()) {
            names.extend(al.iter().filter_map(|a| a.as_str().map(String::from)));
        }
        for n in names {
            map.entry(n).or_insert_with(|| PrevHit { bytes: b.clone(), rva });
        }
    }
    Some(map)
}

/// Re-anchor a function entry whose database pattern no longer works.
///
/// If the previous dump's prologue bytes for this entry occur exactly once in
/// the new module's `.text`, right after padding, the function is still there
/// and only moved. A fresh pattern that is unique in `.text` is generated at
/// that address and published in place of the stale one, flagged through
/// `healed_from` so the database can be updated (tools/verify/heal.py).
/// Globals (`RipRel`) cannot be healed this way and stay unresolved.
fn heal(mc: &ModuleCache, sig: &Pattern, prev: &PrevMap) -> Option<PatternHit> {
    if matches!(sig.resolve, ResolveKind::RipRel { .. }) {
        return None;
    }
    let ph = prev.get(&display_name(sig.name)).or_else(|| prev.get(sig.name))?;
    let mask = vec![true; ph.bytes.len()];
    let hits = find_all_pattern(mc.text(), &ph.bytes, &mask);
    if hits.len() != 1 {
        return None;
    }
    let rva = mc.text_rva as u64 + hits[0] as u64;
    let before = mc.image.get(rva as usize - 1).copied()?;
    if !matches!(before, 0xCC | 0xC3 | 0x00) {
        return None;
    }
    // Prefer the wildcarded synthesised pattern; fall back to the concrete
    // prologue when the synthesiser could not make a unique one.
    let unique = |p: &str| parse_ida(p).map(|(b, m)| count_matches_capped(mc.text(), &b, &m, 2) == 1).unwrap_or(false);
    let pattern = match synthesize_pattern(mc, rva) {
        Some(p) if unique(&p) => p,
        _ => {
            let concrete = format_ida(&ph.bytes, &mask);
            if !unique(&concrete) {
                return None;
            }
            concrete
        }
    };
    log::warn!(
        "{}: pattern re-anchored via previous prologue: {} -> 0x{:X} (was 0x{:X}); database needs the new pattern",
        sig.name, sig.module, rva, ph.rva
    );
    Some(PatternHit {
        name: display_name(sig.name),
        raw_name: sig.name.to_string(),
        module: mc.name.clone(),
        resolve: "raw",
        resolve_kind: ResolveKind::None,
        extra_off: 0,
        pattern,
        class: sig.class.map(str::to_string),
        method: sig.method.map(str::to_string),
        ret: sig.ret.map(str::to_string),
        args: sig.args.iter().map(|a| (*a).to_string()).collect(),
        is_vfunc: sig.is_vfunc,
        vfunc_interface: sig.vfunc_interface.map(str::to_string),
        prototype: opt_proto(sig.name, sig.prototype),
        bytes: capture_prologue(mc, rva),
        pattern_synth: synthesize_pattern(mc, rva),
        healed_from: Some(sig.needle.to_string()),
        found: true,
        aliases: Vec::new(),
        match_rva: Some(rva),
        match_va: Some(mc.base + rva),
        rva: Some(rva),
        va: Some(mc.base + rva),
        matches: 1,
        error: None,
    })
}

pub fn scan_all<P>(
    process: &mut P,
    sigs: &[Pattern],
    prev: Option<&PrevMap>,
    cancel: &CancelToken,
    emit: &mut dyn FnMut(DumpEvent),
) -> Result<PatternReport>
where
    P: Process + MemoryView,
{
    let mut module_cache: BTreeMap<String, ModuleCache> = BTreeMap::new();
    for sig in sigs {
        cancel.check()?;
        let key = sig.module.to_ascii_lowercase();
        if !module_cache.contains_key(&key) {
            match ModuleCache::load(process, sig.module) {
                Ok(mc)  => { module_cache.insert(key, mc); }
                Err(e)  => { log::warn!("module load failed for {}: {}", sig.module, e); }
            }
        }
    }

    let mut report = PatternReport {
        total: sigs.len(),
        modules: module_cache.keys().cloned().collect(),
        ..Default::default()
    };

    let total = sigs.len();
    let mut ambiguous = 0u32;
    for (idx, sig) in sigs.iter().enumerate() {
        if cancel.is_cancelled() {
            emit(DumpEvent::ProgressClear);
            cancel.check()?;
        }
        emit(DumpEvent::Progress {
            done: idx + 1,
            total,
            label: sig.name.to_string(),
        });

        let mc = module_cache.get(&sig.module.to_ascii_lowercase());
        let mut hit = match mc {
            Some(mc) => scan_one(mc, sig),
            None     => PatternHit::fail(sig, "module not loaded"),
        };
        // Stale or ambiguous pattern: try to re-find the function through
        // the previous dump's prologue bytes before giving up on it.
        if (!hit.found || hit.matches > 1)
            && let (Some(mc), Some(prev)) = (mc, prev)
            && let Some(h) = heal(mc, sig, prev)
        {
            hit = h;
        }

        if hit.found {
            if hit.matches > 1 { ambiguous += 1; }
            if hit.healed_from.is_some() {
                emit(DumpEvent::Warn(format!(
                    "{} re-anchored via previous prologue -> 0x{:X} ({}); update the database",
                    hit.name,
                    hit.rva.unwrap_or(0),
                    hit.module
                )));
            } else {
                emit(DumpEvent::Found {
                    name: hit.name.clone(),
                    addr: hit.va.unwrap_or(0),
                    detail: format!("[{}, {}]", hit.resolve, hit.module),
                });
            }
            report.found += 1;
        } else {
            emit(DumpEvent::NotFound {
                name: hit.name.clone(),
                reason: hit.error.as_deref().unwrap_or("no hit").to_string(),
            });
        }
        report.hits.push(hit);
    }
    emit(DumpEvent::ProgressClear);

    // Published names drop the class prefix (CCSGOInput_CreateMove -> CreateMove).
    // When two entries would publish under the same short name (both
    // CInButtonStatePB_New and CCSGOInputHistoryEntryPB_New -> "New"), keep the
    // full, class-qualified name for every one of them so consumers can tell
    // them apart.
    let mut counts: BTreeMap<String, u32> = BTreeMap::new();
    for h in &report.hits {
        *counts.entry(h.name.clone()).or_default() += 1;
    }
    for (hit, sig) in report.hits.iter_mut().zip(sigs.iter()) {
        if counts.get(&hit.name).copied().unwrap_or(0) > 1 && hit.name != sig.name {
            hit.name = sig.name.to_string();
        }
    }

    fold_aliases(&mut report);

    if ambiguous > 0 {
        log::warn!(
            "{} Pattern(s) matched more than once in their .text section — consider tightening",
            ambiguous
        );
    }

    Ok(report)
}

/// The database carries several community names for some functions
/// (TraceShape / CGameTrace_TraceShape_Client). Two entries that resolve to the
/// same address ARE the same function, so publish it once: the most descriptive
/// name becomes `name`, the rest go under `aliases`. Preference: not a
/// `_v2` / `_raw` / `_E8` / `_caller` / `_Client` variant, then class-qualified
/// (`CClass_Method`), then the longest name, then alphabetical.
fn fold_aliases(report: &mut PatternReport) {
    fn is_variant(n: &str) -> bool {
        ["_v2", "_v3", "_raw", "_E8", "_caller", "_legacy", "_Client", "_inv"]
            .iter()
            .any(|s| n.ends_with(s))
    }
    fn class_qualified(n: &str) -> bool {
        let b = n.as_bytes();
        b.len() > 2
            && (b[0] == b'C' || b[0] == b'I')
            && (b[1].is_ascii_uppercase() || b[1] == b'_')
            && n[1..].find('_').map(|i| n[i + 2..].chars().next().map(|c| c.is_ascii_uppercase()).unwrap_or(false)).unwrap_or(false)
    }
    fn rank(n: &str) -> (u8, u8, isize, String) {
        (is_variant(n) as u8, (!class_qualified(n)) as u8, -(n.len() as isize), n.to_string())
    }
    let mut groups: BTreeMap<(String, u64), Vec<usize>> = BTreeMap::new();
    for (i, h) in report.hits.iter().enumerate() {
        if let (true, Some(rva)) = (h.found, h.rva) {
            groups.entry((h.module.to_ascii_lowercase(), rva)).or_default().push(i);
        }
    }
    let mut drop = std::collections::BTreeSet::new();
    for idxs in groups.values() {
        if idxs.len() < 2 {
            continue;
        }
        let mut order = idxs.clone();
        order.sort_by_key(|&i| rank(&report.hits[i].name));
        let primary = order[0];
        let mut aliases: Vec<String> = order[1..].iter().map(|&i| report.hits[i].name.clone()).collect();
        aliases.sort();
        aliases.dedup();
        // keep a prototype or explicit SDK method annotation if only an alias entry carried it
        if report.hits[primary].prototype.is_none() {
            if let Some(p) = order[1..].iter().find_map(|&i| report.hits[i].prototype.clone()) {
                report.hits[primary].prototype = Some(p);
            }
        }
        if report.hits[primary].class.is_none() {
            if let Some(&src) = order[1..].iter().find(|&&i| report.hits[i].class.is_some()) {
                report.hits[primary].class = report.hits[src].class.clone();
                report.hits[primary].method = report.hits[src].method.clone();
                report.hits[primary].ret = report.hits[src].ret.clone();
                report.hits[primary].args = report.hits[src].args.clone();
                report.hits[primary].is_vfunc = report.hits[src].is_vfunc;
                report.hits[primary].vfunc_interface = report.hits[src].vfunc_interface.clone();
            }
        }
        report.hits[primary].aliases = aliases;
        drop.extend(order[1..].iter().copied());
    }
    if !drop.is_empty() {
        let mut i = 0usize;
        report.hits.retain(|_| { let keep = !drop.contains(&i); i += 1; keep });
    }
    report.unique_functions = report.hits.iter().filter(|h| h.found).count();
}

// ---------------------------------------------------------------------------
// Module cache — full image + PeView
// ---------------------------------------------------------------------------

struct ModuleCache {
    name: String,
    base: u64,
    image: Vec<u8>,
    text_rva: u32,
    text_size: u32,
    rdata_rva: u32,
    rdata_size: u32,
}

impl ModuleCache {
    fn load<P: Process + MemoryView>(process: &mut P, module: &str) -> Result<Self> {
        let info = process
            .module_by_name(module)
            .with_context(|| format!("module {} not present in process", module))?;

        let image = process
            .read_raw(info.base, info.size as usize)
            .with_context(|| format!("failed to read image of {}", module))?;

        let view = PeView::from_bytes(&image).context("invalid PE image")?;

        let mut text_rva = 0u32;
        let mut text_size = 0u32;
        let mut rdata_rva = 0u32;
        let mut rdata_size = 0u32;

        for section in view.section_headers() {
            let name = section.name().unwrap_or("");
            match name {
                ".text" => {
                    text_rva = section.VirtualAddress;
                    text_size = section.VirtualSize;
                }
                ".rdata" => {
                    rdata_rva = section.VirtualAddress;
                    rdata_size = section.VirtualSize;
                }
                _ => {}
            }
        }

        if text_size == 0 {
            return Err(anyhow!(".text section missing in {}", module));
        }

        Ok(Self {
            name: module.to_string(),
            base: info.base.to_umem() as u64,
            image,
            text_rva,
            text_size,
            rdata_rva,
            rdata_size,
        })
    }

    #[inline]
    fn text(&self) -> &[u8] {
        let lo = self.text_rva as usize;
        let hi = lo + self.text_size as usize;
        &self.image[lo..hi.min(self.image.len())]
    }

    #[inline]
    fn rdata(&self) -> Option<&[u8]> {
        if self.rdata_size == 0 {
            return None;
        }
        let lo = self.rdata_rva as usize;
        let hi = lo + self.rdata_size as usize;
        self.image.get(lo..hi.min(self.image.len()))
    }
}

// ---------------------------------------------------------------------------
// IDA pattern parser
// ---------------------------------------------------------------------------

fn parse_ida(pattern: &str) -> Result<(Vec<u8>, Vec<bool>)> {
    let mut bytes = Vec::with_capacity(pattern.len() / 3);
    let mut mask = Vec::with_capacity(pattern.len() / 3);

    for tok in pattern.split_ascii_whitespace() {
        if tok == "?" || tok == "??" {
            bytes.push(0);
            mask.push(false);
        } else if tok.len() == 2 {
            let b = u8::from_str_radix(tok, 16)
                .with_context(|| format!("invalid hex byte '{}'", tok))?;
            bytes.push(b);
            mask.push(true);
        } else {
            return Err(anyhow!("invalid pattern token '{}'", tok));
        }
    }

    if bytes.is_empty() {
        return Err(anyhow!("empty pattern"));
    }
    Ok((bytes, mask))
}

fn find_pattern(hay: &[u8], bytes: &[u8], mask: &[bool]) -> Option<usize> {
    let need = bytes.len();
    if hay.len() < need {
        return None;
    }
    let first = bytes[0];
    let first_wild = !mask[0];
    let end = hay.len() - need;
    'outer: for i in 0..=end {
        if !first_wild && hay[i] != first {
            continue;
        }
        for j in 1..need {
            if mask[j] && hay[i + j] != bytes[j] {
                continue 'outer;
            }
        }
        return Some(i);
    }
    None
}

fn find_all_pattern(hay: &[u8], bytes: &[u8], mask: &[bool]) -> Vec<usize> {
    let mut out = Vec::new();
    let need = bytes.len();
    if hay.len() < need {
        return out;
    }
    let first = bytes[0];
    let first_wild = !mask[0];
    let end = hay.len() - need;
    let mut i = 0usize;
    while i <= end {
        if first_wild || hay[i] == first {
            let mut ok = true;
            for j in 1..need {
                if mask[j] && hay[i + j] != bytes[j] {
                    ok = false;
                    break;
                }
            }
            if ok {
                out.push(i);
            }
        }
        i += 1;
    }
    out
}

// ---------------------------------------------------------------------------
// Core scan + resolve
// ---------------------------------------------------------------------------

fn scan_one(mc: &ModuleCache, sig: &Pattern) -> PatternHit {
    scan_pattern(mc, sig)
}

fn scan_pattern(mc: &ModuleCache, sig: &Pattern) -> PatternHit {
    let (bytes, mask) = match parse_ida(sig.needle) {
        Ok(v) => v,
        Err(e) => return PatternHit::fail(sig, &format!("bad pattern: {}", e)),
    };

    // .text first; .rdata fallback for globals; full-image last resort so
    // patterns in non-standard sections (e.g. client.dll's .PAGE) are found
    // the same way the cheat's own memory::FindPattern (SizeOfImage scan) does.
    let text_hits = find_all_pattern(mc.text(), &bytes, &mask);
    let mut matches: u32 = text_hits.len() as u32;
    let mut off: Option<u32> = text_hits.first().map(|o| mc.text_rva + *o as u32);

    if off.is_none()
        && let Some(rd) = mc.rdata()
        && let Some(o) = find_pattern(rd, &bytes, &mask)
    {
        off = Some(mc.rdata_rva + o as u32);
        matches = 1;
    }

    if off.is_none() {
        if let Some(o) = find_pattern(&mc.image, &bytes, &mask) {
            off = Some(o as u32);
            matches = 1;
        }
    }

    let Some(match_rva) = off else {
        return PatternHit::fail(sig, "pattern not found");
    };

    let match_va = mc.base + match_rva as u64;
    let (res_rva, res_va, err) = resolve(mc, sig, match_rva, match_va);

    if let Some(e) = err {
        return PatternHit::fail(sig, &e);
    }

    PatternHit {
        name: display_name(sig.name),
        raw_name: sig.name.to_string(),
        module: mc.name.clone(),
        resolve: kind_name(sig.resolve),
        resolve_kind: sig.resolve,
        extra_off: sig.extra_off,
        pattern: sig.needle.to_string(),
        class: sig.class.map(str::to_string),
        method: sig.method.map(str::to_string),
        ret: sig.ret.map(str::to_string),
        args: sig.args.iter().map(|a| (*a).to_string()).collect(),
        is_vfunc: sig.is_vfunc,
        vfunc_interface: sig.vfunc_interface.map(str::to_string),
        prototype: opt_proto(sig.name, sig.prototype),
        bytes: capture_prologue(mc, res_rva),
        pattern_synth: synthesize_pattern(mc, res_rva),
        healed_from: None,
        found: true,
        aliases: Vec::new(),
        match_rva: Some(match_rva as u64),
        match_va: Some(match_va),
        rva: Some(res_rva),
        va: Some(res_va),
        matches,
        error: None,
    }
}

/// Read up to 24 bytes from the resolved RVA and format them as a
/// space-separated, fully-concrete IDA pattern.  Returns `None` if the
/// RVA is not inside the module's `.text` window.
fn capture_prologue(mc: &ModuleCache, rva: u64) -> Option<String> {
    let lo = rva as usize;
    let text_lo = mc.text_rva as usize;
    let text_hi = text_lo + mc.text_size as usize;
    if lo < text_lo || lo >= text_hi {
        return None;
    }
    let hi = (lo + 24).min(text_hi).min(mc.image.len());
    let slice = mc.image.get(lo..hi)?;
    if slice.is_empty() {
        return None;
    }
    let mut s = String::with_capacity(slice.len() * 3);
    for (i, b) in slice.iter().enumerate() {
        if i > 0 {
            s.push(' ');
        }
        s.push_str(&format!("{:02X}", b));
    }
    Some(s)
}

fn resolve(
    mc: &ModuleCache,
    sig: &Pattern,
    match_rva: u32,
    match_va: u64,
) -> (u64, u64, Option<String>) {
    match sig.resolve {
        ResolveKind::None => {
            // extra_off moves BOTH: the published rva used to stay on the match
            // start while va moved, so entries like ConvarGet (needle begins in
            // the previous function's tail, extra_off 4) reported the wrong rva.
            let va = (match_va as i64 + sig.extra_off) as u64;
            let rva = (match_rva as i64 + sig.extra_off) as u64;
            (rva, va, None)
        }
        ResolveKind::Rel32 { rel_off } | ResolveKind::RipRel { rel_off } => {
            let idx = match_rva as usize + rel_off;
            if idx + 4 > mc.image.len() {
                return (0, 0, Some("disp32 out of image".into()));
            }
            let disp = i32::from_le_bytes(mc.image[idx..idx + 4].try_into().unwrap()) as i64;
            let target_va = match_va as i64 + rel_off as i64 + 4 + disp + sig.extra_off;
            let target_rva = (target_va - mc.base as i64) as u64;
            (target_rva, target_va as u64, None)
        }
    }
}

// ---------------------------------------------------------------------------
// Utility
// ---------------------------------------------------------------------------

fn kind_name(k: ResolveKind) -> &'static str {
    match k {
        ResolveKind::None => "raw",
        ResolveKind::Rel32 { .. } => "rel32",
        ResolveKind::RipRel { .. } => "riprel",
    }
}

impl PatternHit {
    /// Return the most update-resilient IDA byte pattern for runtime scanning.
    ///
    /// Rules:
    /// - For `Rel32` / `RipRel` entries resolving into `.text` (function reached
    ///   through a call/lea), prefer the instruction-aware `pattern_synth`
    ///   anchored directly at the function entry.
    /// - For `RipRel` data globals (`pattern_synth == None`), return the raw
    ///   instruction needle `pattern` so the caller can scan + RIP-resolve.
    /// - For direct function patterns (`ResolveKind::None`, `extra_off == 0`),
    ///   compare the database `pattern` against `pattern_synth`: prefer whichever
    ///   has no unmasked relocatable displacements (and when both are clean,
    ///   prefer the database pattern if it matched uniquely and already has
    ///   wildcards, otherwise `pattern_synth`).
    pub fn best_runtime_pattern(&self) -> Option<&str> {
        if !self.found {
            return None;
        }
        if self.resolve == "StringRef" {
            return self.pattern_synth.as_deref();
        }
        match self.resolve_kind {
            ResolveKind::Rel32 { .. } => self.pattern_synth.as_deref().or(Some(self.pattern.as_str())),
            ResolveKind::RipRel { .. } => {
                // Globals have pattern_synth == None -> return the RIP-rel needle.
                // Functions reached via LEA have pattern_synth == Some -> return entry pattern.
                self.pattern_synth.as_deref().or(Some(self.pattern.as_str()))
            }
            ResolveKind::None => {
                if self.extra_off != 0 {
                    return self.pattern_synth.as_deref().or(Some(self.pattern.as_str()));
                }
                match self.pattern_synth.as_deref() {
                    Some(synth) => {
                        let db_wild = self.pattern.split_ascii_whitespace().filter(|t| *t == "?" || *t == "??").count();
                        let db_clean = self.matches == 1
                            && db_wild > 0
                            && !pattern_has_unmasked_reloc(&self.pattern);
                        if db_clean {
                            Some(self.pattern.as_str())
                        } else {
                            Some(synth)
                        }
                    }
                    None => Some(self.pattern.as_str()),
                }
            }
        }
    }

    fn fail(sig: &Pattern, err: &str) -> Self {
        Self {
            name: display_name(sig.name),
            raw_name: sig.name.to_string(),
            module: sig.module.to_string(),
            resolve: kind_name(sig.resolve),
            resolve_kind: sig.resolve,
            extra_off: sig.extra_off,
            pattern: sig.needle.to_string(),
            class: sig.class.map(str::to_string),
            method: sig.method.map(str::to_string),
            ret: sig.ret.map(str::to_string),
            args: sig.args.iter().map(|a| (*a).to_string()).collect(),
            is_vfunc: sig.is_vfunc,
            vfunc_interface: sig.vfunc_interface.map(str::to_string),
            prototype: opt_proto(sig.name, sig.prototype),
                bytes: None,
            pattern_synth: None,
            healed_from: None,
            found: false,
            aliases: Vec::new(),
            match_rva: None,
            match_va: None,
            rva: None,
            va: None,
            matches: 0,
                error: Some(err.to_string()),
        }
    }
}

pub(crate) fn display_name(raw: &str) -> String {
    if raw.is_empty() {
        return String::new();
    }
    if let Some(idx) = raw.rfind("::") {
        return raw[idx + 2..].to_string();
    }
    if raw.starts_with("m_") || raw.starts_with("dw") || raw.starts_with("g_") || raw.starts_with("C_") || raw.ends_with("_t") {
        return raw.to_string();
    }

    let parts: Vec<&str> = raw.split('_').filter(|p| !p.is_empty()).collect();
    if parts.len() > 1 {
        let head = parts[0];
        // Only strip the leading token when it is genuinely a C++ class prefix
        // (`CCSPlayer`, `CBaseEntity`, `IGameSystem`) — i.e. `C`/`I` followed by
        // an uppercase letter. An ordinary verb head like `SetAbsOrigin` or
        // `PhysicsRunThink` must NOT be stripped, otherwise a descriptive name
        // collapses to a meaningless fragment (`SetAbsOrigin_Pawn` -> `Pawn`).
        let mut hc = head.chars();
        let looks_like_class = matches!(hc.next(), Some('C') | Some('I'))
            && hc.next().map(|c| c.is_ascii_uppercase()).unwrap_or(false);
        if looks_like_class {
            // Keep every segment after the class prefix so multi-word method
            // names survive (`CCSPlayer_RunCommand_Context` -> `RunCommand_Context`).
            let rest = parts[1..].join("_");
            // Only strip when the remainder reads as a real method name (starts
            // uppercase). Otherwise keep the full name so we don't reduce it to a
            // meaningless fragment (`CSGOInput_ptr` -> `ptr`).
            // ... and reads as a real method name: a single bare word
            // (`Get`, `New`, `Init`, `Think`) says nothing without its class,
            // so those keep the prefix (`CCSInventoryManager_Get`).
            let multi_word = rest.chars().skip(1).any(|c| c.is_ascii_uppercase() || c == '_');
            if rest.chars().next().map(|c| c.is_ascii_uppercase()).unwrap_or(false) && multi_word {
                return rest;
            }
        }
    }
    raw.to_string()
}

fn opt_proto(sig_name: &str, p: &'static str) -> Option<String> {
    if p.is_empty() {
        return None;
    }

    let display = display_name(sig_name);
    let mut out = p.to_string();
    if let Some(start) = out.find("sub_") {
        let mut end = start + 4;
        while end < out.len() && out.as_bytes()[end].is_ascii_hexdigit() {
            end += 1;
        }
        out.replace_range(start..end, &display);
    }
    Some(out)
}

// ---------------------------------------------------------------------------
// Auto-tightened x86-64 instruction-aware pattern synthesiser (`iced-x86`)
// ---------------------------------------------------------------------------

/// Decode whole x86-64 instructions starting at `bytes[0]` and build a boolean
/// keep-mask (`true` = match exact byte, `false` = `?` wildcard).
///
/// Never splits an instruction across the end of the slice: any trailing
/// partial instruction is excluded by returning the exact covered byte length.
///
/// When `mask_fragile_disp` is `true` (resilient tier), in addition to all
/// RIP-relative `disp32` and `CALL`/`JMP`/`Jcc` relative branch targets, also
/// wildcards stack/struct displacements (`[rsp+disp]`, `[rbp+disp]`, 4-byte
/// struct field offsets) and `sub rsp, imm` stack-frame sizes.
pub fn build_instruction_mask(bytes: &[u8], mask_fragile_disp: bool) -> (usize, Vec<bool>) {
    if bytes.is_empty() {
        return (0, Vec::new());
    }

    let mut decoder = Decoder::with_ip(64, bytes, 0x18000_0000, DecoderOptions::NONE);
    let mut mask = vec![true; bytes.len()];
    let mut covered = 0usize;

    while decoder.can_decode() {
        let start = decoder.position();
        let instr = decoder.decode();
        let end = decoder.position();
        if instr.is_invalid() || end <= start || end > bytes.len() {
            break;
        }

        let offsets = decoder.get_constant_offsets(&instr);

        // 1. Relative branch / call displacements (E8, E9, 0F 8x, EB, 7x).
        let is_rel_branch = (0..instr.op_count()).any(|idx| {
            matches!(
                instr.op_kind(idx),
                OpKind::NearBranch16 | OpKind::NearBranch32 | OpKind::NearBranch64
            )
        });
        if is_rel_branch && offsets.has_immediate() {
            let off = start + offsets.immediate_offset();
            let sz = offsets.immediate_size();
            for j in 0..sz {
                if off + j < end {
                    mask[off + j] = false;
                }
            }
        }

        // 2. RIP-relative memory displacements (ALL opcodes: MOV/LEA/TEST/CMP/CALL/JMP/MOVSS/MOVSD/MOVZX/etc.).
        if offsets.has_displacement() {
            let is_rip = instr.is_ip_rel_memory_operand();
            let disp_sz = offsets.displacement_size();
            let is_stack_or_large_disp = mask_fragile_disp
                && (disp_sz >= 4
                    || matches!(
                        instr.memory_base(),
                        iced_x86::Register::RSP | iced_x86::Register::RBP
                    ));
            if is_rip || is_stack_or_large_disp {
                let off = start + offsets.displacement_offset();
                for j in 0..disp_sz {
                    if off + j < end {
                        mask[off + j] = false;
                    }
                }
            }
        }

        // 3. Resilient tier: wildcard `sub rsp, imm8/imm32` stack frame sizes.
        if mask_fragile_disp
            && matches!(
                instr.mnemonic(),
                iced_x86::Mnemonic::Sub | iced_x86::Mnemonic::Add
            )
            && instr.op_count() >= 2
            && instr.op0_kind() == OpKind::Register
            && instr.op0_register() == iced_x86::Register::RSP
            && offsets.has_immediate()
        {
            let off = start + offsets.immediate_offset();
            let sz = offsets.immediate_size();
            for j in 0..sz {
                if off + j < end {
                    mask[off + j] = false;
                }
            }
        }

        covered = end;
    }

    mask.truncate(covered);
    (covered, mask)
}

/// Inspect an IDA pattern string and return `true` if any concrete (non-wildcard)
/// byte falls inside a RIP-relative displacement or near-branch `rel32` target,
/// OR if the pattern ends mid-instruction on a relocatable opcode.
pub fn pattern_has_unmasked_reloc(pattern: &str) -> bool {
    let Ok((bytes, mask)) = parse_ida(pattern) else {
        return false;
    };
    if bytes.is_empty() {
        return false;
    }
    let mut decoder = Decoder::with_ip(64, &bytes, 0x18000_0000, DecoderOptions::NONE);
    while decoder.can_decode() {
        let start = decoder.position();
        let instr = decoder.decode();
        let end = decoder.position();
        if instr.is_invalid() || end <= start {
            // Trailing partial instruction: check if remaining bytes start with a relocatable opcode
            let rem = &bytes[start..];
            if rem.first().copied().is_some_and(|b| matches!(b, 0xE8 | 0xE9))
                || (rem.len() >= 3
                    && (rem[0] & 0xF0) == 0x40
                    && matches!(rem[1], 0x8B | 0x89 | 0x8D | 0x39 | 0x3B | 0x85)
                    && (rem[2] & 0xC7) == 0x05)
            {
                return true;
            }
            break;
        }
        let offsets = decoder.get_constant_offsets(&instr);
        let is_rel_branch = (0..instr.op_count()).any(|idx| {
            matches!(
                instr.op_kind(idx),
                OpKind::NearBranch16 | OpKind::NearBranch32 | OpKind::NearBranch64
            )
        });
        if is_rel_branch && offsets.has_immediate() && offsets.immediate_size() >= 4 {
            let off = start + offsets.immediate_offset();
            let sz = offsets.immediate_size();
            if (0..sz).any(|j| mask.get(off + j).copied().unwrap_or(false)) {
                return true;
            }
        }
        if instr.is_ip_rel_memory_operand() && offsets.has_displacement() {
            let off = start + offsets.displacement_offset();
            let sz = offsets.displacement_size();
            if (0..sz).any(|j| mask.get(off + j).copied().unwrap_or(false)) {
                return true;
            }
        }
    }
    false
}

/// Build the shortest unique-in-`.text` IDA pattern at `rva` aligned on whole
/// x86-64 instruction boundaries.
///
/// Strategy:
///   1. Decode whole instructions up to 64 bytes from `rva`.
///   2. First pass (resilient): wildcard RIP-rel disp32, CALL/JMP/Jcc rel32,
///      stack/large struct displacements, and `sub rsp, imm`. Accept the shortest
///      prefix (>= 12 bytes on an instruction boundary) with `matches == 1`.
///   3. Second pass (fallback): wildcard ONLY RIP-rel disp32 and branch/call
///      targets, keeping stack/field displacements concrete.
///   4. Never emit a truncated instruction or unmasked RIP/rel32 displacement.
fn synthesize_pattern(mc: &ModuleCache, rva: u64) -> Option<String> {
    let lo = rva as usize;
    let text_lo = mc.text_rva as usize;
    let text_hi = text_lo + mc.text_size as usize;
    if lo < text_lo || lo >= text_hi {
        return None;
    }
    let cap = text_hi.min(mc.image.len());
    let max_len = 64usize.min(cap - lo);
    if max_len == 0 {
        return None;
    }
    let window = &mc.image[lo..lo + max_len];

    // Collect valid whole-instruction boundary lengths.
    let boundaries = collect_instruction_boundaries(window);
    if boundaries.is_empty() {
        return None;
    }

    for mask_fragile in [true, false] {
        let (covered, full_mask) = build_instruction_mask(window, mask_fragile);
        for &len in &boundaries {
            if len < 12 || len > covered {
                continue;
            }
            let b = &window[..len];
            let m = &full_mask[..len];
            // Ensure at least 6 concrete bytes so the pattern isn't overly loose.
            if m.iter().filter(|&&keep| keep).count() < 6 {
                continue;
            }
            if count_matches_capped(mc.text(), b, m, 2) == 1 {
                return Some(format_ida(b, m));
            }
        }
    }

    // Fallback: longest whole-instruction prefix with resilient masking.
    let (covered, full_mask) = build_instruction_mask(window, false);
    if covered == 0 {
        return None;
    }
    Some(format_ida(&window[..covered], &full_mask[..covered]))
}

fn collect_instruction_boundaries(window: &[u8]) -> Vec<usize> {
    let mut decoder = Decoder::with_ip(64, window, 0x18000_0000, DecoderOptions::NONE);
    let mut out = Vec::new();
    while decoder.can_decode() {
        let start = decoder.position();
        let instr = decoder.decode();
        let end = decoder.position();
        if instr.is_invalid() || end <= start || end > window.len() {
            break;
        }
        out.push(end);
    }
    out
}

/// Convert a pattern name into a clean `SCREAMING_SNAKE_CASE` C++ constant identifier.
pub fn pattern_const_ident(name: &str) -> String {
    let sanitized = name.replace("::", "_");
    let mut out = sanitized.to_shouty_snake_case();
    if out.is_empty() {
        return "_UNNAMED".to_string();
    }
    if out.as_bytes()[0].is_ascii_digit() {
        out.insert(0, '_');
    }
    out
}

/// Convert a module filename (e.g. `"client.dll"`, `"schemasystem.dll"`) into
/// its canonical `PascalCase` namespace name for `Patterns::<Module>::*`.
pub fn module_pascal_ident(module: &str) -> String {
    let stem = module
        .trim()
        .strip_suffix(".dll")
        .or_else(|| module.trim().strip_suffix(".DLL"))
        .unwrap_or(module.trim());
    match stem.to_ascii_lowercase().as_str() {
        "client" => "Client".into(),
        "server" => "Server".into(),
        "engine2" => "Engine2".into(),
        "schemasystem" => "SchemaSystem".into(),
        "inputsystem" => "InputSystem".into(),
        "tier0" => "Tier0".into(),
        "animationsystem" => "AnimationSystem".into(),
        "materialsystem2" => "MaterialSystem2".into(),
        "scenesystem" => "SceneSystem".into(),
        "rendersystemdx11" => "RenderSystemDx11".into(),
        "resourcesystem" => "ResourceSystem".into(),
        "networksystem" => "NetworkSystem".into(),
        "soundsystem" => "SoundSystem".into(),
        "vphysics2" => "VPhysics2".into(),
        "worldrenderer" => "WorldRenderer".into(),
        "panorama" => "Panorama".into(),
        "particles" => "Particles".into(),
        "pulse_system" => "PulseSystem".into(),
        "host" => "Host".into(),
        "localize" => "Localize".into(),
        "matchmaking" => "Matchmaking".into(),
        "steamaudio" => "SteamAudio".into(),
        "gameoverlayrenderer64" => "GameOverlayRenderer64".into(),
        "vstdlib" => "VStdLib".into(),
        "filesystem_stdio" => "FileSystemStdio".into(),
        other => {
            let mut s = String::new();
            for part in other.split(|c: char| !c.is_ascii_alphanumeric()) {
                if part.is_empty() {
                    continue;
                }
                let mut chars = part.chars();
                if let Some(first) = chars.next() {
                    s.push(first.to_ascii_uppercase());
                    s.extend(chars);
                }
            }
            if s.is_empty() {
                "Unknown".into()
            } else {
                s
            }
        }
    }
}

/// Count matches of `(bytes, mask)` in `hay`, but stop early after
/// `cap` matches — we only need to distinguish "1" from ">=2".
fn count_matches_capped(hay: &[u8], bytes: &[u8], mask: &[bool], cap: usize) -> usize {
    let need = bytes.len();
    if hay.len() < need || need == 0 {
        return 0;
    }
    let first = bytes[0];
    let first_wild = !mask[0];
    let end = hay.len() - need;
    let mut count = 0usize;
    let mut i = 0usize;
    while i <= end {
        if first_wild || hay[i] == first {
            let mut ok = true;
            for j in 1..need {
                if mask[j] && hay[i + j] != bytes[j] {
                    ok = false;
                    break;
                }
            }
            if ok {
                count += 1;
                if count >= cap {
                    return count;
                }
            }
        }
        i += 1;
    }
    count
}

fn format_ida(bytes: &[u8], mask: &[bool]) -> String {
    let mut s = String::with_capacity(bytes.len() * 3);
    for (i, b) in bytes.iter().enumerate() {
        if i > 0 {
            s.push(' ');
        }
        if mask[i] {
            s.push_str(&format!("{:02X}", b));
        } else {
            s.push('?');
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_all_rip_rel_opcodes_and_never_truncates_instructions() {
        // Real sequence from ActionAbandonOngoingMatch:
        // 40 57 | 48 83 EC 50 | 33 FF | F6 05 01 50 5F 01 01 | 0F 84 12 34 56 78
        let code: Vec<u8> = vec![
            0x40, 0x57,
            0x48, 0x83, 0xEC, 0x50,
            0x33, 0xFF,
            0xF6, 0x05, 0x01, 0x50, 0x5F, 0x01, 0x01,
            0x0F, 0x84, 0x12, 0x34, 0x56, 0x78,
        ];
        let (covered, mask) = build_instruction_mask(&code, true);
        assert_eq!(covered, code.len());
        let ida = format_ida(&code[..covered], &mask);
        // F6 05 [? ? ? ?] 01 and 0F 84 [? ? ? ?] and 48 83 EC [?] must all be wildcarded!
        assert_eq!(
            ida,
            "40 57 48 83 EC ? 33 FF F6 05 ? ? ? ? 01 0F 84 ? ? ? ?"
        );
        assert!(!pattern_has_unmasked_reloc(&ida));
    }

    #[test]
    fn detects_unmasked_rip_rel_and_truncated_call() {
        assert!(pattern_has_unmasked_reloc(
            "40 57 48 83 EC 50 33 FF F6 05 01 50 5F 01 01"
        ));
        assert!(pattern_has_unmasked_reloc(
            "48 89 5C 24 08 57 48 83 EC 20 E8 93 8D 8B"
        ));
        assert!(!pattern_has_unmasked_reloc(
            "48 89 5C 24 ? 57 48 83 EC ? E8 ? ? ? ? 48 85 C0"
        ));
    }

    #[test]
    fn masks_ff15_call_and_sse_rip_rel_and_stack_disp() {
        // 48 89 5C 24 08 | 48 81 EC 40 01 00 00 | F3 0F 10 05 AA BB CC DD | FF 15 11 22 33 44
        let code: Vec<u8> = vec![
            0x48, 0x89, 0x5C, 0x24, 0x08,
            0x48, 0x81, 0xEC, 0x40, 0x01, 0x00, 0x00,
            0xF3, 0x0F, 0x10, 0x05, 0xAA, 0xBB, 0xCC, 0xDD,
            0xFF, 0x15, 0x11, 0x22, 0x33, 0x44,
        ];
        let (covered, mask) = build_instruction_mask(&code, true);
        assert_eq!(covered, code.len());
        let ida = format_ida(&code[..covered], &mask);
        assert_eq!(
            ida,
            "48 89 5C 24 ? 48 81 EC ? ? ? ? F3 0F 10 05 ? ? ? ? FF 15 ? ? ? ?"
        );
    }

    #[test]
    fn formats_pattern_const_and_module_names() {
        assert_eq!(pattern_const_ident("TraceShape"), "TRACE_SHAPE");
        assert_eq!(pattern_const_ident("pGameEntitySystem"), "P_GAME_ENTITY_SYSTEM");
        assert_eq!(pattern_const_ident("CCSGOInput_ThirdPersonOffset"), "CCSGO_INPUT_THIRD_PERSON_OFFSET");
        assert_eq!(module_pascal_ident("client.dll"), "Client");
        assert_eq!(module_pascal_ident("schemasystem.dll"), "SchemaSystem");
        assert_eq!(module_pascal_ident("engine2.dll"), "Engine2");
        assert_eq!(module_pascal_ident("tier0.dll"), "Tier0");
    }
}
