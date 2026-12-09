//! Shared PE64 image loader and static binary analysis primitives.
//!
//! Maps on-disk PE64 DLLs into their virtual memory layout (matching runtime
//! section RVAs) so every collector shares one cached image per module without
//! duplicating PE parsing or file I/O.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use pelite::pe64::PeView;
use serde::{Deserialize, Serialize};

use super::sha256::sha256_hex;

/// Section header metadata extracted from a PE64 image.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SectionInfo {
    pub name: String,
    pub virtual_address: u32,
    pub virtual_size: u32,
    pub raw_offset: u32,
    pub raw_size: u32,
    pub characteristics: u32,
}

impl SectionInfo {
    pub fn is_executable(&self) -> bool {
        (self.characteristics & 0x2000_0000) != 0
    }

    pub fn is_writable(&self) -> bool {
        (self.characteristics & 0x8000_0000) != 0
    }

    pub fn contains_rva(&self, rva: u64) -> bool {
        let lo = self.virtual_address as u64;
        let hi = lo + (self.virtual_size.max(self.raw_size) as u64);
        rva >= lo && rva < hi
    }
}

/// CodeView RSDS PDB debug metadata if present in the PE debug directory.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PdbInfo {
    pub guid: String,
    pub age: u32,
    pub path: String,
}

/// Cached, virtually-mapped PE64 binary loaded from disk (or live memory snapshot).
#[derive(Clone)]
pub struct PeImage {
    pub name: String,
    pub path: PathBuf,
    pub file_size: u64,
    pub sha256: String,
    pub image_base: u64,
    pub size_of_image: u32,
    pub timestamp: u32,
    pub sections: Vec<SectionInfo>,
    /// Export name -> RVA (for non-forwarded exports).
    pub exports: BTreeMap<String, u32>,
    /// Reverse lookup: RVA -> export names.
    pub exports_by_rva: BTreeMap<u32, Vec<String>>,
    pub pdb: Option<PdbInfo>,
    /// Full image mapped at virtual addresses (`image[rva]` corresponds to `image_base + rva`).
    pub image: Vec<u8>,
}

impl PeImage {
    /// Load and map a PE64 file from disk.
    pub fn from_file(path: &Path) -> Result<Self> {
        let raw = fs::read(path)
            .with_context(|| format!("failed to read PE file {}", path.display()))?;
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("unknown.dll")
            .to_string();
        Self::from_raw_bytes(name, path.to_path_buf(), &raw)
    }

