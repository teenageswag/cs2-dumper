//! Native Valve VPK v1/v2 archive reader (`pak01_dir.vpk` + `pak01_NNN.vpk`).
//!
//! Reference format: Valve Developer Community VPK File Format specification.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};

const VPK_SIGNATURE: u32 = 0x55AA_1234;
const ARCHIVE_INDEX_INLINE: u16 = 0x7FFF;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VpkEntry {
    pub path: String,
    pub crc32: u32,
    pub preload_bytes: u16,
    pub archive_index: u16,
    pub entry_offset: u32,
    pub entry_length: u32,
    #[serde(skip)]
    pub preload_data: Vec<u8>,
}

impl VpkEntry {
    pub fn total_size(&self) -> u64 {
        self.preload_bytes as u64 + self.entry_length as u64
    }
}

pub struct VpkArchive {
    pub dir_path: PathBuf,
    pub version: u32,
    pub tree_size: u32,
    pub header_size: usize,
    pub entries: BTreeMap<String, VpkEntry>,
}

impl VpkArchive {
    /// Open and parse the directory tree of a `_dir.vpk` (or standalone `.vpk`) file.
    pub fn open(path: &Path) -> Result<Self> {
        let raw = fs::read(path)
            .with_context(|| format!("failed to read VPK {}", path.display()))?;
        Self::from_bytes(path.to_path_buf(), &raw)
    }

    pub fn from_bytes(dir_path: PathBuf, raw: &[u8]) -> Result<Self> {
        if raw.len() < 12 {
            bail!("VPK too small ({} bytes)", raw.len());
        }
        let sig = read_u32(raw, 0)?;
        if sig != VPK_SIGNATURE {
            bail!("invalid VPK signature {:#x} (expected {:#x})", sig, VPK_SIGNATURE);
        }
        let version = read_u32(raw, 4)?;
        let tree_size = read_u32(raw, 8)?;
        let header_size: usize = match version {
            1 => 12,
            2 => 28,
            other => bail!("unsupported VPK version {}", other),
        };
        let tree_end = header_size
            .checked_add(tree_size as usize)
            .ok_or_else(|| anyhow!("VPK tree_size overflow"))?;
        if tree_end > raw.len() {
            bail!("VPK tree exceeds file length ({} > {})", tree_end, raw.len());
        }

        let mut pos = header_size;
        let mut entries = BTreeMap::new();

        loop {
            let ext = read_cstr(raw, &mut pos, tree_end)?;
            if ext.is_empty() {
                break;
            }
            loop {
                let dir = read_cstr(raw, &mut pos, tree_end)?;
                if dir.is_empty() {
                    break;
                }
                loop {
                    let file = read_cstr(raw, &mut pos, tree_end)?;
                    if file.is_empty() {
                        break;
                    }
                    if pos + 18 > tree_end {
                        bail!("truncated VPK entry header at offset {}", pos);
                    }
                    let crc32 = read_u32(raw, pos)?;
                    let preload_bytes = read_u16(raw, pos + 4)?;
                    let archive_index = read_u16(raw, pos + 6)?;
                    let entry_offset = read_u32(raw, pos + 8)?;
                    let entry_length = read_u32(raw, pos + 12)?;
                    let terminator = read_u16(raw, pos + 16)?;
                    pos += 18;
                    if terminator != 0xFFFF {
                        bail!("bad VPK entry terminator {:#x}", terminator);
                    }
                    let preload_end = pos + preload_bytes as usize;
                    if preload_end > tree_end {
                        bail!("VPK preload data exceeds tree");
                    }
                    let preload_data = raw[pos..preload_end].to_vec();
                    pos = preload_end;

                    let full_path = build_vpk_path(&dir, &file, &ext);
                    entries.insert(
                        full_path.clone(),
                        VpkEntry {
                            path: full_path,
                            crc32,
                            preload_bytes,
                            archive_index,
                            entry_offset,
                            entry_length,
                            preload_data,
                        },
                    );
                }
            }
        }

        Ok(Self {
            dir_path,
            version,
            tree_size,
            header_size,
            entries,
        })
    }