    /// Parse and virtually map raw PE64 file bytes (as stored on disk).
    pub fn from_raw_bytes(name: String, path: PathBuf, raw: &[u8]) -> Result<Self> {
        if raw.len() < 0x100 || &raw[0..2] != b"MZ" {
            bail!("{}: not a valid MZ executable", name);
        }
        let pe_off = u32::from_le_bytes(raw[0x3C..0x40].try_into().unwrap()) as usize;
        if pe_off + 0x108 > raw.len() || &raw[pe_off..pe_off + 4] != b"PE\0\0" {
            bail!("{}: invalid PE header signature", name);
        }

        let num_sections =
            u16::from_le_bytes(raw[pe_off + 6..pe_off + 8].try_into().unwrap()) as usize;
        let timestamp = u32::from_le_bytes(raw[pe_off + 8..pe_off + 12].try_into().unwrap());
        let opt_size =
            u16::from_le_bytes(raw[pe_off + 20..pe_off + 22].try_into().unwrap()) as usize;

        let opt_off = pe_off + 24;
        if opt_off + opt_size > raw.len() || opt_size < 112 {
            bail!("{}: truncated optional header", name);
        }
        let magic = u16::from_le_bytes(raw[opt_off..opt_off + 2].try_into().unwrap());
        if magic != 0x20B {
            bail!("{}: not a PE32+ (x64) image (magic={:#x})", name, magic);
        }

        let image_base = u64::from_le_bytes(raw[opt_off + 24..opt_off + 32].try_into().unwrap());
        let size_of_image = u32::from_le_bytes(raw[opt_off + 56..opt_off + 60].try_into().unwrap());
        let size_of_headers =
            u32::from_le_bytes(raw[opt_off + 60..opt_off + 64].try_into().unwrap()) as usize;

        let mut image = vec![0u8; size_of_image as usize];
        let hdr_copy = size_of_headers.min(raw.len()).min(image.len());
        image[..hdr_copy].copy_from_slice(&raw[..hdr_copy]);

        let mut sections = Vec::with_capacity(num_sections);
        let mut sec_off = opt_off + opt_size;
        for _ in 0..num_sections {
            if sec_off + 40 > raw.len() {
                break;
            }
            let sec_name = String::from_utf8_lossy(&raw[sec_off..sec_off + 8])
                .trim_end_matches('\0')
                .to_string();
            let virtual_size =
                u32::from_le_bytes(raw[sec_off + 8..sec_off + 12].try_into().unwrap());
            let virtual_address =
                u32::from_le_bytes(raw[sec_off + 12..sec_off + 16].try_into().unwrap());
            let raw_size = u32::from_le_bytes(raw[sec_off + 16..sec_off + 20].try_into().unwrap());
            let raw_offset =
                u32::from_le_bytes(raw[sec_off + 20..sec_off + 24].try_into().unwrap());
            let characteristics =
                u32::from_le_bytes(raw[sec_off + 36..sec_off + 40].try_into().unwrap());

            let copy_len = if virtual_size > 0 {
                raw_size.min(virtual_size) as usize
            } else {
                raw_size as usize
            };
            let va = virtual_address as usize;
            let rp = raw_offset as usize;
            if copy_len > 0 && va < image.len() && rp < raw.len() {
                let avail = copy_len.min(image.len() - va).min(raw.len() - rp);
                image[va..va + avail].copy_from_slice(&raw[rp..rp + avail]);
            }

            sections.push(SectionInfo {
                name: sec_name,
                virtual_address,
                virtual_size,
                raw_offset,
                raw_size,
                characteristics,
            });
            sec_off += 40;
        }

        let (exports, exports_by_rva) = parse_exports(&image, opt_off);
        let pdb = parse_pdb_info(&image, opt_off);
        let sha256 = sha256_hex(raw);

        Ok(Self {
            name,
            path,
            file_size: raw.len() as u64,
            sha256,
            image_base,
            size_of_image,
            timestamp,
            sections,
            exports,
            exports_by_rva,
            pdb,
            image,
        })
    }