    /// Read the complete contents of a single file inside this VPK archive.
    pub fn read_file(&self, vpk_path: &str) -> Result<Vec<u8>> {
        let key = vpk_path.replace('\\', "/");
        let entry = self
            .entries
            .get(&key)
            .ok_or_else(|| anyhow!("VPK entry '{}' not found", key))?;

        let mut out = Vec::with_capacity(entry.total_size() as usize);
        out.extend_from_slice(&entry.preload_data);

        if entry.entry_length > 0 {
            if entry.archive_index == ARCHIVE_INDEX_INLINE {
                let mut f = File::open(&self.dir_path)?;
                let abs_off = self.header_size as u64
                    + self.tree_size as u64
                    + entry.entry_offset as u64;
                f.seek(SeekFrom::Start(abs_off))?;
                let mut chunk = vec![0u8; entry.entry_length as usize];
                f.read_exact(&mut chunk)?;
                out.extend_from_slice(&chunk);
            } else {
                let chunk_path = self.chunk_path(entry.archive_index)?;
                let mut f = File::open(&chunk_path)
                    .with_context(|| format!("failed to open VPK chunk {}", chunk_path.display()))?;
                f.seek(SeekFrom::Start(entry.entry_offset as u64))?;
                let mut chunk = vec![0u8; entry.entry_length as usize];
                f.read_exact(&mut chunk)?;
                out.extend_from_slice(&chunk);
            }
        }

        Ok(out)
    }

    fn chunk_path(&self, archive_index: u16) -> Result<PathBuf> {
        let fname = self
            .dir_path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| anyhow!("invalid VPK filename"))?;
        let replaced = if let Some(prefix) = fname.strip_suffix("_dir.vpk") {
            format!("{prefix}_{archive_index:03}.vpk")
        } else {
            bail!("cannot derive chunk name from {}", fname);
        };
        Ok(self.dir_path.with_file_name(replaced))
    }

    /// List all entries matching a path prefix and/or file extension.
    pub fn find_entries(&self, prefix: &str, suffix: &str) -> Vec<&VpkEntry> {
        self.entries
            .values()
            .filter(|e| e.path.starts_with(prefix) && e.path.ends_with(suffix))
            .collect()
    }
}

fn build_vpk_path(dir: &str, file: &str, ext: &str) -> String {
    let dir_clean = if dir == " " { "" } else { dir };
    let ext_clean = if ext == " " { "" } else { ext };
    let mut out = String::new();
    if !dir_clean.is_empty() {
        out.push_str(dir_clean);
        out.push('/');
    }
    out.push_str(file);
    if !ext_clean.is_empty() {
        out.push('.');
        out.push_str(ext_clean);
    }
    out
}

fn read_u32(buf: &[u8], off: usize) -> Result<u32> {
    let b = buf
        .get(off..off + 4)
        .ok_or_else(|| anyhow!("unexpected EOF reading u32"))?;
    Ok(u32::from_le_bytes(b.try_into().unwrap()))
}

fn read_u16(buf: &[u8], off: usize) -> Result<u16> {
    let b = buf
        .get(off..off + 2)
        .ok_or_else(|| anyhow!("unexpected EOF reading u16"))?;
    Ok(u16::from_le_bytes(b.try_into().unwrap()))
}

fn read_cstr(buf: &[u8], pos: &mut usize, limit: usize) -> Result<String> {
    if *pos >= limit {
        bail!("unexpected end of VPK tree");
    }
    let slice = &buf[*pos..limit];
    let nul = slice
        .iter()
        .position(|&b| b == 0)
        .ok_or_else(|| anyhow!("unterminated string in VPK tree"))?;
    let s = String::from_utf8_lossy(&slice[..nul]).into_owned();
    *pos += nul + 1;
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_synthetic_vpk_v2() {
        let mut tree = Vec::new();
        tree.extend_from_slice(b"txt\0");
        tree.extend_from_slice(b"scripts/items\0");
        tree.extend_from_slice(b"test\0");
        // crc32, preload=5, archive=0x7FFF, offset=0, length=0, term=0xFFFF
        tree.extend_from_slice(&0x1234_5678u32.to_le_bytes());
        tree.extend_from_slice(&5u16.to_le_bytes());
        tree.extend_from_slice(&ARCHIVE_INDEX_INLINE.to_le_bytes());
        tree.extend_from_slice(&0u32.to_le_bytes());
        tree.extend_from_slice(&0u32.to_le_bytes());
        tree.extend_from_slice(&0xFFFFu16.to_le_bytes());
        tree.extend_from_slice(b"hello");
        tree.extend_from_slice(b"\0\0\0"); // end file, end dir, end ext

        let mut buf = Vec::new();
        buf.extend_from_slice(&VPK_SIGNATURE.to_le_bytes());
        buf.extend_from_slice(&2u32.to_le_bytes());
        buf.extend_from_slice(&(tree.len() as u32).to_le_bytes());
        buf.extend_from_slice(&[0u8; 16]); // remaining v2 header fields
        buf.extend_from_slice(&tree);

        let arc = VpkArchive::from_bytes(PathBuf::from("test_dir.vpk"), &buf).expect("parse vpk");
        assert_eq!(arc.version, 2);
        assert_eq!(arc.entries.len(), 1);
        let content = arc.read_file("scripts/items/test.txt").expect("read file");
        assert_eq!(content, b"hello");
    }
}