    /// Borrow a `pelite::pe64::PeView` over the mapped virtual image.
    pub fn pe_view(&self) -> Result<PeView<'_>> {
        PeView::from_bytes(&self.image)
            .map_err(|e| anyhow!("{}: PeView parse failed: {}", self.name, e))
    }

    pub fn section(&self, name: &str) -> Option<&SectionInfo> {
        self.sections.iter().find(|s| s.name == name)
    }

    pub fn section_of_rva(&self, rva: u64) -> Option<&SectionInfo> {
        self.sections.iter().find(|s| s.contains_rva(rva))
    }

    pub fn section_slice(&self, name: &str) -> Option<(u32, &[u8])> {
        let s = self.section(name)?;
        let lo = s.virtual_address as usize;
        let len = s.virtual_size.max(s.raw_size) as usize;
        let hi = lo.saturating_add(len).min(self.image.len());
        if lo >= hi {
            return None;
        }
        Some((s.virtual_address, &self.image[lo..hi]))
    }

    pub fn text_section(&self) -> Option<(u32, &[u8])> {
        self.section_slice(".text")
    }

    pub fn rdata_section(&self) -> Option<(u32, &[u8])> {
        self.section_slice(".rdata")
    }

    pub fn data_section(&self) -> Option<(u32, &[u8])> {
        self.section_slice(".data")
    }

    pub fn is_code_rva(&self, rva: u64) -> bool {
        self.section_of_rva(rva)
            .is_some_and(|s| s.is_executable())
    }

    pub fn is_data_rva(&self, rva: u64) -> bool {
        self.section_of_rva(rva)
            .is_some_and(|s| !s.is_executable())
    }

    #[inline]
    pub fn va_to_rva(&self, va: u64) -> Option<u64> {
        let rva = va.checked_sub(self.image_base)?;
        if rva < self.image.len() as u64 {
            Some(rva)
        } else {
            None
        }
    }

    #[inline]
    pub fn read_bytes(&self, rva: u64, len: usize) -> Option<&[u8]> {
        let start = usize::try_from(rva).ok()?;
        let end = start.checked_add(len)?;
        self.image.get(start..end)
    }

    #[inline]
    pub fn read_u8(&self, rva: u64) -> Option<u8> {
        self.image.get(usize::try_from(rva).ok()?).copied()
    }

    #[inline]
    pub fn read_u16(&self, rva: u64) -> Option<u16> {
        let b = self.read_bytes(rva, 2)?;
        Some(u16::from_le_bytes(b.try_into().unwrap()))
    }

    #[inline]
    pub fn read_i16(&self, rva: u64) -> Option<i16> {
        self.read_u16(rva).map(|v| v as i16)
    }

    #[inline]
    pub fn read_u32(&self, rva: u64) -> Option<u32> {
        let b = self.read_bytes(rva, 4)?;
        Some(u32::from_le_bytes(b.try_into().unwrap()))
    }

    #[inline]
    pub fn read_i32(&self, rva: u64) -> Option<i32> {
        self.read_u32(rva).map(|v| v as i32)
    }

    #[inline]
    pub fn read_u64(&self, rva: u64) -> Option<u64> {
        let b = self.read_bytes(rva, 8)?;
        Some(u64::from_le_bytes(b.try_into().unwrap()))
    }

    /// Read a NUL-terminated UTF-8/ASCII string starting at `rva` (up to `max_len` bytes).
    pub fn read_cstr(&self, rva: u64, max_len: usize) -> Option<String> {
        let start = usize::try_from(rva).ok()?;
        if start >= self.image.len() {
            return None;
        }
        let end = (start + max_len).min(self.image.len());
        let slice = &self.image[start..end];
        let nul = slice.iter().position(|&b| b == 0)?;
        std::str::from_utf8(&slice[..nul]).ok().map(str::to_string)
    }

    /// Read a NUL-terminated printable ASCII string at `va` (must point inside image).
    pub fn read_ascii_at_va(&self, va: u64, max_len: usize) -> Option<String> {
        let rva = self.va_to_rva(va)?;
        let s = self.read_cstr(rva, max_len)?;
        if !s.is_empty() && s.bytes().all(|b| (0x20..0x7F).contains(&b)) {
            Some(s)
        } else {
            None
        }
    }

    /// Resolve a 32-bit RIP-relative displacement stored at `disp_rva`, where the
    /// instruction ends at `disp_rva + 4 + trailing_imm`.
    pub fn resolve_rel32(&self, disp_rva: u64, trailing_imm: u64) -> Option<u64> {
        let disp = self.read_i32(disp_rva)? as i64;
        let next_rip = (disp_rva + 4 + trailing_imm) as i64;
        let target = next_rip.checked_add(disp)?;
        if target >= 0 && (target as usize) < self.image.len() {
            Some(target as u64)
        } else {
            None
        }
    }

    /// Find all `CALL rel32` (`E8`) or `JMP rel32` (`E9`) instruction RVAs in `.text`
    /// targeting `target_rva`.
    pub fn find_call_xrefs(&self, target_rva: u64) -> Vec<u64> {
        let Some((tva, text)) = self.text_section() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if text.len() < 5 {
            return out;
        }
        for i in 0..=text.len() - 5 {
            let op = text[i];
            if op == 0xE8 || op == 0xE9 {
                let disp = i32::from_le_bytes(text[i + 1..i + 5].try_into().unwrap()) as i64;
                let site_rva = tva as u64 + i as u64;
                if site_rva as i64 + 5 + disp == target_rva as i64 {
                    out.push(site_rva);
                }
            }
        }
        out
    }

    /// Find all RIP-relative `mov`/`lea` 7-byte instructions (`48|4C 8B|89|8D modrm[rip] disp32`)
    /// in `.text` referencing `target_rva`.
    pub fn find_rip_xrefs(&self, target_rva: u64) -> Vec<u64> {
        let Some((tva, text)) = self.text_section() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if text.len() < 7 {
            return out;
        }
        for i in 0..=text.len() - 7 {
            let b0 = text[i];
            let b1 = text[i + 1];
            let b2 = text[i + 2];
            if matches!(b0, 0x48 | 0x4C)
                && matches!(b1, 0x8B | 0x89 | 0x8D)
                && (b2 & 0xC7) == 0x05
            {
                let disp = i32::from_le_bytes(text[i + 3..i + 7].try_into().unwrap()) as i64;
                let site_rva = tva as u64 + i as u64;
                if site_rva as i64 + 7 + disp == target_rva as i64 {
                    out.push(site_rva);
                }
            }
        }
        out
    }

    /// Single-pass `.text` RIP-relative xref index for a set of target RVAs.
    /// Maps `target_rva -> Vec<site_rva>` (capped at `max_per_target` per target)
    /// so analyzing thousands of vtables costs only ONE scan of `.text`.
    pub fn index_rip_xrefs(
        &self,
        targets: &std::collections::HashSet<u64>,
        max_per_target: usize,
    ) -> std::collections::HashMap<u64, Vec<u64>> {
        let mut out: std::collections::HashMap<u64, Vec<u64>> = std::collections::HashMap::new();
        if targets.is_empty() {
            return out;
        }
        let Some((tva, text)) = self.text_section() else {
            return out;
        };
        if text.len() < 7 {
            return out;
        }
        for i in 0..=text.len() - 7 {
            let b0 = text[i];
            if !matches!(b0, 0x48 | 0x4C) {
                continue;
            }
            let b1 = text[i + 1];
            if !matches!(b1, 0x8B | 0x89 | 0x8D) {
                continue;
            }
            let b2 = text[i + 2];
            if (b2 & 0xC7) != 0x05 {
                continue;
            }
            let disp = i32::from_le_bytes(text[i + 3..i + 7].try_into().unwrap()) as i64;
            let site_rva = tva as u64 + i as u64;
            let target = (site_rva as i64 + 7 + disp) as u64;
            if targets.contains(&target) {
                let entry = out.entry(target).or_default();
                if entry.len() < max_per_target {
                    entry.push(site_rva);
                }
            }
        }
        out
    }

    /// Return the export name(s) at `rva`, if any.
    pub fn export_name_at(&self, rva: u64) -> Option<&str> {
        let rva32 = u32::try_from(rva).ok()?;
        self.exports_by_rva
            .get(&rva32)
            .and_then(|v| v.first())
            .map(String::as_str)
    }
}

fn parse_exports(image: &[u8], opt_off: usize) -> (BTreeMap<String, u32>, BTreeMap<u32, Vec<String>>) {
    let mut by_name = BTreeMap::new();
    let mut by_rva: BTreeMap<u32, Vec<String>> = BTreeMap::new();

    if opt_off + 120 > image.len() {
        return (by_name, by_rva);
    }
    let exp_rva = u32::from_le_bytes(image[opt_off + 112..opt_off + 116].try_into().unwrap()) as usize;
    let exp_sz = u32::from_le_bytes(image[opt_off + 116..opt_off + 120].try_into().unwrap()) as usize;
    if exp_rva == 0 || exp_rva + 40 > image.len() {
        return (by_name, by_rva);
    }

    let num_funcs = u32::from_le_bytes(image[exp_rva + 20..exp_rva + 24].try_into().unwrap()) as usize;
    let num_names = u32::from_le_bytes(image[exp_rva + 24..exp_rva + 28].try_into().unwrap()) as usize;
    let funcs_rva = u32::from_le_bytes(image[exp_rva + 28..exp_rva + 32].try_into().unwrap()) as usize;
    let names_rva = u32::from_le_bytes(image[exp_rva + 32..exp_rva + 36].try_into().unwrap()) as usize;
    let ords_rva = u32::from_le_bytes(image[exp_rva + 36..exp_rva + 40].try_into().unwrap()) as usize;

    for i in 0..num_names {
        let n_off = names_rva.saturating_add(i * 4);
        let o_off = ords_rva.saturating_add(i * 2);
        if n_off + 4 > image.len() || o_off + 2 > image.len() {
            break;
        }
        let name_rva = u32::from_le_bytes(image[n_off..n_off + 4].try_into().unwrap()) as usize;
        let ord_idx = u16::from_le_bytes(image[o_off..o_off + 2].try_into().unwrap()) as usize;
        if ord_idx >= num_funcs || name_rva >= image.len() {
            continue;
        }
        let f_off = funcs_rva.saturating_add(ord_idx * 4);
        if f_off + 4 > image.len() {
            continue;
        }
        let fn_rva = u32::from_le_bytes(image[f_off..f_off + 4].try_into().unwrap());
        // Skip forwarded exports whose RVA points back into the export directory.
        if (fn_rva as usize) >= exp_rva && (fn_rva as usize) < exp_rva.saturating_add(exp_sz) {
            continue;
        }
        let end = image[name_rva..]
            .iter()
            .take(256)
            .position(|&b| b == 0)
            .map(|p| name_rva + p);
        if let Some(end) = end
            && let Ok(name) = std::str::from_utf8(&image[name_rva..end])
            && !name.is_empty()
        {
            by_name.insert(name.to_string(), fn_rva);
            by_rva.entry(fn_rva).or_default().push(name.to_string());
        }
    }

    for list in by_rva.values_mut() {
        list.sort();
        list.dedup();
    }

    (by_name, by_rva)
}

fn parse_pdb_info(image: &[u8], opt_off: usize) -> Option<PdbInfo> {
    // Debug directory is data directory #6: offset 112 + 6*8 = 160 in PE32+ optional header.
    if opt_off + 168 > image.len() {
        return None;
    }
    let dbg_rva = u32::from_le_bytes(image[opt_off + 160..opt_off + 164].try_into().unwrap()) as usize;
    let dbg_sz = u32::from_le_bytes(image[opt_off + 164..opt_off + 168].try_into().unwrap()) as usize;
    if dbg_rva == 0 || dbg_sz < 28 || dbg_rva + dbg_sz > image.len() {
        return None;
    }
    let entries = dbg_sz / 28;
    for i in 0..entries {
        let e = dbg_rva + i * 28;
        let kind = u32::from_le_bytes(image[e + 12..e + 16].try_into().unwrap());
        let data_sz = u32::from_le_bytes(image[e + 16..e + 20].try_into().unwrap()) as usize;
        let data_rva = u32::from_le_bytes(image[e + 20..e + 24].try_into().unwrap()) as usize;
        // IMAGE_DEBUG_TYPE_CODEVIEW == 2
        if kind == 2 && data_sz >= 24 && data_rva + data_sz <= image.len() {
            let cv = &image[data_rva..data_rva + data_sz];
            if &cv[0..4] == b"RSDS" {
                let d1 = u32::from_le_bytes(cv[4..8].try_into().unwrap());
                let d2 = u16::from_le_bytes(cv[8..10].try_into().unwrap());
                let d3 = u16::from_le_bytes(cv[10..12].try_into().unwrap());
                let guid = format!(
                    "{:08X}{:04X}{:04X}{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}",
                    d1, d2, d3, cv[12], cv[13], cv[14], cv[15], cv[16], cv[17], cv[18], cv[19]
                );
                let age = u32::from_le_bytes(cv[20..24].try_into().unwrap());
                let pslice = &cv[24..];
                let nul = pslice.iter().position(|&b| b == 0).unwrap_or(pslice.len());
                let path = String::from_utf8_lossy(&pslice[..nul]).into_owned();
                return Some(PdbInfo { guid, age, path });
            }
        }
    }
    None
}
